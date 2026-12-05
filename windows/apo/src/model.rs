//! Bobot DeepFilterNet3-LL untuk profil Kualitas (D57, D58).
//!
//! Berkas [`MODEL_FILE`] dipasang paket pemasang di samping DLL APO
//! (`Program Files\MicStudio`, hanya admin yang bisa menulis). APO
//! memuatnya sekali per proses `audiodg.exe`, **di thread pemantau**
//! (`reload`), tidak pernah di LockForProcess atau thread audio. Isinya
//! harus cocok dengan hash SHA-256 [`MODEL_SHA256`] yang dikompilasi ke DLL,
//! jadi berkas lain di lokasi itu (rusak, diganti, versi lain) ditolak.
//! Penolakan apa pun berarti profil Kualitas tetap memakai RNNoise; audio
//! tidak pernah terputus karenanya.
//!
//! Model dibagi semua stream lewat `Arc` dan dilepas saat stream terakhir
//! yang memakainya ditutup. Kegagalan memuat diingat agar berkas 39 MB tidak
//! dibaca ulang tiap 500 ms: CPU tanpa SIMD dan lokasi tak diketahui sampai
//! proses berakhir; berkas hilang, rusak, atau salah hash hanya sampai berkas
//! itu berubah (ukuran atau waktu ubah), misalnya setelah dipasang ulang.
//!
//! Lokasi DLL di Windows dibaca dengan `GetModuleHandleExW` +
//! `GetModuleFileNameW`: **belum diuji di Windows**.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::SystemTime;

use dsp_core::ns::deepfilter::{Model, Weights, WeightsError};
use sha2::{Digest, Sha256};

/// Nama berkas bobot di samping `MicStudioApo.dll`.
pub const MODEL_FILE: &str = "MicStudioDfn.msdfn";
/// SHA-256 berkas hasil `tools/dfn-export` dari DFN3-LL v0.5.6 (D57).
pub const MODEL_SHA256: &str = "1114d58b130ce4bd4b68aa5f8291568de4b1d8e73f20ca519909be8bda1a0e25";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// CPU tanpa AVX2/FMA/F16C: model jauh di atas batas CPU (D56).
    NoSimd,
    /// Lokasi DLL tidak diketahui.
    NoPath,
    /// Berkas tidak ada, tak terbaca, atau terlalu besar.
    Read,
    /// Isi tidak sama dengan [`MODEL_SHA256`].
    Hash,
    /// Hash cocok tetapi parser menolak (tidak terjadi untuk berkas resmi).
    Parse(WeightsError),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSimd => write!(f, "CPU lacks AVX2/FMA/F16C"),
            Self::NoPath => write!(f, "model location unknown"),
            Self::Read => write!(f, "model file missing or unreadable"),
            Self::Hash => write!(f, "model file does not match the expected hash"),
            Self::Parse(e) => write!(f, "model file rejected: {e}"),
        }
    }
}

struct Source {
    path: PathBuf,
    sha256: String,
    /// Lewati pemeriksaan AVX2 (hanya tes; model tetap jalan dengan f32).
    allow_no_simd: bool,
}

/// Jejak berkas saat gagal dimuat: `None` = tidak ada atau tak terbaca.
type Stamp = Option<(u64, Option<SystemTime>)>;

fn stamp(path: &Path) -> Stamp {
    std::fs::metadata(path)
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

struct Failure {
    error: ModelError,
    /// `Some` = coba lagi bila jejak berkas berbeda; `None` = permanen.
    retry_unless: Option<(PathBuf, Stamp)>,
}

struct Cache {
    model: Weak<Model>,
    failed: Option<Failure>,
    source: Option<Source>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    model: Weak::new(),
    failed: None,
    source: None,
});

/// Model untuk profil Kualitas: dari cache, atau dimuat sekarang (ratusan
/// milidetik; hanya dari thread pemantau). Kegagalan diingat.
pub(crate) fn get_or_load() -> Result<Arc<Model>, ModelError> {
    let mut c = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(m) = c.model.upgrade() {
        return Ok(m);
    }
    if let Some(f) = &c.failed {
        match &f.retry_unless {
            Some((p, st)) if stamp(p) != *st => {}
            _ => return Err(f.error.clone()),
        }
    }
    let (path, sha, allow) = match &c.source {
        Some(s) => (s.path.clone(), s.sha256.clone(), s.allow_no_simd),
        None => match default_path() {
            Some(p) => (p, MODEL_SHA256.to_owned(), false),
            None => {
                c.failed = Some(Failure {
                    error: ModelError::NoPath,
                    retry_unless: None,
                });
                return Err(ModelError::NoPath);
            }
        },
    };
    // Jejak sebelum membaca: berkas yang berubah saat dibaca dicoba lagi.
    let st = stamp(&path);
    match load(&path, &sha, allow) {
        Ok(m) => {
            c.model = Arc::downgrade(&m);
            c.failed = None;
            Ok(m)
        }
        Err(e) => {
            let retry_unless = match e {
                ModelError::NoSimd | ModelError::NoPath => None,
                ModelError::Read | ModelError::Hash | ModelError::Parse(_) => Some((path, st)),
            };
            c.failed = Some(Failure {
                error: e.clone(),
                retry_unless,
            });
            Err(e)
        }
    }
}

/// Status terakhir: `None` = belum pernah dimuat atau sedang dipakai,
/// `Some(e)` = gagal.
pub fn last_error() -> Option<ModelError> {
    CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .failed
        .as_ref()
        .map(|f| f.error.clone())
}

/// Ganti sumber model (tes dan harness). Mengosongkan cache dan kegagalan.
#[doc(hidden)]
pub fn set_source_for_tests(path: Option<PathBuf>, sha256: &str, allow_no_simd: bool) {
    let mut c = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    c.source = path.map(|path| Source {
        path,
        sha256: sha256.to_owned(),
        allow_no_simd,
    });
    c.model = Weak::new();
    c.failed = None;
}

/// Hash SHA-256 heksadesimal (tes).
#[doc(hidden)]
pub fn sha256_hex(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

/// Lokasi berkas model bila DLL APO ada di `dll` (aplikasi memakai ini
/// untuk lokasi terpasang di Program Files).
pub fn path_beside(dll: &Path) -> PathBuf {
    dll.with_file_name(MODEL_FILE)
}

/// Pemeriksaan yang sama dengan yang dilakukan APO sebelum memuat model
/// (CPU, berkas, hash), tanpa mengurai bobotnya. Dipakai aplikasi untuk
/// memberi tahu bahwa profil Kualitas akan memakai RNNoise (D60). Membaca
/// seluruh berkas (sekitar 39 MB): panggil dari thread latar.
pub fn check_file(path: &Path) -> Result<(), ModelError> {
    read_verified(path, MODEL_SHA256, false).map(drop)
}

fn read_verified(path: &Path, sha256: &str, allow_no_simd: bool) -> Result<Vec<u8>, ModelError> {
    if !allow_no_simd && !Model::simd_available() {
        return Err(ModelError::NoSimd);
    }
    let bytes =
        read_capped(path, dsp_core::ns::deepfilter::MAX_WEIGHT_BYTES).ok_or(ModelError::Read)?;
    if !sha256_hex(&bytes).eq_ignore_ascii_case(sha256) {
        return Err(ModelError::Hash);
    }
    Ok(bytes)
}

fn load(path: &Path, sha256: &str, allow_no_simd: bool) -> Result<Arc<Model>, ModelError> {
    let bytes = read_verified(path, sha256, allow_no_simd)?;
    let w = Weights::parse(&bytes).map_err(ModelError::Parse)?;
    // Lepas berkas mentah sebelum kuantisasi: puncak memori lebih kecil.
    drop(bytes);
    Ok(Arc::new(Model::new(w)))
}

/// Baca berkas biasa paling banyak `max` byte, kapasitas dari ukuran berkas
/// (tanpa penggandaan buffer sampai 2x).
fn read_capped(path: &Path, max: usize) -> Option<Vec<u8>> {
    let f = std::fs::File::open(path).ok()?;
    let m = f.metadata().ok()?;
    if !m.is_file() || m.len() > max as u64 {
        return None;
    }
    let mut buf = Vec::with_capacity(m.len() as usize + 1);
    f.take(max as u64 + 1).read_to_end(&mut buf).ok()?;
    (buf.len() <= max).then_some(buf)
}

fn default_path() -> Option<PathBuf> {
    module_dir().map(|d| d.join(MODEL_FILE))
}

/// Folder DLL ini. BELUM DIUJI DI WINDOWS.
#[cfg(windows)]
fn module_dir() -> Option<PathBuf> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, size: u32) -> u32;
    }
    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    let mut h: *mut c_void = std::ptr::null_mut();
    let addr = module_dir as fn() -> Option<PathBuf> as *const u16;
    // SAFETY: `addr` adalah alamat kode di modul ini; `h` keluaran valid.
    if unsafe { GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, addr, &mut h) } == 0 {
        return None;
    }
    let mut buf = vec![0u16; 2048];
    // SAFETY: `buf` berisi `buf.len()` u16.
    let n = unsafe { GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let p = PathBuf::from(OsString::from_wide(&buf[..n]));
    p.parent().map(Path::to_path_buf)
}

#[cfg(not(windows))]
fn module_dir() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_file_rejects_missing_and_wrong_file() {
        let d = std::env::temp_dir().join(format!("msapo-model-check-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = path_beside(&d.join("MicStudioApo.dll"));
        assert_eq!(p.file_name().unwrap(), MODEL_FILE);
        let missing = check_file(&p);
        std::fs::write(&p, b"bukan model").unwrap();
        let wrong = check_file(&p);
        // Hash benar tetapi bukan berkas resmi: diperiksa lewat read_verified.
        let ok = read_verified(&p, &sha256_hex(b"bukan model"), true);
        std::fs::remove_dir_all(&d).unwrap();
        if Model::simd_available() {
            assert_eq!(missing, Err(ModelError::Read));
            assert_eq!(wrong, Err(ModelError::Hash));
        } else {
            assert_eq!(missing, Err(ModelError::NoSimd));
            assert_eq!(wrong, Err(ModelError::NoSimd));
        }
        assert_eq!(ok.unwrap(), b"bukan model");
    }
}
