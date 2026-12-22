//! Perintah baris perintah `MicStudio.exe`. BELUM DIUJI DI WINDOWS.

use std::error::Error;
use std::time::{SystemTime, UNIX_EPOCH};

use backup::{BackupStore, DirStorage, FolderState};
use micstudio_apo::ffi::guard_path;
use micstudio_apo::init_guard::{FileMarker, InitGuard};

use super::platform::WinPlatform;
use crate::install::{self, Context, EndpointRegistry, Paths, Platform};
use crate::paths::system_paths;

type R = Result<(), Box<dyn Error>>;

/// Perintahnya sudah selesai, tetapi layanan audio gagal direstart. Punya kode
/// keluar sendiri agar jendela dan Setup tidak menyebutnya gagal terpasang.
#[derive(Debug)]
pub struct AudioNotRestarted(String);

impl std::fmt::Display for AudioNotRestarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the changes were made, but restarting the audio service failed: {}. \
             Restart Windows to apply them",
            self.0
        )
    }
}

impl Error for AudioNotRestarted {}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn paths() -> Result<Paths, Box<dyn Error>> {
    system_paths().ok_or_else(|| "ProgramData/ProgramFiles unknown".into())
}

/// Keadaan sistem untuk cadangan: `active.json` di folder pengguna (D42).
fn folder_state(p: &Paths) -> Result<FolderState, Box<dyn Error>> {
    Ok(FolderState::with_active_dir(
        &p.data_dir,
        &p.data_dir.join(micstudio_apo::ffi::USER_DIR),
    )?)
}

fn store(p: &Paths) -> Result<BackupStore<DirStorage>, Box<dyn Error>> {
    Ok(BackupStore::new(
        DirStorage::open(&p.backup_dir)?,
        env!("CARGO_PKG_VERSION"),
    ))
}

// TODO(windows): periksa hak admin (token elevated) sebelum --install/--uninstall
// dan beri pesan jelas. https://learn.microsoft.com/windows/win32/api/securitybaseapi/nf-securitybaseapi-gettokeninformation

/// Pesan bila layanan audio tidak direstart.
const NO_RESTART_HINT: &str = "Changes apply when an app reopens the mic, or after the audio \
     service restarts (run again with --restart-audio, or Restart-Service Audiosrv -Force).";

/// Restart Audiosrv bila diminta; selain itu cetak petunjuk.
fn finish_audio(restart_audio: bool) -> R {
    if !restart_audio {
        println!("{NO_RESTART_HINT}");
        return Ok(());
    }
    println!("Restarting the Windows audio service (audio drops for a few seconds)...");
    super::audiosrv::restart().map_err(AudioNotRestarted)?;
    println!("The audio service is running again.");
    Ok(())
}

/// Folder data belum ada (tanpa mengikuti tautan, tanpa membaca isi).
fn data_dir_missing(p: &Paths) -> bool {
    matches!(std::fs::symlink_metadata(&p.data_dir), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Salin jendela ke `Program Files\MicStudio` (D37), periksa izinnya, lalu
/// buat shortcut Start menu ke salinan itu (D51).
fn install_window(p: &Paths) -> Result<String, String> {
    let dir = p.dll.parent().ok_or("program folder unknown")?;
    let exe = dir.join(crate::paths::WINDOW_EXE_NAME);
    let copied = super::deploy::deploy_file(&exe, super::deploy::Kind::Window)?;
    // Shortcut semua pengguna hanya boleh menunjuk berkas yang tidak bisa
    // diganti pengguna biasa.
    super::dll_acl::verify_dll(&exe)
        .map_err(|e| format!("{} is not secure: {e}", exe.display()))?;
    let lnk = super::shortcut::create(&exe)?;
    Ok(format!("{copied}\nStart menu shortcut: {}", lnk.display()))
}

/// Salin bobot profil Kualitas ke samping DLL APO (D58) dan periksa hash serta
/// izinnya. Tanpa berkas ini profil Kualitas memakai RNNoise. BELUM DIUJI DI
/// WINDOWS.
fn install_model(p: &Paths) -> Result<String, String> {
    use micstudio_apo::model::{sha256_hex, MODEL_FILE, MODEL_SHA256};
    let dir = p.dll.parent().ok_or("program folder unknown")?;
    let dest = dir.join(MODEL_FILE);
    let copied = super::deploy::deploy_file(&dest, super::deploy::Kind::Model)?;
    super::dll_acl::verify_dll(&dest)
        .map_err(|e| format!("{} is not secure: {e}", dest.display()))?;
    let bytes = std::fs::read(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    if !sha256_hex(&bytes).eq_ignore_ascii_case(MODEL_SHA256) {
        return Err(format!(
            "{} does not match this version of MicStudio",
            dest.display()
        ));
    }
    Ok(copied)
}

/// Hapus shortcut Start menu; berkas program tetap ada (D37). Galat hanya
/// peringatan agar pelepasan registry tidak terhalang.
fn remove_shortcut() {
    match super::shortcut::remove() {
        Ok(true) => println!("Start menu shortcut removed."),
        Ok(false) => {}
        Err(e) => eprintln!("Warning: Start menu shortcut not removed: {e}"),
    }
}

/// `--uninstall --endpoint ID`: lepas dari satu mic (D62). Setelan, autostart,
/// dan mic lain tidak berubah. BELUM DIUJI DI WINDOWS.
pub fn uninstall_endpoint(endpoint: &str, restart_audio: bool) -> R {
    let p = paths()?;
    let mut platform = WinPlatform::new()?;
    if data_dir_missing(&p) {
        return Err("MicStudio is not installed".into());
    }
    let _lock = super::secure_dir::prepare(&p)?;
    let backups = store(&p)?;
    let mut state = folder_state(&p)?;
    let r = install::uninstall_endpoint(
        &mut Context {
            platform: &mut platform,
            backups: &backups,
            state: &mut state,
            paths: &p,
            clsid: micstudio_apo::clsid::current(),
            now_unix: now(),
        },
        endpoint,
    )?;
    println!("{r:#?}");
    finish_audio(restart_audio)
}

pub fn uninstall(restart_audio: bool) -> R {
    let p = paths()?;
    let mut platform = WinPlatform::new()?;
    if data_dir_missing(&p) {
        // Tidak pernah terpasang (atau folder dihapus): bersihkan registry
        // dan COM saja, tanpa membuat folder data.
        let r = install::uninstall_registry_only(&mut platform)?;
        println!("{r:#?}");
        super::autostart::set_enabled(false)?;
        remove_shortcut();
        return finish_audio(restart_audio);
    }
    // Jangan membaca atau menghapus berkas di folder yang bisa dikendalikan
    // pengguna biasa. Pelepas tetap membersihkan registry dan COM agar jalur
    // pemulihan utama tidak bisa diblokir oleh isi folder.
    let _lock = match super::secure_dir::prepare(&p) {
        Ok(l) => l,
        Err(e) => {
            let r = install::uninstall_registry_only(&mut platform)?;
            println!("{r:#?}");
            super::autostart::set_enabled(false)?;
            remove_shortcut();
            // Tetap lepas DLL dari audiodg bila diminta; galatnya tidak
            // menutupi galat folder di bawah.
            if let Err(e) = finish_audio(restart_audio) {
                eprintln!("{e}");
            }
            let done = if r.registry_restored || r.com_unregistered {
                "registry and COM cleaned up"
            } else {
                "no installation in registry/COM"
            };
            return Err(format!(
                "{done}, but files in {} were not touched: {e}",
                p.data_dir.display()
            )
            .into());
        }
    };
    let backups = store(&p)?;
    let mut state = folder_state(&p)?;
    let mut ctx = Context {
        platform: &mut platform,
        backups: &backups,
        state: &mut state,
        paths: &p,
        clsid: micstudio_apo::clsid::current(),
        now_unix: now(),
    };
    let r = install::uninstall(&mut ctx);
    // Autostart dan audio diurus walau langkah berkas gagal, agar DLL tetap
    // dilepas dari audiodg; galat berkas dilaporkan sesudahnya.
    let autostart = super::autostart::set_enabled(false);
    remove_shortcut();
    let audio = finish_audio(restart_audio);
    let r = r?;
    println!("{r:#?}");
    if let Some(left) = &r.user_dir_left {
        eprintln!("Warning: {left}");
    }
    autostart?;
    audio
}

pub fn install(endpoint: Option<&str>, user_sid: Option<&str>, restart_audio: bool) -> R {
    let p = paths()?;
    let clsid = micstudio_apo::clsid::current();
    let mut platform = WinPlatform::new()?;
    // Pemeriksaan baca-saja lebih dulu: bila mic tidak ada atau ada efek lain,
    // gagal sebelum DLL disalin atau folder data dibuat.
    // Pembaruan tanpa --endpoint memakai semua mic dari pemasangan sebelumnya.
    // `install.json` hanya dipercaya bila folder data lolos pemeriksaan
    // baca-saja (milik admin, bukan link); folder belum dikunci di sini.
    let recorded = super::secure_dir::check_readonly(&p)
        .ok()
        .and_then(|()| install::read_install_state(&p));
    let recorded = install::recorded_ids(recorded.as_ref());
    // Akun yang boleh menulis setelan (D42); divalidasi sebelum apa pun berubah.
    // Menambah mic tanpa --user-sid tidak mengubah akun itu: `None`.
    let keep_user = endpoint.is_some()
        && user_sid.is_none()
        && !recorded.is_empty()
        && super::secure_dir::user_dir_exists(&p);
    let user = match user_sid {
        Some(s) => Some(super::user_sid::validate(s)?),
        None if keep_user => None,
        None => Some(super::user_sid::current()?),
    };
    install::preflight(&platform, endpoint, &recorded, clsid)?;
    // Salin DLL dari samping MicStudio.exe ke Program Files dengan izin aman (D37).
    println!("{}", super::deploy::deploy_dll(&p.dll)?);
    // DLL dimuat ke audiodg.exe: tolak bila pengguna non-admin bisa menulisnya.
    super::dll_acl::verify_dll(&p.dll).map_err(|e| {
        format!(
            "APO DLL is not secure, installation cancelled: {e}. \
             Fix it as admin, e.g. icacls \"{}\" /reset /T",
            p.dll.parent().unwrap_or(&p.dll).display()
        )
    })?;
    // Folder data: tolak bila milik non-admin atau junction, lalu kunci DACL-nya.
    let _lock = super::secure_dir::prepare(&p)?;
    // Folder pengguna: dibuat admin saja; hak pengguna dipasang setelah
    // `active.json` awal ditulis (D42).
    let user_dir = match &user {
        Some(u) => Some(super::secure_dir::open_user_dir(&p, &u.sid)?),
        None => {
            super::secure_dir::check_user_dir(&p)?;
            None
        }
    };
    let backups = store(&p)?;
    let mut state = folder_state(&p)?;
    let mut ctx = Context {
        platform: &mut platform,
        backups: &backups,
        state: &mut state,
        paths: &p,
        clsid,
        now_unix: now(),
    };
    let r = install::install(&mut ctx, endpoint)?;
    if r.already_installed {
        // Tulis ulang agar berkasnya mewarisi DACL folder saat ini (mis. SID
        // berganti) dan tautan tanaman diganti; isi yang sah dipertahankan.
        install::rewrite_active(&p, true).map_err(|e| format!("active.json: {e}"))?;
    }
    if let Some(d) = user_dir {
        d.grant()?;
    }
    println!("{r:#?}");
    for (_, why) in &r.skipped {
        eprintln!("Warning: a mic was not updated: {why}");
    }
    // Shortcut Start menu "MicStudio" (D51). Kegagalan hanya peringatan: APO
    // sudah terpasang dan jendela tetap bisa dibuka langsung.
    match install_window(&p) {
        Ok(m) => println!("{m}"),
        Err(e) => eprintln!("Warning: Start menu shortcut not created: {e}"),
    }
    // Model profil Kualitas (D58): tanpa model, Quality memakai RNNoise.
    match install_model(&p) {
        Ok(m) => println!("{m}"),
        Err(e) => eprintln!("Warning: Quality profile will use RNNoise (Eco): {e}"),
    }
    match &user {
        Some(u) => println!(
            "Settings can be changed without admin by {} ({}).",
            u.name, u.sid
        ),
        None => println!("The account allowed to change settings is unchanged."),
    }
    if r.settings_kept {
        println!("Your settings were kept.");
    } else {
        println!("APO installed in bypass mode (effects off). Turn effects on from the app.");
    }
    finish_audio(restart_audio)
}

pub fn restore_last_good() -> R {
    let p = paths()?;
    // Tanpa folder data tidak mungkin ada cadangan: gagal tanpa membuatnya.
    // Hanya memeriksa keberadaan (tanpa mengikuti tautan, tanpa membaca isi);
    // bila ada, `secure_dir::prepare` tetap memeriksanya seperti biasa.
    if data_dir_missing(&p) {
        return Err(format!(
            "backup \"last-good.mss\" not found ({} does not exist)",
            p.data_dir.display()
        )
        .into());
    }
    let _lock = super::secure_dir::prepare(&p)?;
    let mut platform = WinPlatform::new()?;
    let backups = store(&p)?;
    let mut state = folder_state(&p)?;
    // Endpoint yang tercatat saat pemasangan; tanpa catatan, mic default
    // Windows (sama dengan `--install` tanpa `--endpoint`, D48).
    let endpoint = match install::read_install_state(&p) {
        // Snapshot memuat registrasi satu mic: yang pertama dipasangi.
        Some(st) => st.endpoints[0].id.clone(),
        None => platform.default_capture_endpoint()?.unwrap_or_default(),
    };
    let mut reg = EndpointRegistry {
        platform: &mut platform,
        endpoint_id: endpoint,
    };
    let r = backups.restore_last_good(&mut state, &mut reg, now())?;
    println!("{r:#?}");
    if !r.is_complete() {
        return Err("some items failed to restore".into());
    }
    Ok(())
}

pub fn repair() -> R {
    let p = paths()?;
    if data_dir_missing(&p) {
        return Err(format!(
            "MicStudio is not installed ({} does not exist)",
            p.data_dir.display()
        )
        .into());
    }
    let _lock = super::secure_dir::prepare(&p)?;
    InitGuard::new(FileMarker {
        path: guard_path(&p.data_dir),
    })
    .reset_by_user()?;
    println!("Init guard reset. Unplug and replug the headset to reload the APO.");
    Ok(())
}

pub fn status() -> R {
    let p = paths()?;
    let platform = WinPlatform::new()?;
    for e in platform.capture_endpoints()? {
        let fx = platform.read_fx(&e.id)?;
        // Format (rate, kanal) dari PKEY_AudioEngine_DeviceFormat; galat baca
        // tidak menghentikan status.
        let format = match platform.capture_format(&e.id) {
            Ok(Some((rate, ch))) => format!("{rate} Hz, {ch} ch"),
            Ok(None) => "unknown".to_string(),
            Err(err) => format!("unreadable ({err})"),
        };
        println!(
            "{} | {} | format: {format} | {:?}",
            e.friendly_name, e.id, fx
        );
    }
    // Isi folder data hanya dibaca bila foldernya tidak bisa dikendalikan
    // pengguna biasa (status dijalankan tanpa mengunci folder).
    match super::secure_dir::check_readonly(&p) {
        Ok(()) => {
            let disabled = InitGuard::new(FileMarker {
                path: guard_path(&p.data_dir),
            })
            .is_disabled();
            println!("APO turned off automatically: {disabled}");
            for id in install::recorded_ids(install::read_install_state(&p).as_ref()) {
                let name = platform.endpoint_name(&id).ok().flatten();
                println!(
                    "MicStudio is set up on: {} | {id}",
                    name.as_deref().unwrap_or("unknown name")
                );
            }
            println!("Health check: {:?}", crate::health::check(&platform, &p)?);
        }
        Err(e) => println!("Data folder NOT SECURE, contents not read: {e}"),
    }
    match super::dll_acl::verify_dll(&p.dll) {
        Ok(()) => println!("DLL permissions: secure"),
        Err(e) => println!("DLL permissions: NOT SECURE: {e}"),
    }
    println!("Autostart: {}", super::autostart::is_enabled()?);
    Ok(())
}

/// Dijalankan dari nilai Run: tunggu, lalu (nanti) jalankan tray.
pub fn autostart() -> R {
    let p = paths()?;
    let settings = preset::fsio::read_limited(
        &p.data_dir.join("settings.json"),
        preset::settings::MAX_SETTINGS_BYTES,
    )
    .ok()
    .and_then(|b| preset::settings::parse_settings(&b).ok())
    .unwrap_or_default();
    let delay = crate::autostart::startup_delay_secs(&settings, true);
    std::thread::sleep(std::time::Duration::from_secs(delay));
    // TODO: UI tray belum dibuat (menunggu keputusan kerangka UI).
    Ok(())
}
