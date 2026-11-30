//! Penyimpanan snapshot: membuat, mendaftar, retensi, terakhir-baik,
//! pemulihan, dan ekspor.
//!
//! Nama berkas:
//! - `snap-<urutan 10 digit>.mss`: snapshot biasa (otomatis/manual), retensi
//!   [`RETAIN_REGULAR`] terbaru;
//! - `last-good.mss`: titik terakhir baik (tidak dihapus otomatis);
//! - `pre-install.mss`: kondisi sebelum pemasangan pertama (tidak dihapus
//!   dan tidak ditimpa otomatis; dipakai uninstaller).

use serde::{Deserialize, Serialize};

use crate::container::{self, ContainerError, ItemKind};
use crate::items::{validate_item, InvalidItem, RegistryStore, SystemState};
use crate::storage::Storage;

pub const RETAIN_REGULAR: usize = 10;
pub const LAST_GOOD_FILE: &str = "last-good.mss";
pub const PRE_INSTALL_FILE: &str = "pre-install.mss";
const META_FORMAT: &str = "micstudio-snapshot-meta";
const MAX_REASON_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotKind {
    /// Otomatis (preset/pengaturan berubah, sebelum pembaruan, dsb.).
    Auto,
    /// Tombol "Cadangkan sekarang".
    Manual,
    /// Sebelum pemasangan APO pertama. Dikunci.
    PreInstall,
    /// Terakhir baik. Dikunci.
    LastGood,
}

impl SnapshotKind {
    pub fn is_locked(self) -> bool {
        matches!(self, SnapshotKind::PreInstall | SnapshotKind::LastGood)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub format: String,
    pub version: u32,
    pub created_unix: u64,
    pub kind: SnapshotKind,
    pub reason: String,
    pub app_version: String,
}

impl Meta {
    pub fn parse(data: &[u8]) -> Result<Meta, String> {
        let m: Meta = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if m.format != META_FORMAT || m.version != 1 {
            return Err("format/versi metadata salah".into());
        }
        if m.reason.chars().count() > MAX_REASON_CHARS
            || m.reason.chars().any(char::is_control)
            || m.app_version.len() > 32
            || m.app_version.chars().any(char::is_control)
        {
            return Err("teks metadata tidak sah".into());
        }
        Ok(m)
    }
}

#[derive(Debug)]
pub enum BackupError {
    Io(std::io::Error),
    Corrupt(ContainerError),
    InvalidItem(InvalidItem),
    NotFound(String),
    /// Snapshot sebelum-pemasangan sudah ada dan tidak ditimpa otomatis.
    AlreadyExists(String),
    BadReason,
}

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackupError::Io(e) => write!(f, "kesalahan berkas cadangan: {e}"),
            BackupError::Corrupt(e) => write!(f, "{e}"),
            BackupError::InvalidItem(e) => write!(f, "{e}"),
            BackupError::NotFound(n) => write!(f, "cadangan {n:?} tidak ditemukan"),
            BackupError::AlreadyExists(n) => write!(f, "cadangan {n:?} sudah ada"),
            BackupError::BadReason => write!(f, "alasan cadangan tidak sah"),
        }
    }
}

impl std::error::Error for BackupError {}

impl From<std::io::Error> for BackupError {
    fn from(e: std::io::Error) -> Self {
        BackupError::Io(e)
    }
}

impl From<ContainerError> for BackupError {
    fn from(e: ContainerError) -> Self {
        BackupError::Corrupt(e)
    }
}

/// Ringkasan satu snapshot untuk layar Cadangan.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotInfo {
    pub name: String,
    pub size: usize,
    /// `None` bila berkas rusak (ditampilkan sebagai "Rusak", tidak bisa
    /// dipulihkan).
    pub meta: Option<Meta>,
    pub items: Vec<ItemKind>,
}

/// Snapshot yang sudah diverifikasi penuh (checksum dan isi).
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub meta: Meta,
    pub items: Vec<(ItemKind, Vec<u8>)>,
}

/// Pilihan pemulihan.
#[derive(Debug, Clone, Copy)]
pub struct RestoreOptions {
    /// Pulihkan registrasi APO (butuh admin di Windows).
    pub registry: bool,
    /// Pulihkan salinan DLL APO.
    pub dll: bool,
    /// Buat snapshot otomatis dari kondisi saat ini sebelum memulihkan.
    pub snapshot_before: bool,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            registry: true,
            dll: true,
            snapshot_before: true,
        }
    }
}

/// Hasil pemulihan per isi.
#[derive(Debug, Default)]
pub struct RestoreReport {
    pub restored: Vec<ItemKind>,
    pub skipped: Vec<ItemKind>,
    pub failed: Vec<(ItemKind, String)>,
    pub before_snapshot: Option<String>,
}

impl RestoreReport {
    pub fn is_complete(&self) -> bool {
        self.failed.is_empty()
    }
}

pub struct BackupStore<S: Storage> {
    storage: S,
    app_version: String,
}

fn seq_of(name: &str) -> Option<u64> {
    let d = name.strip_prefix("snap-")?.strip_suffix(".mss")?;
    if d.len() != 10 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    d.parse().ok()
}

impl<S: Storage> BackupStore<S> {
    pub fn new(storage: S, app_version: &str) -> Self {
        Self {
            storage,
            app_version: app_version.chars().take(32).collect(),
        }
    }

    pub fn storage(&self) -> &S {
        &self.storage
    }

    fn collect(
        &self,
        state: &dyn SystemState,
        registry: &dyn RegistryStore,
        meta: &Meta,
    ) -> Result<Vec<(ItemKind, Vec<u8>)>, BackupError> {
        let meta_bytes = serde_json::to_vec(meta).map_err(|e| {
            BackupError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        })?;
        let mut items = vec![(ItemKind::Meta, meta_bytes)];
        for kind in [
            ItemKind::ActiveConfig,
            ItemKind::PresetLibrary,
            ItemKind::AppSettings,
            ItemKind::ApoDll,
            ItemKind::MicGain,
        ] {
            if let Some(data) = state.read_item(kind)? {
                // Isi yang sudah rusak di sumber tidak ikut dicadangkan agar
                // cadangan tidak pernah memuat data tidak sah.
                if validate_item(kind, &data).is_ok() {
                    items.push((kind, data));
                }
            }
        }
        if let Some(reg) = registry.export_apo_registration()? {
            if validate_item(ItemKind::ApoRegistration, &reg).is_ok() {
                items.push((ItemKind::ApoRegistration, reg));
            }
        }
        Ok(items)
    }

    fn make_meta(
        &self,
        kind: SnapshotKind,
        reason: &str,
        now_unix: u64,
    ) -> Result<Meta, BackupError> {
        let meta = Meta {
            format: META_FORMAT.into(),
            version: 1,
            created_unix: now_unix,
            kind,
            reason: reason.into(),
            app_version: self.app_version.clone(),
        };
        let bytes = serde_json::to_vec(&meta).map_err(|_| BackupError::BadReason)?;
        Meta::parse(&bytes).map_err(|_| BackupError::BadReason)?;
        Ok(meta)
    }

    /// Buat snapshot. `Auto`/`Manual` menjadi snapshot biasa (lalu retensi
    /// dijalankan); `PreInstall` hanya dibuat bila belum ada; `LastGood`
    /// menimpa titik terakhir baik sebelumnya.
    pub fn create(
        &self,
        state: &dyn SystemState,
        registry: &dyn RegistryStore,
        kind: SnapshotKind,
        reason: &str,
        now_unix: u64,
    ) -> Result<String, BackupError> {
        let meta = self.make_meta(kind, reason, now_unix)?;
        let items = self.collect(state, registry, &meta)?;
        let bytes = container::encode(&items)?;
        let name = match kind {
            SnapshotKind::PreInstall => {
                if self.storage.exists(PRE_INSTALL_FILE) {
                    return Err(BackupError::AlreadyExists(PRE_INSTALL_FILE.into()));
                }
                PRE_INSTALL_FILE.to_string()
            }
            SnapshotKind::LastGood => LAST_GOOD_FILE.to_string(),
            SnapshotKind::Auto | SnapshotKind::Manual => {
                let next = self
                    .storage
                    .list()?
                    .iter()
                    .filter_map(|n| seq_of(n))
                    .max()
                    .map_or(1, |m| m + 1);
                format!("snap-{next:010}.mss")
            }
        };
        self.storage.write_atomic(&name, &bytes)?;
        if !kind.is_locked() {
            self.apply_retention()?;
        }
        Ok(name)
    }

    /// Hapus snapshot biasa terlama di atas [`RETAIN_REGULAR`]. Snapshot
    /// terkunci tidak pernah disentuh. Berkas rusak ikut dihitung dan
    /// dihapus bila termasuk yang terlama.
    pub fn apply_retention(&self) -> Result<Vec<String>, BackupError> {
        let mut regular: Vec<(u64, String)> = self
            .storage
            .list()?
            .into_iter()
            .filter_map(|n| seq_of(&n).map(|s| (s, n)))
            .collect();
        regular.sort();
        let mut removed = Vec::new();
        while regular.len() > RETAIN_REGULAR {
            let (_, name) = regular.remove(0);
            self.storage.remove(&name)?;
            removed.push(name);
        }
        Ok(removed)
    }

    /// Baca dan verifikasi penuh satu snapshot.
    pub fn load(&self, name: &str) -> Result<Snapshot, BackupError> {
        if !self.storage.exists(name) {
            return Err(BackupError::NotFound(name.into()));
        }
        let bytes = self.storage.read(name, container::max_file_len())?;
        let items = container::decode(&bytes)?;
        for (k, d) in &items {
            validate_item(*k, d).map_err(BackupError::InvalidItem)?;
        }
        let meta = items
            .iter()
            .find(|(k, _)| *k == ItemKind::Meta)
            .and_then(|(_, d)| Meta::parse(d).ok())
            .ok_or(BackupError::Corrupt(ContainerError::MissingMeta))?;
        Ok(Snapshot { meta, items })
    }

    /// Daftar semua snapshot (terbaru dulu), termasuk yang rusak.
    pub fn list(&self) -> Result<Vec<SnapshotInfo>, BackupError> {
        let mut out = Vec::new();
        for name in self.storage.list()? {
            if seq_of(&name).is_none() && name != LAST_GOOD_FILE && name != PRE_INSTALL_FILE {
                continue;
            }
            let size = self
                .storage
                .read(&name, container::max_file_len())
                .map(|b| b.len())
                .unwrap_or(0);
            let info = match self.load(&name) {
                Ok(s) => SnapshotInfo {
                    name,
                    size,
                    meta: Some(s.meta),
                    items: s.items.iter().map(|(k, _)| *k).collect(),
                },
                Err(_) => SnapshotInfo {
                    name,
                    size,
                    meta: None,
                    items: Vec::new(),
                },
            };
            out.push(info);
        }
        out.sort_by(|a, b| {
            let ta = a.meta.as_ref().map_or(0, |m| m.created_unix);
            let tb = b.meta.as_ref().map_or(0, |m| m.created_unix);
            tb.cmp(&ta).then_with(|| b.name.cmp(&a.name))
        });
        Ok(out)
    }

    /// Tandai snapshot `name` sebagai terakhir baik (disalin, metadata
    /// diperbarui; isi lainnya identik).
    pub fn mark_last_good(&self, name: &str, now_unix: u64) -> Result<(), BackupError> {
        let snap = self.load(name)?;
        let reason = format!(
            "Tanda terakhir baik (dari {})",
            snap.meta.reason.chars().take(150).collect::<String>()
        );
        let meta = self.make_meta(SnapshotKind::LastGood, &reason, now_unix)?;
        let meta_bytes = serde_json::to_vec(&meta).map_err(|_| BackupError::BadReason)?;
        let mut items: Vec<(ItemKind, Vec<u8>)> = snap
            .items
            .into_iter()
            .filter(|(k, _)| *k != ItemKind::Meta)
            .collect();
        items.push((ItemKind::Meta, meta_bytes));
        let bytes = container::encode(&items)?;
        self.storage.write_atomic(LAST_GOOD_FILE, &bytes)?;
        Ok(())
    }

    /// Pulihkan snapshot. Semua isi diverifikasi lebih dulu (hash kontainer
    /// dan validasi tiap item); bila satu saja tidak sah, tidak ada yang
    /// diubah. Setelah lolos verifikasi, item ditulis berurutan **tanpa
    /// rollback**: bila satu penulisan gagal (mis. disk penuh), item lain tetap
    /// dipulihkan dan kegagalan dicatat di [`RestoreReport::failed`]. Dengan
    /// `snapshot_before`, kondisi sebelum pemulihan disimpan lebih dulu agar
    /// bisa dikembalikan. Pemulihan hanya menulis data.
    pub fn restore(
        &self,
        name: &str,
        state: &mut dyn SystemState,
        registry: &mut dyn RegistryStore,
        opts: RestoreOptions,
        now_unix: u64,
    ) -> Result<RestoreReport, BackupError> {
        let snap = self.load(name)?;
        let mut report = RestoreReport::default();
        if opts.snapshot_before {
            let n = self.create(
                state,
                registry,
                SnapshotKind::Auto,
                "Sebelum pemulihan",
                now_unix,
            )?;
            report.before_snapshot = Some(n);
        }
        for (kind, data) in &snap.items {
            let kind = *kind;
            let result = match kind {
                ItemKind::Meta => continue,
                ItemKind::ApoRegistration if !opts.registry => {
                    report.skipped.push(kind);
                    continue;
                }
                ItemKind::ApoDll if !opts.dll => {
                    report.skipped.push(kind);
                    continue;
                }
                ItemKind::ApoRegistration => registry.import_apo_registration(data),
                _ => state.write_item(kind, data),
            };
            match result {
                Ok(()) => report.restored.push(kind),
                Err(e) => report.failed.push((kind, e.to_string())),
            }
        }
        Ok(report)
    }

    /// Pulihkan titik terakhir baik (`MicStudio.exe --restore-last-good`).
    pub fn restore_last_good(
        &self,
        state: &mut dyn SystemState,
        registry: &mut dyn RegistryStore,
        now_unix: u64,
    ) -> Result<RestoreReport, BackupError> {
        self.restore(
            LAST_GOOD_FILE,
            state,
            registry,
            RestoreOptions::default(),
            now_unix,
        )
    }

    /// Ekspor snapshot terverifikasi ke berkas di luar folder cadangan.
    pub fn export(&self, name: &str, dest: &std::path::Path) -> Result<(), BackupError> {
        self.load(name)?;
        let bytes = self.storage.read(name, container::max_file_len())?;
        preset::fsio::atomic_write(dest, &bytes)?;
        Ok(())
    }
}

/// Kebijakan penandaan terakhir baik: konfigurasi yang sudah berjalan
/// `stable_secs` tanpa kegagalan APO ditandai baik. Mockup memakai 7 hari;
/// PLAN.md menyebut "beberapa jam". Default diambil yang lebih hati-hati
/// (7 hari), bisa diubah.
#[derive(Debug, Clone, Copy)]
pub struct LastGoodPolicy {
    pub stable_secs: u64,
}

impl Default for LastGoodPolicy {
    fn default() -> Self {
        Self {
            stable_secs: 7 * 24 * 3600,
        }
    }
}

impl LastGoodPolicy {
    /// `config_since`: kapan konfigurasi saat ini mulai dipakai.
    /// `failures_since`: jumlah kegagalan APO sejak itu.
    pub fn should_mark(&self, now: u64, config_since: u64, failures_since: u32) -> bool {
        failures_since == 0 && now.saturating_sub(config_since) >= self.stable_secs
    }
}
