//! Pemasangan dan pelepasan APO (logika portabel, diuji di Linux dengan
//! platform palsu). Implementasi registry/COM sebenarnya ada di
//! `win::platform` dan **belum diuji di Windows**.
//!
//! Aturan (CLAUDE.md, PLAN.md):
//! - pelepas ditulis dan diuji lebih dulu ([`uninstall`]);
//! - registrasi hanya ke **satu** endpoint mic (pengguna biasa bisa menulis
//!   FxProperties, jadi pelepas memeriksa semua endpoint dan APO sendiri
//!   memeriksa endpoint saat dimuat);
//! - snapshot `pre-install` dibuat sebelum registry diubah;
//! - pemasangan pertama dalam mode bypass (`effects_enabled = false`);
//! - efek APO pihak lain pada endpoint tidak pernah ditimpa;
//! - kegagalan di tengah pemasangan langsung dibatalkan (rollback).

use std::io;
use std::path::{Path, PathBuf};

use backup::items::{ApoRegistration, RegistryValue, REGISTRATION_FORMAT};
use backup::store::{BackupError, SnapshotKind, PRE_INSTALL_FILE};
use backup::{BackupStore, ItemKind, RegistryStore, Storage, SystemState};

/// Nilai FxProperties yang dibaca dan ditulis MicStudio.
///
/// MicStudio dipasang sebagai **EFX** (`PKEY_FX_EndpointEffectClsid`, `,7`)
/// ditambah daftar mode pemrosesan EFX (`{d3993a3f-…},7`, REG_MULTI_SZ,
/// mode Default). DECISIONS D35, uji VM `docs/research/fase4/micstudio-apo-vm.md`:
/// tanpa daftar mode itu EFX diabaikan Windows diam-diam; dengan itu APO
/// dimuat dan berlaku juga untuk stream RAW (Edge/Chromium), yang
/// melewati SFX ("Stream effects are not used for raw streams").
/// https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture
const FX_PKEY: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}";
pub const FX_STREAM_EFFECT_CLSID: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5";
pub const FX_MODE_EFFECT_CLSID: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6";
pub const FX_ENDPOINT_EFFECT_CLSID: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7";
pub const FX_COMPOSITE_STREAM_EFFECT_CLSID: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},13";
pub const FX_COMPOSITE_MODE_EFFECT_CLSID: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},14";
pub const FX_COMPOSITE_ENDPOINT_EFFECT_CLSID: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},15";
/// Semua slot efek. Efek milik pihak lain di slot mana pun berarti endpoint
/// tidak dipasangi; CLSID kita di slot mana pun dihapus oleh pelepas.
pub const EFFECT_SLOTS: &[&str] = &[
    FX_STREAM_EFFECT_CLSID,
    FX_MODE_EFFECT_CLSID,
    FX_ENDPOINT_EFFECT_CLSID,
    FX_COMPOSITE_STREAM_EFFECT_CLSID,
    FX_COMPOSITE_MODE_EFFECT_CLSID,
    FX_COMPOSITE_ENDPOINT_EFFECT_CLSID,
];
/// Slot tempat CLSID MicStudio ditulis (EFX).
pub const OUR_FX_SLOT: &str = FX_ENDPOINT_EFFECT_CLSID;
/// Mode pemrosesan yang didukung EFX (REG_MULTI_SZ). Nomor `,7` mengikuti
/// slot EFX; terbukti di VM (D35).
pub const EFX_PROCESSING_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},7";
/// `AUDIO_SIGNALPROCESSINGMODE_DEFAULT`.
pub const SIGNALPROCESSINGMODE_DEFAULT: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";
/// Nilai yang dibaca [`Platform::read_fx`]: semua slot efek dan mode EFX.
pub const READ_FX_VALUES: &[&str] = &[
    FX_STREAM_EFFECT_CLSID,
    FX_MODE_EFFECT_CLSID,
    FX_ENDPOINT_EFFECT_CLSID,
    FX_COMPOSITE_STREAM_EFFECT_CLSID,
    FX_COMPOSITE_MODE_EFFECT_CLSID,
    FX_COMPOSITE_ENDPOINT_EFFECT_CLSID,
    EFX_PROCESSING_MODES,
];
/// Nilai yang boleh **ditulis** [`Platform::write_fx`] (menghapus boleh untuk
/// semua [`READ_FX_VALUES`]).
pub const WRITABLE_FX_VALUES: &[&str] = &[OUR_FX_SLOT, EFX_PROCESSING_MODES];

pub use micstudio_apo::install_state::{InstallState, INSTALL_STATE_FILE};
use micstudio_apo::install_state::{INSTALL_FORMAT, INSTALL_VERSION, MAX_INSTALL_STATE_BYTES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Id endpoint MMDevice, mis. `{0.0.1.00000000}.{guid}`.
    pub id: String,
    pub friendly_name: String,
}

/// Operasi sistem yang dibutuhkan pemasang. Di Windows: MMDevice API,
/// registry HKLM, dan registrasi COM. Di tes: palsu dalam memori.
pub trait Platform {
    /// Endpoint capture yang aktif.
    fn capture_endpoints(&self) -> io::Result<Vec<Endpoint>>;
    /// Id mic default Windows (peran Console), `None` bila tidak ada mic.
    /// Dipakai bila `--endpoint` tidak diberikan (D48).
    fn default_capture_endpoint(&self) -> io::Result<Option<String>>;
    /// Format perangkat endpoint (rate, kanal) dari Windows, `None` bila
    /// tidak terbaca. Dipakai health check (D49).
    fn capture_format(&self, endpoint_id: &str) -> io::Result<Option<(u32, u32)>>;
    /// Id semua endpoint audio, capture **dan** render, aktif atau tidak.
    /// Dipakai untuk mencari CLSID kita yang mungkin ditulis ke endpoint lain
    /// (FxProperties bisa ditulis pengguna biasa).
    fn all_endpoint_ids(&self) -> io::Result<Vec<String>>;
    /// Nilai FxProperties endpoint yang namanya ada di [`READ_FX_VALUES`].
    /// Kind: `string` (REG_SZ), `multi_sz` (REG_MULTI_SZ, entri dipisah `;`),
    /// selain itu `binary_hex`.
    fn read_fx(&self, endpoint_id: &str) -> io::Result<Vec<RegistryValue>>;
    /// Tulis `set` (hanya [`WRITABLE_FX_VALUES`]) lalu hapus `remove` (hanya
    /// [`READ_FX_VALUES`]). Key FxProperties tidak pernah dibuat.
    fn write_fx(
        &mut self,
        endpoint_id: &str,
        set: &[RegistryValue],
        remove: &[&str],
    ) -> io::Result<()>;
    fn com_registered(&self, clsid: &str) -> io::Result<bool>;
    fn register_com(&mut self, clsid: &str, dll: &Path) -> io::Result<()>;
    /// Hapus registrasi COM dan entri `AudioProcessingObjects` milik kita.
    /// `Ok(true)` bila ada yang dihapus (sebagian pun dihitung).
    fn unregister_com(&mut self, clsid: &str) -> io::Result<bool>;
}

#[derive(Debug)]
pub enum InstallError {
    /// Tidak ada mic default yang aktif, dan `--endpoint` tidak diberikan.
    NoTargetEndpoint,
    UnknownEndpoint(String),
    /// Endpoint sudah memakai APO lain. Tidak ditimpa.
    ForeignEffect(String),
    /// CLSID kita sudah terpasang di endpoint lain.
    AlreadyOnOtherEndpoint(String),
    /// Endpoint yang tercatat saat pemasangan (masih memuat CLSID kita)
    /// sedang tidak aktif, mis. headset dicabut.
    InstalledEndpointInactive(String),
    NotInstalled,
    Backup(BackupError),
    Io(io::Error),
    /// Langkah gagal; rollback sudah dijalankan (hasilnya disertakan).
    RolledBack {
        step: &'static str,
        cause: String,
        rollback: Result<UninstallReport, String>,
    },
    VerifyFailed(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoTargetEndpoint => write!(
                f,
                "no active default microphone; pick one with --endpoint (ids are listed by --status)"
            ),
            Self::UnknownEndpoint(id) => write!(f, "endpoint {id:?} does not exist"),
            Self::ForeignEffect(c) => {
                write!(
                    f,
                    "the endpoint already uses another effect ({c}); not overwritten"
                )
            }
            Self::AlreadyOnOtherEndpoint(id) => {
                write!(f, "the APO is already installed on another endpoint ({id})")
            }
            Self::InstalledEndpointInactive(id) => write!(
                f,
                "MicStudio is installed on a microphone that is not connected ({id});                  plug it in and try again"
            ),
            Self::NotInstalled => write!(f, "MicStudio APO is not installed"),
            Self::Backup(e) => write!(f, "backup: {e}"),
            Self::Io(e) => write!(f, "{e}"),
            Self::RolledBack {
                step,
                cause,
                rollback,
            } => write!(
                f,
                "step {step} failed ({cause}); rollback {}",
                if rollback.is_ok() {
                    "succeeded"
                } else {
                    "FAILED"
                }
            ),
            Self::VerifyFailed(s) => write!(f, "verification failed: {s}"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<io::Error> for InstallError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<BackupError> for InstallError {
    fn from(e: BackupError) -> Self {
        Self::Backup(e)
    }
}

/// [`RegistryStore`] untuk satu endpoint: mengekspor/impor nilai FxProperties
/// yang dikelola. Ekspor selalu `Some` (daftar kosong = "tidak ada efek"),
/// sehingga snapshot pre-install mencatat kondisi asli dengan lengkap.
pub struct EndpointRegistry<'a, P: Platform> {
    pub platform: &'a mut P,
    pub endpoint_id: String,
}

impl<P: Platform> RegistryStore for EndpointRegistry<'_, P> {
    fn export_apo_registration(&self) -> io::Result<Option<Vec<u8>>> {
        let values = self.platform.read_fx(&self.endpoint_id)?;
        let r = ApoRegistration {
            format: REGISTRATION_FORMAT.into(),
            version: 1,
            endpoint_id: self.endpoint_id.clone(),
            values,
        };
        serde_json::to_vec(&r)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    fn import_apo_registration(&mut self, data: &[u8]) -> io::Result<()> {
        let invalid = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        backup::items::validate_item(ItemKind::ApoRegistration, data)
            .map_err(|e| invalid(&e.to_string()))?;
        let r: ApoRegistration =
            serde_json::from_slice(data).map_err(|e| invalid(&e.to_string()))?;
        if r.endpoint_id != self.endpoint_id {
            return Err(invalid("snapshot is for another endpoint"));
        }
        // Hanya nilai yang dikelola yang boleh ditulis dari snapshot, dan
        // isinya hanya boleh CLSID kita: snapshot di ProgramData bisa ditanam
        // pengguna biasa, sedangkan impor berjalan sebagai admin ke HKLM.
        // Nilai milik pihak lain (APO vendor, efek komposit) tidak pernah
        // ditulis maupun dihapus.
        if r.values.iter().any(|v| {
            !(v.name == OUR_FX_SLOT && v.kind == "string" && is_our_clsid(&v.data))
                && v.name != EFX_PROCESSING_MODES
        }) {
            return Err(invalid(
                "snapshot contains registry values MicStudio does not manage",
            ));
        }
        // Pemulihan cadangan tidak pernah mengubah registrasi APO: memasang
        // atau melepas hanya lewat --install/--uninstall (yang juga mengurus
        // COM dan install.json). Bila snapshot berbeda dari kondisi sekarang,
        // item ini dilaporkan gagal (RestoreReport::failed), registry tidak
        // disentuh.
        let cur = self.platform.read_fx(&self.endpoint_id)?;
        if our_slot_clsid(&cur) == our_slot_clsid(&r.values) {
            Ok(())
        } else {
            Err(invalid(
                "registrasi APO berbeda dari snapshot; tidak diubah lewat pemulihan \
                 (pakai --install atau --uninstall)",
            ))
        }
    }
}

/// Lokasi data aplikasi.
#[derive(Debug, Clone)]
pub struct Paths {
    /// `C:\ProgramData\MicStudio` (berisi install.json, `guard\`, dan
    /// `user\active.json`; D42).
    pub data_dir: PathBuf,
    /// Folder cadangan (`...\MicStudio\backups`).
    pub backup_dir: PathBuf,
    /// DLL APO yang didaftarkan (di Program Files, hanya bisa ditulis admin).
    pub dll: PathBuf,
}

pub struct Context<'a, P: Platform, S: Storage, St: SystemState> {
    pub platform: &'a mut P,
    pub backups: &'a BackupStore<S>,
    pub state: &'a mut St,
    pub paths: &'a Paths,
    pub clsid: &'static str,
    pub now_unix: u64,
}

/// Pilih tepat satu endpoint (D48: MicStudio untuk mic apa pun).
/// `explicit` = id dari `--endpoint`; tanpa itu dipakai mic default Windows
/// (`default`), yang juga dipakai aplikasi lain. Endpoint harus aktif.
pub fn select_endpoint(
    list: &[Endpoint],
    explicit: Option<&str>,
    default: Option<&str>,
) -> Result<Endpoint, InstallError> {
    if let Some(id) = explicit {
        return list
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| InstallError::UnknownEndpoint(id.into()));
    }
    default
        .and_then(|id| list.iter().find(|e| e.id == id))
        .cloned()
        .ok_or(InstallError::NoTargetEndpoint)
}

fn our_value(clsid: &str) -> RegistryValue {
    RegistryValue {
        name: OUR_FX_SLOT.into(),
        kind: "string".into(),
        data: clsid.into(),
    }
}

fn our_modes_value() -> RegistryValue {
    RegistryValue {
        name: EFX_PROCESSING_MODES.into(),
        kind: "multi_sz".into(),
        data: SIGNALPROCESSINGMODE_DEFAULT.into(),
    }
}

/// CLSID MicStudio (rilis atau debug). Huruf besar/kecil diabaikan agar nilai
/// yang ditulis pihak lain dengan ejaan berbeda tetap dikenali.
fn is_our_clsid(c: &str) -> bool {
    c.eq_ignore_ascii_case(micstudio_apo::clsid::CLSID_RELEASE)
        || c.eq_ignore_ascii_case(micstudio_apo::clsid::CLSID_DEBUG)
}

fn is_effect_slot(name: &str) -> bool {
    name.starts_with(FX_PKEY) && EFFECT_SLOTS.contains(&name)
}

/// Slot efek yang berisi CLSID kita.
pub(crate) fn our_slots(values: &[RegistryValue]) -> Vec<&str> {
    values
        .iter()
        .filter(|v| is_effect_slot(&v.name) && v.kind == "string" && is_our_clsid(&v.data))
        .map(|v| v.name.as_str())
        .collect()
}

/// Slot efek yang berisi efek pihak lain (apa pun bentuknya).
fn foreign_slots(values: &[RegistryValue]) -> Vec<String> {
    values
        .iter()
        .filter(|v| is_effect_slot(&v.name) && !(v.kind == "string" && is_our_clsid(&v.data)))
        .map(|v| format!("{}={}", v.name, v.data))
        .collect()
}

pub(crate) fn our_slot_clsid(values: &[RegistryValue]) -> Option<&str> {
    values
        .iter()
        .find(|v| v.name == OUR_FX_SLOT)
        .map(|v| v.data.as_str())
}

pub(crate) fn has_value(values: &[RegistryValue], name: &str) -> bool {
    values.iter().any(|v| v.name == name)
}

/// Registrasi di snapshot `pre-install`, bila ada dan sah.
fn pre_install_registration<S: Storage>(backups: &BackupStore<S>) -> Option<ApoRegistration> {
    backups.load(PRE_INSTALL_FILE).ok().and_then(|s| {
        s.items
            .iter()
            .find(|(k, _)| *k == ItemKind::ApoRegistration)
            .and_then(|(_, d)| serde_json::from_slice::<ApoRegistration>(d).ok())
    })
}

/// Endpoint tempat pemasang membuat nilai mode EFX: dari `install.json`, atau
/// bila catatan itu hilang, dari snapshot `pre-install` (mode belum ada
/// sebelum pemasangan). Folder data hanya bisa ditulis admin
/// (`win::secure_dir`); akibat terburuk snapshot palsu hanyalah terhapusnya
/// nilai mode yang isinya persis milik kita.
fn modes_created_on(state: Option<&InstallState>, pre: Option<&ApoRegistration>) -> Option<String> {
    match state {
        Some(s) => s.created_modes.then(|| s.endpoint_id.clone()),
        None => pre
            .filter(|r| !has_value(&r.values, EFX_PROCESSING_MODES))
            .map(|r| r.endpoint_id.clone()),
    }
}

pub fn read_install_state(paths: &Paths) -> Option<InstallState> {
    let b = preset::fsio::read_limited(
        &paths.data_dir.join(INSTALL_STATE_FILE),
        MAX_INSTALL_STATE_BYTES,
    )
    .ok()?;
    InstallState::parse(&b)
}

// ------------------------------------------------------------ Pelepas ----

#[derive(Debug, Default, PartialEq, Eq)]
pub struct UninstallReport {
    pub endpoint_id: Option<String>,
    pub registry_restored: bool,
    pub com_unregistered: bool,
    pub files_removed: Vec<String>,
    /// Folder `user\` gagal dihapus (mis. berkas diberi atribut read-only
    /// oleh pengguna). Bukan galat fatal: APO sudah tidak terdaftar, jadi
    /// sisa folder itu tidak dibaca siapa pun. Pesan untuk pengguna.
    pub user_dir_left: Option<String>,
}

/// Hapus nilai FxProperties yang berisi CLSID kita (slot efek mana pun) pada
/// `candidates`, lalu hapus registrasi COM kedua CLSID.
///
/// `created_modes_on`: endpoint tempat pemasang membuat nilai mode EFX
/// (dari `install.json`). Nilai itu dihapus hanya di sana, hanya bila isinya
/// masih persis yang kita tulis, dan hanya bila tidak ada EFX lain yang
/// memakainya. Tanpa `install.json` nilai itu dibiarkan: ia tidak memuat
/// apa pun tanpa CLSID EFX.
///
/// Catatan: pengguna biasa bisa menulis FxProperties, jadi nilai bisa berubah
/// di antara baca dan hapus. Akibat terburuknya nilai yang baru ditulis
/// pengguna itu ikut terhapus; tidak ada nilai yang ditulis dari data luar.
fn remove_registration<P: Platform>(
    platform: &mut P,
    candidates: Vec<String>,
    created_modes_on: Option<&str>,
    report: &mut UninstallReport,
) -> Result<(), InstallError> {
    let mut seen = Vec::new();
    for ep in candidates {
        if seen.contains(&ep) {
            continue;
        }
        seen.push(ep.clone());
        let cur = match platform.read_fx(&ep) {
            Ok(v) => v,
            // Id tidak sah (mis. dari snapshot rusak/ditanam): lewati.
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => continue,
            Err(e) => return Err(e.into()),
        };
        let mut remove: Vec<&str> = our_slots(&cur);
        if created_modes_on == Some(ep.as_str())
            && cur.contains(&our_modes_value())
            && foreign_slots(&cur).is_empty()
        {
            remove.push(EFX_PROCESSING_MODES);
        }
        if !remove.is_empty() {
            platform.write_fx(&ep, &[], &remove)?;
            report.registry_restored = true;
            report.endpoint_id.get_or_insert(ep);
        }
    }
    for clsid in [
        micstudio_apo::clsid::CLSID_RELEASE,
        micstudio_apo::clsid::CLSID_DEBUG,
    ] {
        // Dipanggil tanpa syarat: registrasi setengah jadi (misalnya hanya
        // entri AudioProcessingObjects) juga harus bersih.
        if platform.unregister_com(clsid)? {
            report.com_unregistered = true;
        }
    }
    Ok(())
}

/// Pelepasan darurat bila folder data tidak tepercaya (lihat
/// `win::secure_dir`): hanya registry dan COM, tanpa membaca atau menghapus
/// berkas apa pun di folder data. Semua endpoint diperiksa, karena
/// `install.json` dan snapshot tidak bisa dipercaya. Nilai mode EFX yang
/// mungkin dibuat pemasang dibiarkan (tanpa CLSID EFX ia tidak memuat apa pun).
pub fn uninstall_registry_only<P: Platform>(
    platform: &mut P,
) -> Result<UninstallReport, InstallError> {
    let mut report = UninstallReport::default();
    let candidates = platform.all_endpoint_ids()?;
    remove_registration(platform, candidates, None, &mut report)?;
    Ok(report)
}

/// Lepas APO: hapus nilai FxProperties yang menunjuk CLSID kita, hapus
/// registrasi COM, hapus berkas kendali. Preset pengguna dan cadangan
/// **tidak** dihapus. Aman dijalankan berulang dan saat pemasangan setengah jadi.
///
/// Pemasang hanya mau memasang pada endpoint tanpa efek apa pun (lihat
/// [`install`]), jadi kondisi asli selalu "tidak ada efek". Karena itu
/// pelepas cukup menghapus nilai milik kita, tanpa pernah menulis
/// data dari snapshot (yang bisa rusak atau ditanam pengguna biasa). Snapshot
/// `pre-install` hanya dipakai untuk mengetahui endpoint bila `install.json`
/// hilang; bila rusak, diabaikan.
///
/// Endpoint tidak harus aktif: key MMDevices tetap ada saat perangkat dicabut,
/// sehingga nilainya tetap bisa dihapus.
pub fn uninstall<P: Platform, S: Storage, St: SystemState>(
    ctx: &mut Context<'_, P, S, St>,
) -> Result<UninstallReport, InstallError> {
    let mut report = UninstallReport::default();
    let pre = pre_install_registration(ctx.backups);
    let pre_endpoint = pre.as_ref().map(|r| r.endpoint_id.clone());
    let state = read_install_state(ctx.paths);
    let state_endpoint = state.as_ref().map(|s| s.endpoint_id.clone());
    let created_modes_on = modes_created_on(state.as_ref(), pre.as_ref());

    // Kandidat: endpoint tercatat, plus semua endpoint capture dan render
    // (agar nilai kita tidak tertinggal bila install.json dan snapshot hilang,
    // atau bila CLSID kita ditulis pengguna ke endpoint lain).
    let mut candidates: Vec<String> = state_endpoint
        .iter()
        .chain(&pre_endpoint)
        .cloned()
        .collect();
    candidates.extend(ctx.platform.all_endpoint_ids()?);
    remove_registration(
        &mut *ctx.platform,
        candidates,
        created_modes_on.as_deref(),
        &mut report,
    )?;
    if report.endpoint_id.is_none() {
        report.endpoint_id = state_endpoint.or(pre_endpoint);
    }

    let guard = format!(
        "{}/{}",
        micstudio_apo::ffi::GUARD_DIR,
        micstudio_apo::ffi::GUARD_FILE
    );
    for (f, path) in [
        (
            INSTALL_STATE_FILE.to_string(),
            ctx.paths.data_dir.join(INSTALL_STATE_FILE),
        ),
        // Lokasi lama (sebelum D42), bila masih ada.
        (
            micstudio_apo::ffi::ACTIVE_FILE.to_string(),
            ctx.paths.data_dir.join(micstudio_apo::ffi::ACTIVE_FILE),
        ),
        (guard, micstudio_apo::ffi::guard_path(&ctx.paths.data_dir)),
    ] {
        match std::fs::remove_file(path) {
            Ok(()) => report.files_removed.push(f),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    // Folder penanda (satu-satunya yang ditulisi APO) dihapus beserta sisa
    // berkas sementara; link tidak diikuti. Folder data dipertahankan (cadangan).
    let guard_dir = ctx.paths.data_dir.join(micstudio_apo::ffi::GUARD_DIR);
    match std::fs::read_dir(&guard_dir) {
        Ok(entries) => {
            for e in entries {
                let path = e?.path();
                if std::fs::symlink_metadata(&path)?.is_file() {
                    std::fs::remove_file(&path)?;
                }
            }
            std::fs::remove_dir(&guard_dir)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    // Isi folder pengguna dikendalikan pengguna: kegagalannya tidak boleh
    // menghentikan pelepasan (registry sudah bersih di atas).
    if let Err(e) = remove_user_dir(ctx.paths, &mut report) {
        report.user_dir_left = Some(format!(
            "{} was not removed: {e}; delete it manually as admin",
            ctx.paths
                .data_dir
                .join(micstudio_apo::ffi::USER_DIR)
                .display()
        ));
    }
    Ok(report)
}

/// Hapus satu entri folder pengguna tanpa mengikuti tautan. Tautan ke folder
/// (symlink/junction) hanya bisa dihapus dengan `remove_dir`; bila itu juga
/// gagal, galat `remove_file` yang dilaporkan, karena itulah sebab sebenarnya
/// (mis. berkas sedang dipakai), bukan "bukan folder" dari percobaan kedua.
fn remove_user_entry(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(file_err) => std::fs::remove_dir(path).map_err(|_| file_err),
    }
}

/// Hapus folder pengguna (D42) beserta isinya. Isinya tidak tepercaya:
/// entri dihapus tanpa mengikuti tautan (yang terhapus tautannya, bukan
/// target), dan subfolder sungguhan tidak mungkin ada (pengguna tidak punya
/// hak membuat folder di sana), jadi ditolak bila ditemukan.
fn remove_user_dir(paths: &Paths, report: &mut UninstallReport) -> Result<(), InstallError> {
    let dir = paths.data_dir.join(micstudio_apo::ffi::USER_DIR);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    for e in entries {
        let e = e?;
        let path = e.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            return Err(io::Error::other(format!(
                "{} is a folder; delete it manually and try again",
                path.display()
            ))
            .into());
        }
        remove_user_entry(&path)?;
        if e.file_name() == micstudio_apo::ffi::ACTIVE_FILE {
            report.files_removed.push(format!(
                "{}/{}",
                micstudio_apo::ffi::USER_DIR,
                micstudio_apo::ffi::ACTIVE_FILE
            ));
        }
    }
    std::fs::remove_dir(&dir)?;
    Ok(())
}

/// Tulis ulang `user\active.json` (D42). Folder itu bisa ditulis pengguna,
/// jadi berkas lama hanya dibaca tanpa mengikuti tautan, dan berkas baru
/// dibuat lalu di-rename ([`preset::fsio::write_new_then_rename`]): tautan
/// tanaman diganti, targetnya tidak tersentuh. Berkas baru mewarisi izin
/// folder saat ini (mis. setelah SID pengguna berganti).
///
/// `keep_valid`: isi lama yang sah dipertahankan; selain itu (atau bila
/// tidak sah) diganti konfigurasi mode bypass (efek mati).
pub fn rewrite_active(paths: &Paths, keep_valid: bool) -> Result<(), String> {
    let path = micstudio_apo::ffi::active_path(&paths.data_dir);
    let old = keep_valid
        .then(|| {
            preset::fsio::read_limited_nofollow(&path, preset::settings::MAX_ACTIVE_BYTES).ok()
        })
        .flatten()
        .filter(|b| {
            matches!(
                preset::decide_active(Some(b)),
                preset::ActiveDecision::Apply { .. }
            )
        });
    let bytes = match old {
        Some(b) => b,
        None => {
            let flat = preset::builtin("flat").ok_or("flat preset is missing")?;
            preset::ActiveConfig::new(flat.preset, false, preset::Profile::Hemat)
                .to_json()
                .map_err(|e| e.to_string())?
        }
    };
    preset::fsio::write_new_then_rename(&path, &bytes).map_err(|e| e.to_string())
}

// ----------------------------------------------------------- Pemasang ----

#[derive(Debug, PartialEq, Eq)]
pub struct InstallReport {
    pub endpoint: Endpoint,
    pub pre_install_snapshot: String,
    pub already_installed: bool,
    /// Nilai registry kita sudah ada, tetapi COM atau berkas kendali hilang
    /// dan sudah dilengkapi lagi.
    pub repaired: bool,
}

/// Endpoint tercatat di `install.json` yang slot kita masih berisi CLSID ini:
/// tujuan pembaruan tanpa `--endpoint`, walau mic default sudah berganti.
/// Butuh keduanya: FxProperties bisa ditulis pengguna biasa, sedangkan
/// `install.json` hanya bisa ditulis admin (`win::secure_dir`).
fn recorded_target<P: Platform>(
    platform: &P,
    recorded: Option<&str>,
    clsid: &str,
) -> Option<String> {
    let id = recorded?;
    let fx = platform.read_fx(id).ok()?;
    our_slot_clsid(&fx)
        .is_some_and(|c| c.eq_ignore_ascii_case(clsid))
        .then(|| id.to_owned())
}

/// Pemeriksaan awal pemasangan, baca-saja (registry dan daftar endpoint).
/// Pemanggil menjalankannya sebelum langkah apa pun yang mengubah sistem,
/// termasuk penyalinan DLL dan penyiapan folder data di `win::cli`, agar
/// kegagalan di sini tidak meninggalkan apa pun.
///
/// Tanpa `explicit_endpoint`: endpoint dari pemasangan sebelumnya
/// (`recorded_endpoint`, dari `install.json`) bila CLSID kita masih ada di
/// sana, selain itu mic default Windows (D48).
pub fn preflight<P: Platform>(
    platform: &P,
    explicit_endpoint: Option<&str>,
    recorded_endpoint: Option<&str>,
    clsid: &str,
) -> Result<Endpoint, InstallError> {
    let list = platform.capture_endpoints()?;
    let recorded = match explicit_endpoint {
        Some(_) => None,
        None => recorded_target(platform, recorded_endpoint, clsid),
    };
    let ep = match (explicit_endpoint, recorded) {
        (Some(id), _) => select_endpoint(&list, Some(id), None)?,
        (None, Some(id)) => list
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or(InstallError::InstalledEndpointInactive(id))?,
        (None, None) => {
            let default = platform.default_capture_endpoint()?;
            select_endpoint(&list, None, default.as_deref())?
        }
    };
    for other in platform.all_endpoint_ids()? {
        if other != ep.id && !our_slots(&platform.read_fx(&other)?).is_empty() {
            return Err(InstallError::AlreadyOnOtherEndpoint(other));
        }
    }
    let current = platform.read_fx(&ep.id)?;
    let foreign = foreign_slots(&current);
    if !foreign.is_empty() {
        return Err(InstallError::ForeignEffect(foreign.join(", ")));
    }
    let ours = our_slots(&current);
    if !ours.is_empty() && (ours != [OUR_FX_SLOT] || our_slot_clsid(&current) != Some(clsid)) {
        // CLSID kita di slot lain atau dengan profil lain: bukan hasil
        // pemasangan ini. Bersihkan dulu lewat --uninstall.
        return Err(InstallError::ForeignEffect(
            "MicStudio CLSID is in another slot or profile; run --uninstall first".into(),
        ));
    }
    Ok(ep)
}

/// Pasang APO pada satu endpoint, dalam mode bypass.
pub fn install<P: Platform, S: Storage, St: SystemState>(
    ctx: &mut Context<'_, P, S, St>,
    explicit_endpoint: Option<&str>,
) -> Result<InstallReport, InstallError> {
    // 1. Pemeriksaan awal (belum mengubah apa pun). Diulang di sini karena
    //    kondisi bisa berubah sejak pemanggil menjalankan `preflight`.
    let prev_state = read_install_state(ctx.paths);
    let ep = preflight(
        &*ctx.platform,
        explicit_endpoint,
        prev_state.as_ref().map(|s| s.endpoint_id.as_str()),
        ctx.clsid,
    )?;
    let current = ctx.platform.read_fx(&ep.id)?;
    let ours = our_slots(&current);
    let mut repair = false;
    if !ours.is_empty() {
        let state_ok = prev_state
            .as_ref()
            .is_some_and(|s| s.endpoint_id == ep.id && s.clsid == ctx.clsid);
        if state_ok
            && has_value(&current, EFX_PROCESSING_MODES)
            && ctx.platform.com_registered(ctx.clsid)?
        {
            return Ok(InstallReport {
                endpoint: ep,
                pre_install_snapshot: PRE_INSTALL_FILE.into(),
                already_installed: true,
                repaired: false,
            });
        }
        // Setengah terpasang (mis. COM, install.json, atau mode EFX hilang).
        repair = true;
    }
    let modes_absent = !has_value(&current, EFX_PROCESSING_MODES);
    // Saat perbaikan, catatan lama tetap berlaku bila untuk endpoint yang sama.
    let created_modes = modes_absent
        || (repair
            && modes_created_on(
                prev_state.as_ref(),
                pre_install_registration(ctx.backups).as_ref(),
            )
            .is_some_and(|id| id == ep.id));

    // 2. Snapshot pre-install (sekali seumur pemasangan; yang lama dipertahankan).
    //    Saat perbaikan, kondisi sekarang sudah memuat nilai kita: tidak dicatat.
    if !repair {
        let reg = EndpointRegistry {
            platform: &mut *ctx.platform,
            endpoint_id: ep.id.clone(),
        };
        match ctx.backups.create(
            &*ctx.state,
            &reg,
            SnapshotKind::PreInstall,
            "Before APO install",
            ctx.now_unix,
        ) {
            Ok(_) | Err(BackupError::AlreadyExists(_)) => {}
            Err(e) => return Err(e.into()),
        }
    }

    // 3. Langkah yang mengubah sistem; gagal = rollback.
    let steps = |ctx: &mut Context<'_, P, S, St>| -> Result<(), (&'static str, String)> {
        std::fs::create_dir_all(&ctx.paths.data_dir).map_err(|e| ("data folder", e.to_string()))?;
        // Folder penanda inisialisasi (satu-satunya yang ditulisi APO). Di
        // Windows sudah dibuat dengan DACL-nya oleh `win::secure_dir::prepare`.
        std::fs::create_dir_all(ctx.paths.data_dir.join(micstudio_apo::ffi::GUARD_DIR))
            .map_err(|e| ("guard folder", e.to_string()))?;
        let st = InstallState {
            format: INSTALL_FORMAT.into(),
            version: INSTALL_VERSION,
            endpoint_id: ep.id.clone(),
            clsid: ctx.clsid.into(),
            created_modes,
        };
        let b = serde_json::to_vec_pretty(&st).map_err(|e| ("install.json", e.to_string()))?;
        preset::fsio::atomic_write(&ctx.paths.data_dir.join(INSTALL_STATE_FILE), &b)
            .map_err(|e| ("install.json", e.to_string()))?;
        // Folder pengguna (D42). Di Windows sudah dibuat dengan DACL tahap
        // pertama (admin saja) oleh `win::secure_dir::open_user_dir`.
        std::fs::create_dir_all(ctx.paths.data_dir.join(micstudio_apo::ffi::USER_DIR))
            .map_err(|e| ("user folder", e.to_string()))?;
        // Mode bypass (efek mati sampai pengguna menyalakannya); saat
        // perbaikan, konfigurasi pengguna yang sah dipertahankan.
        rewrite_active(ctx.paths, repair).map_err(|e| ("active.json", e))?;
        ctx.platform
            .register_com(ctx.clsid, &ctx.paths.dll)
            .map_err(|e| ("COM registration", e.to_string()))?;
        // Mode EFX lebih dulu: nilai CLSID adalah yang membuat APO dimuat.
        let mut set = Vec::new();
        if modes_absent {
            set.push(our_modes_value());
        }
        set.push(our_value(ctx.clsid));
        ctx.platform
            .write_fx(&ep.id, &set, &[])
            .map_err(|e| ("FxProperties", e.to_string()))?;
        let after = ctx
            .platform
            .read_fx(&ep.id)
            .map_err(|e| ("verifikasi", e.to_string()))?;
        if our_slot_clsid(&after) != Some(ctx.clsid) || !has_value(&after, EFX_PROCESSING_MODES) {
            return Err(("verification", "registry values do not match".into()));
        }
        Ok(())
    };
    if let Err((step, cause)) = steps(ctx) {
        let rollback = uninstall(ctx).map_err(|e| e.to_string());
        return Err(InstallError::RolledBack {
            step,
            cause,
            rollback,
        });
    }
    Ok(InstallReport {
        endpoint: ep,
        pre_install_snapshot: PRE_INSTALL_FILE.into(),
        already_installed: false,
        repaired: repair,
    })
}

// ---------------------------------------------------------------- Tes ----

#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::collections::BTreeMap;

    /// Registry palsu: seluruh "sistem" sebagai peta string, sehingga
    /// sebelum/sesudah bisa dibandingkan utuh.
    #[derive(Debug, Default, Clone)]
    pub struct FakePlatform {
        /// Endpoint capture aktif.
        pub endpoints: Vec<Endpoint>,
        /// Endpoint lain (render, atau capture tidak aktif): hanya id.
        pub others: Vec<String>,
        pub reg: BTreeMap<String, String>,
        /// Mic default Windows (peran Console).
        pub default: Option<String>,
        /// Format perangkat per endpoint; tanpa entri dianggap mono 48 kHz.
        pub formats: BTreeMap<String, (u32, u32)>,
        pub fail_write_fx: bool,
        pub fail_register: bool,
    }

    impl FakePlatform {
        pub fn new(names: &[(&str, &str)]) -> Self {
            // Seperti Windows: mic pertama menjadi default.
            let mut p = Self {
                default: names.first().map(|(id, _)| (*id).into()),
                ..Self::default()
            };
            for (id, name) in names {
                p.endpoints.push(Endpoint {
                    id: (*id).into(),
                    friendly_name: (*name).into(),
                });
                // Nilai lain yang tidak dikelola: tidak boleh tersentuh.
                p.reg
                    .insert(format!("ep:{id}:{{other}},3"), "driver".into());
            }
            p
        }
    }

    impl Platform for FakePlatform {
        fn capture_endpoints(&self) -> io::Result<Vec<Endpoint>> {
            Ok(self.endpoints.clone())
        }
        fn default_capture_endpoint(&self) -> io::Result<Option<String>> {
            Ok(self.default.clone())
        }
        fn capture_format(&self, ep: &str) -> io::Result<Option<(u32, u32)>> {
            Ok(Some(self.formats.get(ep).copied().unwrap_or((48_000, 1))))
        }
        fn all_endpoint_ids(&self) -> io::Result<Vec<String>> {
            Ok(self
                .endpoints
                .iter()
                .map(|e| e.id.clone())
                .chain(self.others.iter().cloned())
                .collect())
        }
        fn read_fx(&self, ep: &str) -> io::Result<Vec<RegistryValue>> {
            Ok(READ_FX_VALUES
                .iter()
                .filter_map(|n| {
                    self.reg
                        .get(&format!("ep:{ep}:{n}"))
                        .map(|d| RegistryValue {
                            name: (*n).into(),
                            kind: if *n == EFX_PROCESSING_MODES {
                                "multi_sz"
                            } else {
                                "string"
                            }
                            .into(),
                            data: d.clone(),
                        })
                })
                .collect())
        }
        fn write_fx(&mut self, ep: &str, set: &[RegistryValue], remove: &[&str]) -> io::Result<()> {
            if self.fail_write_fx {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            for v in set {
                assert!(WRITABLE_FX_VALUES.contains(&v.name.as_str()));
                self.reg
                    .insert(format!("ep:{ep}:{}", v.name), v.data.clone());
            }
            for n in remove {
                assert!(READ_FX_VALUES.contains(n));
                self.reg.remove(&format!("ep:{ep}:{n}"));
            }
            Ok(())
        }
        fn com_registered(&self, clsid: &str) -> io::Result<bool> {
            Ok(self.reg.contains_key(&format!("com:{clsid}")))
        }
        fn register_com(&mut self, clsid: &str, dll: &Path) -> io::Result<()> {
            if self.fail_register {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            self.reg
                .insert(format!("com:{clsid}"), dll.display().to_string());
            Ok(())
        }
        fn unregister_com(&mut self, clsid: &str) -> io::Result<bool> {
            Ok(self.reg.remove(&format!("com:{clsid}")).is_some())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakePlatform;
    use super::*;
    use backup::{DirStorage, FolderState};

    const CLOUD: &str = "{0.0.1.00000000}.{cloud3}";
    const OTHER: &str = "{0.0.1.00000000}.{webcam}";
    const RENDER: &str = "{0.0.0.00000000}.{headphones}";

    struct Env {
        root: PathBuf,
        paths: Paths,
        store: BackupStore<DirStorage>,
        state: FolderState,
    }

    impl Env {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("micstudio-install-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let paths = Paths {
                data_dir: root.join("data"),
                backup_dir: root.join("data/backups"),
                dll: root.join("MicStudioApo.dll"),
            };
            std::fs::create_dir_all(&paths.data_dir).unwrap();
            let store = BackupStore::new(DirStorage::open(&paths.backup_dir).unwrap(), "0.1.0");
            let state = FolderState::new(&paths.data_dir).unwrap();
            Self {
                root,
                paths,
                store,
                state,
            }
        }
        fn ctx<'a>(
            &'a mut self,
            p: &'a mut FakePlatform,
        ) -> Context<'a, FakePlatform, DirStorage, FolderState> {
            Context {
                platform: p,
                backups: &self.store,
                state: &mut self.state,
                paths: &self.paths,
                clsid: micstudio_apo::clsid::CLSID_RELEASE,
                now_unix: 1_700_000_000,
            }
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn platform() -> FakePlatform {
        let mut p = FakePlatform::new(&[
            (CLOUD, "Microphone (HyperX Cloud III)"),
            (OTHER, "Webcam Mic"),
        ]);
        p.others.push(RENDER.into());
        p
    }

    fn key(ep: &str, name: &str) -> String {
        format!("ep:{ep}:{name}")
    }

    #[test]
    fn uninstall_without_install_is_noop() {
        let mut env = Env::new("noop");
        let mut p = platform();
        let before = p.reg.clone();
        let r = uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(r, UninstallReport::default());
        assert_eq!(p.reg, before);
    }

    #[test]
    fn install_then_uninstall_restores_registry_exactly() {
        let mut env = Env::new("roundtrip");
        let mut p = platform();
        let before = p.reg.clone();
        let r = install(&mut env.ctx(&mut p), None).unwrap();
        assert_eq!(r.endpoint.id, CLOUD);
        assert!(!r.already_installed);
        // Hanya satu endpoint yang berubah.
        let changed: Vec<_> = p
            .reg
            .keys()
            .filter(|k| before.get(*k) != p.reg.get(*k))
            .collect();
        assert!(
            changed
                .iter()
                .all(|k| k.contains(CLOUD) || k.starts_with("com:")),
            "{changed:?}"
        );
        assert!(changed.iter().any(|k| k.contains(CLOUD)));
        // Mode bypass.
        let active = std::fs::read(micstudio_apo::ffi::active_path(&env.paths.data_dir)).unwrap();
        assert!(matches!(
            preset::decide_active(Some(&active)),
            preset::ActiveDecision::Apply {
                effects_enabled: false,
                ..
            }
        ));
        // Idempoten.
        assert!(
            install(&mut env.ctx(&mut p), None)
                .unwrap()
                .already_installed
        );

        let u = uninstall(&mut env.ctx(&mut p)).unwrap();
        assert!(u.registry_restored && u.com_unregistered);
        assert_eq!(
            p.reg, before,
            "registry harus sama persis dengan sebelum pemasangan"
        );
        assert!(!env
            .paths
            .data_dir
            .join(micstudio_apo::ffi::USER_DIR)
            .exists());
        assert!(
            env.paths.backup_dir.join(PRE_INSTALL_FILE).exists(),
            "cadangan disimpan"
        );
        // Pelepasan kedua tetap aman.
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(p.reg, before);
    }

    #[test]
    fn failure_mid_install_rolls_back() {
        for which in ["fx", "com"] {
            let mut env = Env::new(&format!("rollback-{which}"));
            let mut p = platform();
            p.fail_write_fx = which == "fx";
            p.fail_register = which == "com";
            let before = p.reg.clone();
            let e = install(&mut env.ctx(&mut p), None).unwrap_err();
            match e {
                InstallError::RolledBack { rollback, .. } => {
                    assert!(rollback.is_ok(), "rollback harus berhasil: {rollback:?}");
                }
                other => panic!("harus rollback: {other}"),
            }
            p.fail_write_fx = false;
            uninstall(&mut env.ctx(&mut p)).unwrap();
            assert_eq!(p.reg, before);
        }
    }

    /// Pembaruan lewat Setup (tanpa `--endpoint`) setelah mic default
    /// berganti: tetap memakai endpoint pemasangan sebelumnya.
    #[test]
    fn reinstall_uses_recorded_endpoint_not_new_default() {
        let mut env = Env::new("recorded");
        let mut p = platform();
        let first = install(&mut env.ctx(&mut p), None).unwrap();
        assert_eq!(first.endpoint.id, CLOUD);
        p.default = Some(OTHER.into());
        let again = install(&mut env.ctx(&mut p), None).unwrap();
        assert_eq!(again.endpoint.id, CLOUD);
        assert!(again.already_installed);
        // `--endpoint` eksplisit tetap menang (dan ditolak karena sudah di CLOUD).
        assert!(matches!(
            install(&mut env.ctx(&mut p), Some(OTHER)),
            Err(InstallError::AlreadyOnOtherEndpoint(id)) if id == CLOUD
        ));
        // Mic terpasang dicabut: pesan jelas, tidak pindah ke mic default.
        let before = p.reg.clone();
        p.endpoints.retain(|e| e.id != CLOUD);
        assert!(matches!(
            install(&mut env.ctx(&mut p), None),
            Err(InstallError::InstalledEndpointInactive(id)) if id == CLOUD
        ));
        assert_eq!(p.reg, before);
    }

    /// Catatan `install.json` tanpa CLSID kita di endpoint itu diabaikan
    /// (kembali ke mic default), dan CLSID tanaman tanpa catatan tidak
    /// mengarahkan pemasangan.
    #[test]
    fn recorded_endpoint_needs_both_record_and_clsid() {
        let clsid = micstudio_apo::clsid::CLSID_RELEASE;
        let p = platform();
        assert_eq!(preflight(&p, None, Some(OTHER), clsid).unwrap().id, CLOUD);
        let mut planted = platform();
        planted.reg.insert(key(OTHER, OUR_FX_SLOT), clsid.into());
        assert!(matches!(
            preflight(&planted, None, None, clsid),
            Err(InstallError::AlreadyOnOtherEndpoint(id)) if id == OTHER
        ));
        assert_eq!(
            preflight(&planted, None, Some(OTHER), clsid).unwrap().id,
            OTHER
        );
    }

    #[test]
    fn foreign_effect_is_never_overwritten() {
        for slot in EFFECT_SLOTS {
            let mut env = Env::new("foreign");
            let mut p = platform();
            p.reg.insert(key(CLOUD, slot), "{vendor-apo}".into());
            let before = p.reg.clone();
            assert!(
                matches!(
                    install(&mut env.ctx(&mut p), None),
                    Err(InstallError::ForeignEffect(_))
                ),
                "{slot}"
            );
            assert_eq!(p.reg, before);
            assert!(!env.paths.backup_dir.join(PRE_INSTALL_FILE).exists());
            // Pelepas tidak menyentuh efek pihak lain.
            uninstall(&mut env.ctx(&mut p)).unwrap();
            assert_eq!(p.reg, before);
        }
    }

    #[test]
    fn writes_efx_and_processing_mode() {
        let mut env = Env::new("efx");
        let mut p = platform();
        install(&mut env.ctx(&mut p), None).unwrap();
        assert_eq!(
            p.reg.get(&key(CLOUD, OUR_FX_SLOT)).map(String::as_str),
            Some(micstudio_apo::clsid::CLSID_RELEASE)
        );
        assert_eq!(
            p.reg
                .get(&key(CLOUD, EFX_PROCESSING_MODES))
                .map(String::as_str),
            Some(SIGNALPROCESSINGMODE_DEFAULT)
        );
        // SFX tidak ditulis (dilewati stream RAW; D35).
        assert!(!p.reg.contains_key(&key(CLOUD, FX_STREAM_EFFECT_CLSID)));
        assert!(read_install_state(&env.paths).unwrap().created_modes);
    }

    #[test]
    fn existing_processing_modes_are_left_alone() {
        let mut env = Env::new("modes");
        let mut p = platform();
        let driver_modes = format!("{SIGNALPROCESSINGMODE_DEFAULT};{{raw}}");
        p.reg
            .insert(key(CLOUD, EFX_PROCESSING_MODES), driver_modes.clone());
        let before = p.reg.clone();
        install(&mut env.ctx(&mut p), None).unwrap();
        assert_eq!(
            p.reg.get(&key(CLOUD, EFX_PROCESSING_MODES)),
            Some(&driver_modes)
        );
        assert!(!read_install_state(&env.paths).unwrap().created_modes);
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(p.reg, before);
    }

    #[test]
    fn clsid_written_to_other_endpoint_is_found_and_removed() {
        let mut env = Env::new("planted-render");
        let mut p = platform();
        let clean = p.reg.clone();
        // Pengguna biasa bisa menulis FxProperties: CLSID kita di endpoint render.
        for slot in [OUR_FX_SLOT, FX_STREAM_EFFECT_CLSID] {
            p.reg.insert(
                key(RENDER, slot),
                micstudio_apo::clsid::CLSID_RELEASE.to_uppercase(),
            );
        }
        assert!(matches!(
            install(&mut env.ctx(&mut p), None),
            Err(InstallError::AlreadyOnOtherEndpoint(id)) if id == RENDER
        ));
        let u = uninstall(&mut env.ctx(&mut p)).unwrap();
        assert!(u.registry_restored);
        assert_eq!(p.reg, clean);
        // Setelah dibersihkan, pemasangan dan pelepasan kembali normal.
        install(&mut env.ctx(&mut p), None).unwrap();
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(p.reg, clean);
    }

    #[test]
    fn our_clsid_in_wrong_slot_is_not_treated_as_installed() {
        let mut env = Env::new("wrong-slot");
        let mut p = platform();
        let clean = p.reg.clone();
        // Mis. sisa pemasangan SFX lama (install.json versi 2, hanya di VM uji).
        p.reg.insert(
            key(CLOUD, FX_STREAM_EFFECT_CLSID),
            micstudio_apo::clsid::CLSID_RELEASE.into(),
        );
        assert!(matches!(
            install(&mut env.ctx(&mut p), None),
            Err(InstallError::ForeignEffect(_))
        ));
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(p.reg, clean);
    }

    #[test]
    fn exactly_one_endpoint() {
        // Mic apa pun (D48): tanpa --endpoint dipakai mic default Windows,
        // bukan nama perangkat tertentu.
        let two = FakePlatform::new(&[(CLOUD, "HyperX Cloud III"), (OTHER, "EarPods")]);
        assert_eq!(
            select_endpoint(&two.endpoints, None, Some(OTHER))
                .unwrap()
                .id,
            OTHER
        );
        assert_eq!(
            select_endpoint(&two.endpoints, Some(CLOUD), Some(OTHER))
                .unwrap()
                .id,
            CLOUD
        );
        assert!(matches!(
            select_endpoint(&two.endpoints, Some("nope"), Some(OTHER)),
            Err(InstallError::UnknownEndpoint(_))
        ));
        // Tidak ada mic default, atau default tidak aktif: tidak menebak.
        assert!(matches!(
            select_endpoint(&two.endpoints, None, None),
            Err(InstallError::NoTargetEndpoint)
        ));
        assert!(matches!(
            select_endpoint(&two.endpoints, None, Some("{0.0.1.00000000}.{gone}")),
            Err(InstallError::NoTargetEndpoint)
        ));

        let mut env = Env::new("other");
        let mut p = platform();
        p.reg.insert(
            format!("ep:{OTHER}:{FX_ENDPOINT_EFFECT_CLSID}"),
            micstudio_apo::clsid::CLSID_RELEASE.into(),
        );
        assert!(matches!(
            install(&mut env.ctx(&mut p), None),
            Err(InstallError::AlreadyOnOtherEndpoint(_))
        ));
    }

    /// `preflight` menolak kasus yang sama dengan `install` tanpa menulis apa
    /// pun, sehingga `win::cli` bisa memanggilnya sebelum menyalin DLL.
    #[test]
    fn preflight_rejects_without_side_effects() {
        let clsid = micstudio_apo::clsid::CLSID_RELEASE;
        let mut none = FakePlatform::new(&[(OTHER, "Webcam")]);
        none.default = None;
        let before = none.reg.clone();
        assert!(matches!(
            preflight(&none, None, None, clsid),
            Err(InstallError::NoTargetEndpoint)
        ));
        assert_eq!(none.reg, before);

        let mut other = platform();
        other.reg.insert(
            format!("ep:{OTHER}:{FX_ENDPOINT_EFFECT_CLSID}"),
            clsid.into(),
        );
        assert!(matches!(
            preflight(&other, None, None, clsid),
            Err(InstallError::AlreadyOnOtherEndpoint(_))
        ));

        let mut foreign = platform();
        foreign.reg.insert(
            key(CLOUD, FX_STREAM_EFFECT_CLSID),
            micstudio_apo::clsid::CLSID_DEBUG.into(),
        );
        assert!(matches!(
            preflight(&foreign, None, None, clsid),
            Err(InstallError::ForeignEffect(_))
        ));

        let ok = platform();
        let before = ok.reg.clone();
        assert_eq!(preflight(&ok, None, None, clsid).unwrap().id, CLOUD);
        assert_eq!(ok.reg, before);
    }

    #[test]
    fn import_rejects_unmanaged_values_and_other_endpoint() {
        let mut p = platform();
        let mut reg = EndpointRegistry {
            platform: &mut p,
            endpoint_id: CLOUD.into(),
        };
        let mk = |ep: &str, name: &str| {
            serde_json::to_vec(&ApoRegistration {
                format: REGISTRATION_FORMAT.into(),
                version: 1,
                endpoint_id: ep.into(),
                values: vec![RegistryValue {
                    name: name.into(),
                    kind: "string".into(),
                    data: "x".into(),
                }],
            })
            .unwrap()
        };
        assert!(reg.import_apo_registration(&mk(CLOUD, "{evil},1")).is_err());
        assert!(reg
            .import_apo_registration(&mk(OTHER, FX_ENDPOINT_EFFECT_CLSID))
            .is_err());
        // Data selain CLSID kita ditolak (snapshot bisa ditanam pengguna biasa).
        assert!(reg
            .import_apo_registration(&mk(CLOUD, FX_ENDPOINT_EFFECT_CLSID))
            .is_err());
        let ours = serde_json::to_vec(&ApoRegistration {
            format: REGISTRATION_FORMAT.into(),
            version: 1,
            endpoint_id: CLOUD.into(),
            values: vec![our_value(micstudio_apo::clsid::CLSID_RELEASE)],
        })
        .unwrap();
        // Berbeda dari kondisi sekarang (belum terpasang): ditolak, tidak ditulis.
        let before = reg.platform.reg.clone();
        assert!(reg.import_apo_registration(&ours).is_err());
        assert_eq!(reg.platform.reg, before);
        // Sama dengan kondisi sekarang: tidak ada yang perlu diubah.
        reg.platform.reg.insert(
            key(CLOUD, OUR_FX_SLOT),
            micstudio_apo::clsid::CLSID_RELEASE.into(),
        );
        assert!(reg.import_apo_registration(&ours).is_ok());
        // Snapshot kosong tidak menghapus registrasi yang ada (bukan "uninstall diam-diam").
        let empty = serde_json::to_vec(&ApoRegistration {
            format: REGISTRATION_FORMAT.into(),
            version: 1,
            endpoint_id: CLOUD.into(),
            values: vec![],
        })
        .unwrap();
        let before = reg.platform.reg.clone();
        assert!(reg.import_apo_registration(&empty).is_err());
        assert_eq!(reg.platform.reg, before);
    }

    #[test]
    fn half_installed_is_repaired_not_reported_as_installed() {
        let mut env = Env::new("repair");
        let mut p = platform();
        let before = p.reg.clone();
        install(&mut env.ctx(&mut p), None).unwrap();
        // Konfigurasi pengguna (efek aktif) harus dipertahankan saat perbaikan.
        let user_cfg = preset::ActiveConfig::new(
            preset::builtin("voice-boost").unwrap().preset,
            true,
            preset::Profile::Hemat,
        )
        .to_json()
        .unwrap();
        std::fs::write(
            micstudio_apo::ffi::active_path(&env.paths.data_dir),
            &user_cfg,
        )
        .unwrap();
        // COM dan install.json hilang, nilai FxProperties masih ada.
        p.reg
            .remove(&format!("com:{}", micstudio_apo::clsid::CLSID_RELEASE));
        std::fs::remove_file(env.paths.data_dir.join(INSTALL_STATE_FILE)).unwrap();
        let r = install(&mut env.ctx(&mut p), None).unwrap();
        assert!(!r.already_installed && r.repaired);
        assert!(p
            .reg
            .contains_key(&format!("com:{}", micstudio_apo::clsid::CLSID_RELEASE)));
        assert!(read_install_state(&env.paths).is_some());
        assert_eq!(
            std::fs::read(micstudio_apo::ffi::active_path(&env.paths.data_dir)).unwrap(),
            user_cfg
        );
        assert!(
            install(&mut env.ctx(&mut p), None)
                .unwrap()
                .already_installed
        );
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(p.reg, before);
    }

    /// D42: hardlink yang ditanam pengguna di `user\` tidak pernah diikuti
    /// saat perbaikan; targetnya tidak tersentuh, dan `active.json` yang
    /// tidak sah diganti mode bypass. Pelepasan menghapus tautannya saja.
    #[test]
    fn repair_never_follows_planted_links_in_user_dir() {
        let mut env = Env::new("user-links");
        let mut p = platform();
        install(&mut env.ctx(&mut p), None).unwrap();
        let secret = env.root.join("milik-sistem.txt");
        std::fs::write(&secret, b"asli").unwrap();
        let user = env.paths.data_dir.join(micstudio_apo::ffi::USER_DIR);
        let active = micstudio_apo::ffi::active_path(&env.paths.data_dir);
        std::fs::remove_file(&active).unwrap();
        std::fs::hard_link(&secret, &active).unwrap();
        // Setengah terpasang (COM hilang), sehingga perbaikan menulis ulang.
        p.reg
            .remove(&format!("com:{}", micstudio_apo::clsid::CLSID_RELEASE));
        assert!(install(&mut env.ctx(&mut p), None).unwrap().repaired);
        assert_eq!(std::fs::read(&secret).unwrap(), b"asli");
        let b = preset::fsio::read_limited_nofollow(&active, 1 << 20).unwrap();
        assert!(matches!(
            preset::decide_active(Some(&b)),
            preset::ActiveDecision::Apply {
                effects_enabled: false,
                ..
            }
        ));
        std::fs::write(user.join(".active.json.tmp-9"), b"x").unwrap();
        std::fs::hard_link(&secret, user.join("lain")).unwrap();
        let u = uninstall(&mut env.ctx(&mut p)).unwrap();
        assert!(u.files_removed.contains(&"user/active.json".to_string()));
        assert!(!user.exists());
        assert_eq!(std::fs::read(&secret).unwrap(), b"asli");
    }

    #[test]
    fn uninstall_removes_guard_dir_with_leftover_temp_files() {
        let mut env = Env::new("guard-left");
        let mut p = platform();
        install(&mut env.ctx(&mut p), None).unwrap();
        let g = env.paths.data_dir.join(micstudio_apo::ffi::GUARD_DIR);
        std::fs::write(g.join(".apo-guard.json.tmp-123"), b"x").unwrap();
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert!(!g.exists());
    }

    /// Folder pengguna yang tidak bisa dihapus tidak menghentikan pelepasan:
    /// registry tetap bersih dan sisanya dilaporkan.
    #[test]
    fn uninstall_finishes_when_user_dir_cannot_be_removed() {
        let mut env = Env::new("user-left");
        let mut p = platform();
        let before = p.reg.clone();
        install(&mut env.ctx(&mut p), None).unwrap();
        let user = env.paths.data_dir.join(micstudio_apo::ffi::USER_DIR);
        std::fs::create_dir(user.join("sub")).unwrap();
        let u = uninstall(&mut env.ctx(&mut p)).unwrap();
        assert!(u.registry_restored && u.com_unregistered);
        assert!(u.user_dir_left.is_some());
        assert_eq!(p.reg, before);
    }

    /// Berkas yang sedang dibuka tanpa izin hapus: galat yang dilaporkan
    /// adalah sebab sebenarnya (sharing violation), bukan os error 267 dari
    /// percobaan `remove_dir` (temuan uji VM 2026-12-03).
    #[cfg(windows)]
    #[test]
    fn locked_user_file_reports_real_cause() {
        use std::os::windows::fs::OpenOptionsExt;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let dir = std::env::temp_dir().join(format!("ms-locked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("active.json");
        std::fs::write(&f, b"{}").unwrap();
        // FILE_SHARE_READ saja: penghapusan ditolak selama handle terbuka.
        let h = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&f)
            .unwrap();
        let err = remove_user_entry(&f).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(ERROR_SHARING_VIOLATION), "{err}");
        drop(h);
        remove_user_entry(&f).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn registry_only_uninstall_touches_no_files() {
        let mut env = Env::new("reg-only");
        let mut p = platform();
        let before = p.reg.clone();
        install(&mut env.ctx(&mut p), None).unwrap();
        let r = uninstall_registry_only(&mut p).unwrap();
        assert!(r.registry_restored && r.com_unregistered);
        // Tanpa install.json, nilai mode EFX dibiarkan (tidak memuat apa pun
        // tanpa CLSID); selain itu registry kembali seperti semula.
        let mut after = p.reg.clone();
        assert!(after.remove(&key(CLOUD, EFX_PROCESSING_MODES)).is_some());
        assert_eq!(after, before);
        assert!(env.paths.data_dir.join(INSTALL_STATE_FILE).exists());
    }

    #[test]
    fn uninstall_works_when_endpoint_unplugged() {
        let mut env = Env::new("unplugged");
        let mut p = platform();
        let before = p.reg.clone();
        install(&mut env.ctx(&mut p), None).unwrap();
        // Perangkat dicabut: tidak lagi terdaftar aktif, key registry tetap ada.
        p.endpoints.retain(|e| e.id != CLOUD);
        let u = uninstall(&mut env.ctx(&mut p)).unwrap();
        assert!(u.registry_restored);
        assert_eq!(p.reg, before);
    }

    #[test]
    fn uninstall_ignores_corrupt_snapshot() {
        let mut env = Env::new("corrupt-snap");
        let mut p = platform();
        let before = p.reg.clone();
        install(&mut env.ctx(&mut p), None).unwrap();
        std::fs::write(env.paths.backup_dir.join(PRE_INSTALL_FILE), b"rusak").unwrap();
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(p.reg, before);
        // Tanpa install.json dan snapshot pun CLSID kita tetap dibersihkan;
        // hanya nilai mode EFX yang dibiarkan karena asalnya tidak diketahui.
        install(&mut env.ctx(&mut p), None).unwrap();
        std::fs::remove_file(env.paths.data_dir.join(INSTALL_STATE_FILE)).unwrap();
        std::fs::remove_file(env.paths.backup_dir.join(PRE_INSTALL_FILE)).unwrap();
        uninstall(&mut env.ctx(&mut p)).unwrap();
        let mut after = p.reg.clone();
        assert!(after.remove(&key(CLOUD, EFX_PROCESSING_MODES)).is_some());
        assert_eq!(after, before);
    }

    #[test]
    fn planted_snapshot_never_writes_foreign_data() {
        let mut env = Env::new("planted");
        // Snapshot "pre-install" ditanam dengan data liar untuk endpoint target.
        let mut evil = platform();
        evil.reg.insert(
            format!("ep:{CLOUD}:{FX_ENDPOINT_EFFECT_CLSID}"),
            "{evil-dll}".into(),
        );
        {
            let reg = EndpointRegistry {
                platform: &mut evil,
                endpoint_id: CLOUD.into(),
            };
            env.store
                .create(&env.state, &reg, SnapshotKind::PreInstall, "tanam", 1)
                .unwrap();
        }
        let mut p = platform();
        let before = p.reg.clone();
        install(&mut env.ctx(&mut p), None).unwrap();
        uninstall(&mut env.ctx(&mut p)).unwrap();
        assert_eq!(p.reg, before, "data snapshot tidak boleh ditulis");
    }
}
