//! Pustaka preset: preset bawaan (hanya-baca) dan preset pengguna (satu
//! berkas JSON per preset di satu folder).
//!
//! Semua penulisan memakai [`crate::fsio::atomic_write`]. Semua pembacaan
//! lewat [`crate::schema::parse_preset`]; berkas rusak dilewati dan
//! dilaporkan, tidak menghentikan pemuatan yang lain.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::builtin::{builtin_presets, BuiltinPreset};
use crate::error::{Error, Result};
use crate::fsio::{atomic_write, read_limited};
use crate::schema::{parse_preset, validate_name, Preset, MAX_PRESET_BYTES};

/// Batas jumlah preset pengguna (menjaga UI dan folder tetap kecil).
pub const MAX_USER_PRESETS: usize = 200;
const USER_PREFIX: &str = "user-";

/// Kelompok preset untuk daftar di UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Builtin,
    User,
}

#[derive(Debug, Clone)]
pub struct Entry<'a> {
    pub id: &'a str,
    pub group: Group,
    pub preset: &'a Preset,
}

/// Berkas yang gagal dimuat (nama berkas dan alasannya).
#[derive(Debug)]
pub struct LoadProblem {
    pub file: PathBuf,
    pub error: Error,
}

pub struct PresetLibrary {
    dir: PathBuf,
    builtins: Vec<BuiltinPreset>,
    user: BTreeMap<String, Preset>,
    next_id: u64,
}

impl PresetLibrary {
    /// Buka pustaka di `dir` (folder dibuat bila belum ada). Mengembalikan
    /// pustaka dan daftar berkas yang dilewati karena rusak.
    pub fn open(dir: &Path) -> Result<(Self, Vec<LoadProblem>)> {
        std::fs::create_dir_all(dir)?;
        let mut lib = Self {
            dir: dir.to_path_buf(),
            builtins: builtin_presets(),
            user: BTreeMap::new(),
            next_id: 1,
        };
        let mut problems = Vec::new();
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let Some(id) = id_from_file(&path) else {
                continue;
            };
            if lib.user.len() >= MAX_USER_PRESETS {
                problems.push(LoadProblem {
                    file: path,
                    error: Error::LimitReached(MAX_USER_PRESETS),
                });
                continue;
            }
            match read_limited(&path, MAX_PRESET_BYTES)
                .map_err(Error::from)
                .and_then(|b| parse_preset(&b))
            {
                Ok(p) => {
                    if let Some(n) = id
                        .strip_prefix(USER_PREFIX)
                        .and_then(|n| n.parse::<u64>().ok())
                    {
                        lib.next_id = lib.next_id.max(n + 1);
                    }
                    lib.user.insert(id, p);
                }
                Err(error) => problems.push(LoadProblem { file: path, error }),
            }
        }
        Ok((lib, problems))
    }

    /// Semua preset: bawaan dulu (urutan tetap), lalu pengguna (urut nama).
    pub fn list(&self) -> Vec<Entry<'_>> {
        let mut v: Vec<Entry<'_>> = self
            .builtins
            .iter()
            .map(|b| Entry {
                id: b.id,
                group: Group::Builtin,
                preset: &b.preset,
            })
            .collect();
        let mut users: Vec<_> = self.user.iter().collect();
        users.sort_by_key(|(_, p)| p.name.to_lowercase());
        v.extend(users.into_iter().map(|(id, p)| Entry {
            id,
            group: Group::User,
            preset: p,
        }));
        v
    }

    pub fn get(&self, id: &str) -> Option<&Preset> {
        self.builtins
            .iter()
            .find(|b| b.id == id)
            .map(|b| &b.preset)
            .or_else(|| self.user.get(id))
    }

    pub fn is_builtin(&self, id: &str) -> bool {
        self.builtins.iter().any(|b| b.id == id)
    }

    fn path_for(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn write(&self, id: &str, p: &Preset) -> Result<()> {
        atomic_write(&self.path_for(id), &p.to_json()?)?;
        Ok(())
    }

    fn unique_name(&self, wanted: &str) -> String {
        let taken = |n: &str| self.list().iter().any(|e| e.preset.name == n);
        if !taken(wanted) {
            return wanted.to_string();
        }
        for i in 2..1000 {
            let suffix = format!(" ({i})");
            let base: String = wanted
                .chars()
                .take(crate::schema::MAX_NAME_CHARS - suffix.chars().count())
                .collect();
            let cand = format!("{base}{suffix}");
            if !taken(&cand) {
                return cand;
            }
        }
        wanted.to_string()
    }

    fn insert_new(&mut self, mut p: Preset) -> Result<String> {
        if self.user.len() >= MAX_USER_PRESETS {
            return Err(Error::LimitReached(MAX_USER_PRESETS));
        }
        p.name = self.unique_name(&p.name);
        p.validate()?;
        let id = format!("{USER_PREFIX}{}", self.next_id);
        self.write(&id, &p)?;
        self.next_id += 1;
        self.user.insert(id.clone(), p);
        Ok(id)
    }

    /// Simpan perubahan pada preset pengguna. Preset bawaan ditolak.
    pub fn save(&mut self, id: &str, p: Preset) -> Result<()> {
        if self.is_builtin(id) {
            return Err(Error::ReadOnly(id.into()));
        }
        if !self.user.contains_key(id) {
            return Err(Error::NotFound(id.into()));
        }
        p.validate()?;
        self.write(id, &p)?;
        self.user.insert(id.into(), p);
        Ok(())
    }

    /// Buat preset pengguna baru dari isi `p`. Mengembalikan id baru.
    pub fn create(&mut self, p: Preset) -> Result<String> {
        self.insert_new(p)
    }

    /// Duplikat preset apa pun (termasuk bawaan) menjadi preset pengguna.
    pub fn duplicate(&mut self, id: &str) -> Result<String> {
        let mut p = self
            .get(id)
            .cloned()
            .ok_or_else(|| Error::NotFound(id.into()))?;
        let suffix = " (salinan)";
        let base: String = p
            .name
            .chars()
            .take(crate::schema::MAX_NAME_CHARS - suffix.chars().count())
            .collect();
        p.name = format!("{base}{suffix}");
        self.insert_new(p)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<()> {
        if self.is_builtin(id) {
            return Err(Error::ReadOnly(id.into()));
        }
        validate_name(name)?;
        let mut p = self
            .user
            .get(id)
            .cloned()
            .ok_or_else(|| Error::NotFound(id.into()))?;
        p.name = name.to_string();
        self.save(id, p)
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        if self.is_builtin(id) {
            return Err(Error::ReadOnly(id.into()));
        }
        if self.user.remove(id).is_none() {
            return Err(Error::NotFound(id.into()));
        }
        match std::fs::remove_file(self.path_for(id)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Ekspor satu preset ke bytes JSON (satu berkas kecil).
    pub fn export(&self, id: &str) -> Result<Vec<u8>> {
        self.get(id)
            .ok_or_else(|| Error::NotFound(id.into()))?
            .to_json()
    }

    /// Impor satu berkas preset. Divalidasi parser yang sama dengan APO.
    pub fn import(&mut self, bytes: &[u8]) -> Result<String> {
        let p = parse_preset(bytes)?;
        self.insert_new(p)
    }
}

fn id_from_file(path: &Path) -> Option<String> {
    if path.extension()? != "json" {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let digits = stem.strip_prefix(USER_PREFIX)?;
    if digits.is_empty() || digits.len() > 12 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(stem.to_string())
}

/// Bandingkan A/B: dua slot preset dan slot mana yang sedang didengar.
#[derive(Debug, Clone, PartialEq)]
pub struct AbCompare {
    pub a: Preset,
    pub b: Preset,
    pub listening_b: bool,
}

impl AbCompare {
    pub fn new(a: Preset, b: Preset) -> Self {
        Self {
            a,
            b,
            listening_b: false,
        }
    }

    pub fn toggle(&mut self) -> &Preset {
        self.listening_b = !self.listening_b;
        self.current()
    }

    pub fn current(&self) -> &Preset {
        if self.listening_b {
            &self.b
        } else {
            &self.a
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("micstudio-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn builtins_are_read_only() {
        let d = tmpdir("ro");
        let (mut lib, probs) = PresetLibrary::open(&d).unwrap();
        assert!(probs.is_empty());
        assert_eq!(lib.list().len(), 9);
        let p = lib.get("flat").unwrap().clone();
        assert!(matches!(lib.save("flat", p), Err(Error::ReadOnly(_))));
        assert!(matches!(lib.delete("voice-boost"), Err(Error::ReadOnly(_))));
        assert!(matches!(lib.rename("warm", "x"), Err(Error::ReadOnly(_))));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn duplicate_edit_rename_delete_persist() {
        let d = tmpdir("crud");
        let (mut lib, _) = PresetLibrary::open(&d).unwrap();
        let id = lib.duplicate("voice-boost").unwrap();
        assert_eq!(lib.get(&id).unwrap().name, "Voice Boost (salinan)");
        let mut p = lib.get(&id).unwrap().clone();
        p.gain_db = 3.0;
        lib.save(&id, p).unwrap();
        lib.rename(&id, "Suaraku").unwrap();
        let id2 = lib.duplicate(&id).unwrap();

        let (lib2, probs) = PresetLibrary::open(&d).unwrap();
        assert!(probs.is_empty());
        assert_eq!(lib2.get(&id).unwrap().name, "Suaraku");
        assert_eq!(lib2.get(&id).unwrap().gain_db, 3.0);
        assert_eq!(lib2.list().len(), 11);
        // Preset bawaan asli tidak berubah.
        assert_eq!(lib2.get("voice-boost").unwrap().gain_db, 0.0);

        let mut lib3 = lib2;
        lib3.delete(&id2).unwrap();
        assert!(lib3.get(&id2).is_none());
        let id3 = lib3.duplicate("flat").unwrap();
        assert_ne!(id3, id2, "id tidak dipakai ulang");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn import_export_roundtrip_and_name_collision() {
        let d = tmpdir("ie");
        let (mut lib, _) = PresetLibrary::open(&d).unwrap();
        let bytes = lib.export("podcast").unwrap();
        let id = lib.import(&bytes).unwrap();
        assert_eq!(lib.get(&id).unwrap().name, "Podcast (2)");
        assert!(lib
            .import(b"{\"format\":\"micstudio-preset\",\"version\":1}")
            .is_err());
        assert!(lib.import(b"bukan json").is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn corrupt_files_are_skipped_and_reported() {
        let d = tmpdir("corrupt");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("user-1.json"), b"{rusak").unwrap();
        std::fs::write(d.join("user-2.json"), vec![b' '; MAX_PRESET_BYTES + 10]).unwrap();
        std::fs::write(d.join("catatan.txt"), b"abaikan").unwrap();
        std::fs::write(d.join("user-x.json"), b"{}").unwrap();
        let good = crate::builtin::builtin("warm")
            .unwrap()
            .preset
            .to_json()
            .unwrap();
        std::fs::write(d.join("user-7.json"), good).unwrap();
        let (mut lib, probs) = PresetLibrary::open(&d).unwrap();
        assert_eq!(probs.len(), 2);
        assert_eq!(lib.list().len(), 10);
        let id = lib.duplicate("flat").unwrap();
        assert_eq!(id, "user-8");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn ab_compare_toggles() {
        let mut ab = AbCompare::new(Preset::neutral("A"), Preset::neutral("B"));
        assert_eq!(ab.current().name, "A");
        assert_eq!(ab.toggle().name, "B");
        assert_eq!(ab.toggle().name, "A");
    }
}
