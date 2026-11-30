//! Abstraksi folder cadangan. Implementasi nyata ([`DirStorage`]) menulis
//! atomik; implementasi uji bisa menyuntikkan kegagalan (folder penuh).

use std::io;
use std::path::{Path, PathBuf};

use preset::fsio::{atomic_write, read_limited};

pub trait Storage {
    /// Nama berkas di folder (tanpa path), urutan bebas.
    fn list(&self) -> io::Result<Vec<String>>;
    /// Baca paling banyak `max` byte; lebih besar = error.
    fn read(&self, name: &str, max: usize) -> io::Result<Vec<u8>>;
    /// Tulis atomik: berhasil penuh atau tidak mengubah apa pun.
    fn write_atomic(&self, name: &str, bytes: &[u8]) -> io::Result<()>;
    fn remove(&self, name: &str) -> io::Result<()>;
    fn exists(&self, name: &str) -> bool {
        self.list()
            .map(|l| l.iter().any(|n| n == name))
            .unwrap_or(false)
    }
}

/// Folder nyata, misalnya `ProgramData\MicStudio\backups`.
pub struct DirStorage {
    dir: PathBuf,
}

impl DirStorage {
    pub fn open(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    fn path(&self, name: &str) -> io::Result<PathBuf> {
        if !is_safe_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "nama berkas tidak sah",
            ));
        }
        Ok(self.dir.join(name))
    }
}

/// Hanya nama sederhana: huruf/angka/`-`/`.`/`_`, tanpa pemisah path,
/// tidak diawali titik, maksimum 64 karakter.
pub fn is_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
}

impl Storage for DirStorage {
    fn list(&self) -> io::Result<Vec<String>> {
        let mut v = Vec::new();
        for e in std::fs::read_dir(&self.dir)? {
            let e = e?;
            if e.file_type()?.is_file() {
                if let Some(n) = e.file_name().to_str() {
                    if is_safe_name(n) {
                        v.push(n.to_string());
                    }
                }
            }
        }
        Ok(v)
    }

    fn read(&self, name: &str, max: usize) -> io::Result<Vec<u8>> {
        read_limited(&self.path(name)?, max)
    }

    fn write_atomic(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        atomic_write(&self.path(name)?, bytes)
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        std::fs::remove_file(self.path(name)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names() {
        assert!(is_safe_name("snap-0000000001.mss"));
        for bad in ["", "../x", "a/b", "a\\b", ".hidden", "c:x", &"a".repeat(65)] {
            assert!(!is_safe_name(bad), "{bad}");
        }
    }
}
