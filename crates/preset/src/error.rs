//! Jenis kesalahan untuk parser dan pustaka preset.

use std::fmt;

#[derive(Debug)]
pub enum Error {
    /// Berkas melebihi batas ukuran.
    TooLarge {
        size: usize,
        max: usize,
    },
    /// Bukan UTF-8 yang sah.
    NotUtf8,
    /// JSON tidak sah atau tidak sesuai skema (termasuk field tak dikenal).
    Syntax(String),
    /// Penanda format salah (bukan berkas jenis ini).
    WrongFormat(String),
    /// Versi format tidak didukung.
    UnsupportedVersion(u32),
    /// Nilai di luar rentang atau tidak sah.
    Invalid {
        field: String,
        reason: String,
    },
    /// Preset bawaan tidak bisa diubah atau dihapus.
    ReadOnly(String),
    /// Preset tidak ditemukan.
    NotFound(String),
    /// Batas jumlah preset pengguna tercapai.
    LimitReached(usize),
    Io(std::io::Error),
}

impl Error {
    pub(crate) fn invalid(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Error::Invalid {
            field: field.into(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooLarge { size, max } => {
                write!(f, "berkas terlalu besar ({size} byte, maksimum {max})")
            }
            Error::NotUtf8 => write!(f, "berkas bukan teks UTF-8"),
            Error::Syntax(e) => write!(f, "format berkas tidak sah: {e}"),
            Error::WrongFormat(s) => write!(f, "penanda format tidak dikenal: {s:?}"),
            Error::UnsupportedVersion(v) => write!(f, "versi format {v} tidak didukung"),
            Error::Invalid { field, reason } => write!(f, "nilai {field} tidak sah: {reason}"),
            Error::ReadOnly(id) => write!(f, "preset bawaan {id:?} tidak bisa diubah"),
            Error::NotFound(id) => write!(f, "preset {id:?} tidak ditemukan"),
            Error::LimitReached(n) => write!(f, "jumlah preset pengguna sudah maksimum ({n})"),
            Error::Io(e) => write!(f, "kesalahan berkas: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
