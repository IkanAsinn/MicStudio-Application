//! Penerapan ulang `active.json` saat stream berjalan.
//!
//! Uji VM (2026-11-30): audiodg memakai ulang instance APO yang sudah
//! "terkunci" (LockForProcess) untuk stream baru, misalnya saat Edge dibuka
//! ulang, sehingga konfigurasi yang hanya dibaca di LockForProcess tidak
//! pernah diperbarui. Equalizer APO membaca ulang berkas konfigurasinya saat
//! berubah; modul ini melakukan hal yang sama.
//!
//! Satu thread pemantau per proses, hanya hidup selama ada instance
//! terdaftar. Thread itu memeriksa waktu ubah dan ukuran `active.json` tiap
//! [`POLL_INTERVAL`] (bukan thread audio; tanpa membaca isi bila tidak
//! berubah), lalu menerapkan isinya lewat `MsApo::apply_config` (lock-free
//! terhadap thread audio). Instance terakhir yang ditutup menghentikan dan
//! menunggu thread itu, sehingga tidak ada kode DLL yang masih berjalan saat
//! DLL boleh dibongkar.
//!
//! Yang diterapkan ulang: parameter rantai, saklar Efek, dan profil noise
//! suppression (D58: model ditukar lewat `SuppressorSlot`; bobot DFN dimuat
//! di thread ini, di luar lock). Penanda inisialisasi tetap dari saat stream
//! dibuka.
//! BELUM DIUJI DI WINDOWS.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use crate::ffi::MsApo;

/// Selang pemeriksaan berkas. Satu `stat` per selang: biaya daya diabaikan.
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Cap berkas: waktu ubah dan ukuran. `None` = berkas tidak ada/tak terbaca.
pub(crate) type Stamp = Option<(SystemTime, u64)>;

/// Tanpa mengikuti tautan: hanya untuk mendeteksi perubahan; isi tetap
/// dibaca lewat `ffi::read_active` yang menolak tautan.
pub(crate) fn stamp(path: &Path) -> Stamp {
    let m = std::fs::symlink_metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

struct Entry {
    /// Pointer `MsApo` sebagai angka; valid selama ada di daftar (pelepasan
    /// mengambil lock yang sama sebelum objek dibebaskan).
    apo: usize,
    path: PathBuf,
    last: Stamp,
}

struct State {
    entries: Vec<Entry>,
    running: bool,
    /// Naik setiap thread baru dibuat atau dihentikan; thread keluar bila
    /// generasinya bukan lagi yang berlaku.
    generation: u64,
    handle: Option<JoinHandle<()>>,
}

static STATE: Mutex<State> = Mutex::new(State {
    entries: Vec::new(),
    running: false,
    generation: 0,
    handle: None,
});
static WAKE: Condvar = Condvar::new();

fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Daftarkan instance. `last` = cap berkas sebelum isinya dibaca saat
/// dibuka, agar perubahan sesudahnya tetap diterapkan.
///
/// # Safety
/// `apo` hidup sampai [`unregister`] dipanggil untuk pointer yang sama.
pub(crate) unsafe fn register(apo: *const MsApo, path: PathBuf, last: Stamp) {
    let old = {
        let mut s = lock();
        s.entries.push(Entry {
            apo: apo as usize,
            path,
            last,
        });
        if s.running {
            None
        } else {
            // Thread lama (bila ada) sudah diminta berhenti; kumpulkan
            // setelah lock dilepas.
            let old = s.handle.take();
            s.generation = s.generation.wrapping_add(1);
            let generation = s.generation;
            match std::thread::Builder::new()
                .name("micstudio-reload".into())
                .spawn(move || watch(generation))
            {
                Ok(h) => {
                    s.running = true;
                    s.handle = Some(h);
                }
                // Gagal membuat thread: konfigurasi tetap dari saat dibuka.
                Err(_) => s.entries.retain(|e| e.apo != apo as usize),
            }
            old
        }
    };
    if let Some(h) = old {
        let _ = h.join();
    }
}

/// Lepas instance sebelum dibebaskan. Instance terakhir menunggu thread
/// pemantau selesai.
pub(crate) fn unregister(apo: *const MsApo) {
    let handle = {
        let mut s = lock();
        s.entries.retain(|e| e.apo != apo as usize);
        if s.entries.is_empty() && s.running {
            // Hentikan thread ini sekarang juga (bukan menunggu ia melihat
            // daftar kosong), agar `register` berikutnya membuat thread baru
            // dan join di bawah tidak menunggu thread yang tetap hidup.
            s.running = false;
            s.generation = s.generation.wrapping_add(1);
            WAKE.notify_all();
            s.handle.take()
        } else {
            None
        }
    };
    if let Some(h) = handle {
        let _ = h.join();
    }
}

/// Jumlah instance terdaftar dan apakah thread berjalan (untuk tes).
#[cfg(test)]
pub(crate) fn status() -> (usize, bool) {
    let s = lock();
    (s.entries.len(), s.running)
}

fn watch(generation: u64) {
    let mut s = lock();
    loop {
        if s.generation != generation {
            return;
        }
        // Kumpulkan berkas yang perlu dibaca (tanpa I/O di bawah lock).
        let mut paths: Vec<PathBuf> = s.entries.iter().map(|e| e.path.clone()).collect();
        paths.sort();
        paths.dedup();
        drop(s);
        let fresh: Vec<(PathBuf, Stamp, Option<Vec<u8>>)> = paths
            .into_iter()
            .map(|p| {
                let st = stamp(&p);
                (p, st, None)
            })
            .collect();
        s = lock();
        let mut fresh = fresh;
        for (path, st, bytes) in &mut fresh {
            let changed = s.entries.iter().any(|e| &e.path == path && e.last != *st);
            if !changed {
                continue;
            }
            // Baca isi di luar lock, lalu terapkan di bawah lock (pointer
            // hanya sah selama lock dipegang).
            drop(s);
            *bytes = st.and_then(|_| crate::ffi::read_active(path));
            s = lock();
            if s.generation != generation {
                return;
            }
            for e in s
                .entries
                .iter_mut()
                .filter(|e| &e.path == path && e.last != *st)
            {
                e.last = *st;
                // SAFETY: entri masih terdaftar dan lock dipegang, jadi
                // `unregister` (dan pembebasan objek) belum terjadi.
                let a = unsafe { &*(e.apo as *const MsApo) };
                match bytes.as_deref() {
                    Some(b) => {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            a.apply_config(b)
                        }));
                    }
                    // Berkas hilang: fail-open, efek dimatikan.
                    None => a.disable_effects(),
                }
            }
        }
        if s.generation != generation {
            return;
        }
        // Profil noise suppression: muat model DFN (sekali per proses) di luar
        // lock bila ada instance yang memintanya, lalu tawarkan model.
        // SAFETY (kedua blok): entri terdaftar dan lock dipegang.
        let need = s
            .entries
            .iter()
            .any(|e| unsafe { &*(e.apo as *const MsApo) }.wants_quality_model());
        let model = if need {
            drop(s);
            let m = std::panic::catch_unwind(crate::model::get_or_load)
                .ok()
                .and_then(Result::ok);
            s = lock();
            if s.generation != generation {
                return;
            }
            m
        } else {
            None
        };
        for e in &s.entries {
            let a = unsafe { &*(e.apo as *const MsApo) };
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                a.service_ns(model.as_ref())
            }));
        }
        drop(model);
        s = WAKE
            .wait_timeout(s, POLL_INTERVAL)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}
