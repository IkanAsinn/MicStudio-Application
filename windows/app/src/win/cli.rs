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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn paths() -> Result<Paths, Box<dyn Error>> {
    system_paths().ok_or_else(|| "ProgramData/ProgramFiles tidak diketahui".into())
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
const NO_RESTART_HINT: &str = "Perubahan berlaku saat aplikasi membuka ulang mic, atau setelah \
     layanan audio direstart (ulangi dengan --restart-audio, atau Restart-Service Audiosrv -Force).";

/// Restart Audiosrv bila diminta; selain itu cetak petunjuk.
fn finish_audio(restart_audio: bool) -> R {
    if !restart_audio {
        println!("{NO_RESTART_HINT}");
        return Ok(());
    }
    println!("Me-restart layanan audio Windows (suara terputus beberapa detik)...");
    super::audiosrv::restart().map_err(|e| format!("restart layanan audio gagal: {e}"))?;
    println!("Layanan audio sudah berjalan kembali.");
    Ok(())
}

/// Folder data belum ada (tanpa mengikuti tautan, tanpa membaca isi).
fn data_dir_missing(p: &Paths) -> bool {
    matches!(std::fs::symlink_metadata(&p.data_dir), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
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
            // Tetap lepas DLL dari audiodg bila diminta; galatnya tidak
            // menutupi galat folder di bawah.
            if let Err(e) = finish_audio(restart_audio) {
                eprintln!("{e}");
            }
            let done = if r.registry_restored || r.com_unregistered {
                "registry dan COM dibersihkan"
            } else {
                "tidak ada pemasangan di registry/COM"
            };
            return Err(format!(
                "{done}, tetapi berkas di {} tidak disentuh: {e}",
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
    let audio = finish_audio(restart_audio);
    let r = r?;
    println!("{r:#?}");
    if let Some(left) = &r.user_dir_left {
        eprintln!("Peringatan: {left}");
    }
    autostart?;
    audio
}

pub fn install(endpoint: Option<&str>, user_sid: Option<&str>, restart_audio: bool) -> R {
    let p = paths()?;
    let clsid = micstudio_apo::clsid::current();
    // Akun yang boleh menulis setelan (D42); divalidasi sebelum apa pun berubah.
    let user = match user_sid {
        Some(s) => super::user_sid::validate(s)?,
        None => super::user_sid::current()?,
    };
    let mut platform = WinPlatform::new()?;
    // Pemeriksaan baca-saja lebih dulu: bila mic tidak ada atau ada efek lain,
    // gagal sebelum DLL disalin atau folder data dibuat.
    install::preflight(&platform, endpoint, clsid)?;
    // Salin DLL dari samping MicStudio.exe ke Program Files dengan izin aman (D37).
    println!("{}", super::deploy::deploy_dll(&p.dll)?);
    // DLL dimuat ke audiodg.exe: tolak bila pengguna non-admin bisa menulisnya.
    super::dll_acl::verify_dll(&p.dll).map_err(|e| {
        format!(
            "DLL APO tidak aman, pemasangan dibatalkan: {e}. \
             Perbaiki sebagai admin, mis. icacls \"{}\" /reset /T",
            p.dll.parent().unwrap_or(&p.dll).display()
        )
    })?;
    // Folder data: tolak bila milik non-admin atau junction, lalu kunci DACL-nya.
    let _lock = super::secure_dir::prepare(&p)?;
    // Folder pengguna: dibuat admin saja; hak pengguna dipasang setelah
    // `active.json` awal ditulis (D42).
    let user_dir = super::secure_dir::open_user_dir(&p, &user.sid)?;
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
    user_dir.grant()?;
    println!("{r:#?}");
    println!(
        "Setelan bisa diubah tanpa admin oleh {} ({}).",
        user.name, user.sid
    );
    println!("APO terpasang dalam mode bypass (efek mati). Aktifkan dari aplikasi.");
    finish_audio(restart_audio)
}

pub fn restore_last_good() -> R {
    let p = paths()?;
    // Tanpa folder data tidak mungkin ada cadangan: gagal tanpa membuatnya.
    // Hanya memeriksa keberadaan (tanpa mengikuti tautan, tanpa membaca isi);
    // bila ada, `secure_dir::prepare` tetap memeriksanya seperti biasa.
    if data_dir_missing(&p) {
        return Err(format!(
            "cadangan \"last-good.mss\" tidak ditemukan ({} belum ada)",
            p.data_dir.display()
        )
        .into());
    }
    let _lock = super::secure_dir::prepare(&p)?;
    let mut platform = WinPlatform::new()?;
    let backups = store(&p)?;
    let mut state = folder_state(&p)?;
    let endpoint = platform
        .capture_endpoints()?
        .into_iter()
        .find(|e| install::select_endpoint(std::slice::from_ref(e), None).is_ok())
        .map(|e| e.id)
        .unwrap_or_default();
    let mut reg = EndpointRegistry {
        platform: &mut platform,
        endpoint_id: endpoint,
    };
    let r = backups.restore_last_good(&mut state, &mut reg, now())?;
    println!("{r:#?}");
    if !r.is_complete() {
        return Err("sebagian isi gagal dipulihkan".into());
    }
    Ok(())
}

pub fn repair() -> R {
    let p = paths()?;
    if data_dir_missing(&p) {
        return Err(format!(
            "Mic Studio belum terpasang ({} belum ada)",
            p.data_dir.display()
        )
        .into());
    }
    let _lock = super::secure_dir::prepare(&p)?;
    InitGuard::new(FileMarker {
        path: guard_path(&p.data_dir),
    })
    .reset_by_user()?;
    println!("Penanda inisialisasi direset. Cabut-pasang headset untuk memuat ulang APO.");
    Ok(())
}

pub fn status() -> R {
    let p = paths()?;
    let platform = WinPlatform::new()?;
    for e in platform.capture_endpoints()? {
        let fx = platform.read_fx(&e.id)?;
        println!("{} | {} | {:?}", e.friendly_name, e.id, fx);
    }
    // Isi folder data hanya dibaca bila foldernya tidak bisa dikendalikan
    // pengguna biasa (status dijalankan tanpa mengunci folder).
    match super::secure_dir::check_readonly(&p) {
        Ok(()) => {
            let disabled = InitGuard::new(FileMarker {
                path: guard_path(&p.data_dir),
            })
            .is_disabled();
            println!("APO dinonaktifkan otomatis: {disabled}");
            println!("Health check: {:?}", crate::health::check(&platform, &p)?);
        }
        Err(e) => println!("Folder data TIDAK AMAN, isinya tidak dibaca: {e}"),
    }
    match super::dll_acl::verify_dll(&p.dll) {
        Ok(()) => println!("Izin DLL: aman"),
        Err(e) => println!("Izin DLL: TIDAK AMAN: {e}"),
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
