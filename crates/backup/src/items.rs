//! Sumber dan tujuan isi snapshot, serta validasi tiap jenis isi.
//!
//! Di Windows, [`SystemState`] membaca/menulis berkas di ProgramData dan
//! [`RegistryStore`] membaca/menulis registrasi APO di registry. Keduanya
//! disuntikkan, sehingga logika cadangan bisa diuji di Linux dengan
//! implementasi palsu berbasis folder ([`FolderState`], [`FolderRegistry`]).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::container::ItemKind;
use preset::fsio::{atomic_write, read_limited};

/// Berkas/data aplikasi yang dicadangkan (selain registry).
pub trait SystemState {
    /// `Ok(None)` bila isi itu memang tidak ada (mis. DLL belum pernah
    /// dinyatakan stabil).
    fn read_item(&self, kind: ItemKind) -> io::Result<Option<Vec<u8>>>;
    /// Tulis isi yang sudah divalidasi. Hanya menulis data; tidak pernah
    /// menjalankan atau memuat apa pun (termasuk DLL).
    fn write_item(&mut self, kind: ItemKind, data: &[u8]) -> io::Result<()>;
}

/// Registrasi APO pada endpoint mic.
///
/// Di Windows, pemulihan butuh hak admin dan sebagian key audio dilindungi
/// (PLAN.md, "Batasan"); kegagalan dilaporkan, bukan disembunyikan.
pub trait RegistryStore {
    fn export_apo_registration(&self) -> io::Result<Option<Vec<u8>>>;
    fn import_apo_registration(&mut self, data: &[u8]) -> io::Result<()>;
}

// ---------------------------------------------------------- Validasi ----

pub const GAIN_FORMAT: &str = "micstudio-gain";
pub const LIBRARY_FORMAT: &str = "micstudio-preset-bundle";
pub const REGISTRATION_FORMAT: &str = "micstudio-apo-registration";

/// Nilai gain mic (skalar volume endpoint 0..1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MicGain {
    pub format: String,
    pub version: u32,
    pub scalar: f32,
}

impl MicGain {
    pub fn new(scalar: f32) -> Option<Self> {
        (scalar.is_finite() && (0.0..=1.0).contains(&scalar)).then(|| Self {
            format: GAIN_FORMAT.into(),
            version: 1,
            scalar,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEntry {
    pub id: String,
    pub preset: preset::Preset,
}

/// Kumpulan preset pengguna dalam satu isi snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetBundle {
    pub format: String,
    pub version: u32,
    pub presets: Vec<LibraryEntry>,
}

/// Data registrasi APO dalam bentuk netral (daftar nilai registry).
/// Isi persisnya ditentukan saat Fase 4 di Windows; di sini hanya struktur
/// dan batas ukurannya yang ditegakkan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApoRegistration {
    pub format: String,
    pub version: u32,
    /// Id endpoint mic (satu endpoint saja).
    pub endpoint_id: String,
    pub values: Vec<RegistryValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryValue {
    /// Nama nilai di bawah key FxProperties endpoint, mis. "{GUID},N".
    pub name: String,
    /// "string", "multi_sz" (entri dipisah `;`), "dword", atau "binary_hex".
    pub kind: String,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InvalidItem {
    pub kind: ItemKind,
    pub reason: String,
}

impl std::fmt::Display for InvalidItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "isi {:?} tidak sah: {}", self.kind, self.reason)
    }
}

fn bad(kind: ItemKind, reason: impl Into<String>) -> InvalidItem {
    InvalidItem {
        kind,
        reason: reason.into(),
    }
}

fn json<T: serde::de::DeserializeOwned>(kind: ItemKind, data: &[u8]) -> Result<T, InvalidItem> {
    serde_json::from_slice(data).map_err(|e| bad(kind, e.to_string()))
}

/// Validasi satu isi dengan parser yang sama dengan aplikasi/APO.
/// Dipanggil untuk **semua** isi sebelum apa pun dipulihkan.
pub fn validate_item(kind: ItemKind, data: &[u8]) -> Result<(), InvalidItem> {
    if data.len() as u64 > kind.max_len() {
        return Err(bad(kind, "terlalu besar"));
    }
    match kind {
        ItemKind::Meta => {
            crate::store::Meta::parse(data).map_err(|e| bad(kind, e))?;
        }
        ItemKind::ActiveConfig => {
            preset::parse_active(data).map_err(|e| bad(kind, e.to_string()))?;
        }
        ItemKind::AppSettings => {
            preset::parse_settings(data).map_err(|e| bad(kind, e.to_string()))?;
        }
        ItemKind::PresetLibrary => {
            let b: PresetBundle = json(kind, data)?;
            if b.format != LIBRARY_FORMAT || b.version != 1 {
                return Err(bad(kind, "format/versi salah"));
            }
            if b.presets.len() > preset::library::MAX_USER_PRESETS {
                return Err(bad(kind, "terlalu banyak preset"));
            }
            let mut ids = std::collections::BTreeSet::new();
            for e in &b.presets {
                if !e.id.starts_with("user-") || !preset::settings::is_valid_preset_id(&e.id) {
                    return Err(bad(kind, "id preset tidak sah"));
                }
                if !ids.insert(e.id.as_str()) {
                    return Err(bad(kind, "id preset ganda"));
                }
                e.preset
                    .validate()
                    .map_err(|err| bad(kind, err.to_string()))?;
            }
        }
        ItemKind::MicGain => {
            let g: MicGain = json(kind, data)?;
            if g.format != GAIN_FORMAT || g.version != 1 || MicGain::new(g.scalar).is_none() {
                return Err(bad(kind, "nilai gain tidak sah"));
            }
        }
        ItemKind::ApoDll => {
            // Hanya pemeriksaan bentuk: header PE "MZ" dan ukuran wajar. DLL
            // tidak pernah dimuat oleh logika cadangan.
            if data.len() < 64 || &data[..2] != b"MZ" {
                return Err(bad(kind, "bukan berkas PE"));
            }
        }
        ItemKind::ApoRegistration => {
            let r: ApoRegistration = json(kind, data)?;
            if r.format != REGISTRATION_FORMAT || r.version != 1 {
                return Err(bad(kind, "format/versi salah"));
            }
            if r.endpoint_id.is_empty() || r.endpoint_id.len() > 256 {
                return Err(bad(kind, "id endpoint tidak sah"));
            }
            if r.values.len() > 64 {
                return Err(bad(kind, "terlalu banyak nilai"));
            }
            for v in &r.values {
                if v.name.is_empty() || v.name.len() > 128 || v.name.chars().any(char::is_control) {
                    return Err(bad(kind, "nama nilai tidak sah"));
                }
                let ok = match v.kind.as_str() {
                    "string" => v.data.len() <= 1024 && !v.data.chars().any(char::is_control),
                    "multi_sz" => {
                        v.data.len() <= 1024
                            && !v.data.chars().any(char::is_control)
                            && v.data.split(';').all(|e| !e.is_empty())
                    }
                    "dword" => v.data.parse::<u32>().is_ok(),
                    "binary_hex" => {
                        v.data.len() <= 8192
                            && v.data.len() % 2 == 0
                            && v.data.bytes().all(|b| b.is_ascii_hexdigit())
                    }
                    _ => false,
                };
                if !ok {
                    return Err(bad(kind, format!("nilai {} tidak sah", v.name)));
                }
            }
        }
    }
    Ok(())
}

// ------------------------------------------------ Implementasi palsu ----

fn file_for(kind: ItemKind) -> Option<&'static str> {
    Some(match kind {
        ItemKind::Meta => return None,
        ItemKind::ActiveConfig => "active.json",
        ItemKind::PresetLibrary => "presets.bundle.json",
        ItemKind::AppSettings => "settings.json",
        ItemKind::ApoDll => "MicStudioApo.dll",
        ItemKind::MicGain => "gain.json",
        ItemKind::ApoRegistration => "registration.json",
    })
}

/// [`SystemState`] berbasis folder (Linux/tes). Di Windows diganti
/// implementasi yang memakai path ProgramData sebenarnya.
pub struct FolderState {
    dir: PathBuf,
    /// Folder `active.json` ([`ItemKind::ActiveConfig`]). Bila berbeda dari
    /// `dir`, folder itu dianggap tidak tepercaya (bisa ditulis pengguna
    /// biasa, D42): dibaca tanpa mengikuti tautan dan ditulis lewat
    /// `write_new_then_rename`.
    active_dir: PathBuf,
}

impl FolderState {
    pub fn new(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            active_dir: dir.to_path_buf(),
        })
    }

    /// Seperti [`FolderState::new`], dengan `active.json` di `active_dir`.
    /// Folder itu tidak dibuat di sini; bila tidak ada, menulisnya gagal.
    pub fn with_active_dir(dir: &Path, active_dir: &Path) -> io::Result<Self> {
        let mut s = Self::new(dir)?;
        s.active_dir = active_dir.to_path_buf();
        Ok(s)
    }

    fn untrusted(&self, kind: ItemKind) -> bool {
        kind == ItemKind::ActiveConfig && self.active_dir != self.dir
    }

    fn path_for(&self, kind: ItemKind, file: &str) -> PathBuf {
        if kind == ItemKind::ActiveConfig {
            self.active_dir.join(file)
        } else {
            self.dir.join(file)
        }
    }
}

impl SystemState for FolderState {
    fn read_item(&self, kind: ItemKind) -> io::Result<Option<Vec<u8>>> {
        let Some(f) = file_for(kind) else {
            return Ok(None);
        };
        let path = self.path_for(kind, f);
        let r = if self.untrusted(kind) {
            preset::fsio::read_limited_nofollow(&path, kind.max_len() as usize)
        } else {
            read_limited(&path, kind.max_len() as usize)
        };
        match r {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write_item(&mut self, kind: ItemKind, data: &[u8]) -> io::Result<()> {
        let f = file_for(kind).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "jenis tidak bisa ditulis")
        })?;
        let path = self.path_for(kind, f);
        if self.untrusted(kind) {
            preset::fsio::write_new_then_rename(&path, data)
        } else {
            atomic_write(&path, data)
        }
    }
}

/// [`RegistryStore`] palsu: menyimpan data registrasi sebagai berkas.
pub struct FolderRegistry {
    path: PathBuf,
    /// Simulasi "butuh admin": impor selalu gagal dengan PermissionDenied.
    pub deny_writes: bool,
}

impl FolderRegistry {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            deny_writes: false,
        }
    }
}

impl RegistryStore for FolderRegistry {
    fn export_apo_registration(&self) -> io::Result<Option<Vec<u8>>> {
        match read_limited(&self.path, ItemKind::ApoRegistration.max_len() as usize) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn import_apo_registration(&mut self, data: &[u8]) -> io::Result<()> {
        if self.deny_writes {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "pemulihan registri butuh izin admin",
            ));
        }
        atomic_write(&self.path, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn sample_registration() -> Vec<u8> {
        serde_json::to_vec(&ApoRegistration {
            format: REGISTRATION_FORMAT.into(),
            version: 1,
            endpoint_id: "{0.0.1.00000000}.{abc}".into(),
            values: vec![RegistryValue {
                name: "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7".into(),
                kind: "string".into(),
                data: "{00000000-0000-0000-0000-000000000000}".into(),
            }],
        })
        .unwrap()
    }

    #[test]
    fn validates_items() {
        assert!(validate_item(ItemKind::ApoRegistration, &sample_registration()).is_ok());
        assert!(validate_item(ItemKind::ApoDll, b"MZ").is_err());
        let mut dll = b"MZ".to_vec();
        dll.resize(128, 0);
        assert!(validate_item(ItemKind::ApoDll, &dll).is_ok());
        let g = serde_json::to_vec(&MicGain::new(0.9).unwrap()).unwrap();
        assert!(validate_item(ItemKind::MicGain, &g).is_ok());
        assert!(validate_item(
            ItemKind::MicGain,
            br#"{"format":"micstudio-gain","version":1,"scalar":1.5}"#
        )
        .is_err());
        let bad_reg = br#"{"format":"micstudio-apo-registration","version":1,"endpoint_id":"x","values":[{"name":"a","kind":"exe","data":"calc"}]}"#;
        assert!(validate_item(ItemKind::ApoRegistration, bad_reg).is_err());
        let multi = |d: &str| {
            format!(
                r#"{{"format":"micstudio-apo-registration","version":1,"endpoint_id":"x","values":[{{"name":"a","kind":"multi_sz","data":"{d}"}}]}}"#
            )
        };
        assert!(validate_item(ItemKind::ApoRegistration, multi("{a};{b}").as_bytes()).is_ok());
        assert!(validate_item(ItemKind::ApoRegistration, multi("{a};;{b}").as_bytes()).is_err());
        assert!(validate_item(ItemKind::ApoRegistration, multi("").as_bytes()).is_err());
    }

    #[test]
    fn bundle_validation() {
        let p = preset::builtin("warm").unwrap().preset;
        let ok = PresetBundle {
            format: LIBRARY_FORMAT.into(),
            version: 1,
            presets: vec![LibraryEntry {
                id: "user-1".into(),
                preset: p.clone(),
            }],
        };
        assert!(validate_item(ItemKind::PresetLibrary, &serde_json::to_vec(&ok).unwrap()).is_ok());
        let mut dup = ok.clone();
        dup.presets.push(dup.presets[0].clone());
        assert!(
            validate_item(ItemKind::PresetLibrary, &serde_json::to_vec(&dup).unwrap()).is_err()
        );
        let mut builtin_id = ok;
        builtin_id.presets[0].id = "warm".into();
        assert!(validate_item(
            ItemKind::PresetLibrary,
            &serde_json::to_vec(&builtin_id).unwrap()
        )
        .is_err());
    }
}
