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
                write!(f, "file too large ({size} bytes, maximum {max})")
            }
            Error::NotUtf8 => write!(f, "file is not UTF-8 text"),
            Error::Syntax(e) => write!(f, "invalid file format: {e}"),
            Error::WrongFormat(s) => write!(f, "unknown format marker: {s:?}"),
            Error::UnsupportedVersion(v) => write!(f, "format version {v} not supported"),
            Error::Invalid { field, reason } => write!(f, "invalid {field} value: {reason}"),
            Error::ReadOnly(id) => write!(f, "built-in preset {id:?} cannot be changed"),
            Error::NotFound(id) => write!(f, "preset {id:?} not found"),
            Error::LimitReached(n) => write!(f, "maximum number of user presets reached ({n})"),
            Error::Io(e) => write!(f, "file error: {e}"),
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
