//! Penanda inisialisasi: mematikan efek APO sendiri setelah kegagalan
//! berulang (PLAN.md, "Fail-open").
//!
//! Yang dihitung adalah **proses** `audiodg.exe`, bukan instance APO. Audiodg
//! bisa membuat beberapa instance di satu proses (uji VM: sebagai SFX satu
//! per aplikasi; sebagai EFX juga instance sementara untuk memeriksa format,
//! D35), dan semuanya mati bersama bila proses crash.
//!
//! Cara kerja (tanpa I/O di thread audio):
//! - `LockForProcess` -> [`InitGuard::begin`]: instance pertama di proses ini
//!   menaikkan `pending` dan menyimpannya *sebelum* pemrosesan dimulai.
//!   Instance berikutnya di proses yang sama hanya memeriksa status nonaktif.
//! - `UnlockForProcess` (berhenti normal) -> [`InitGuard::end`] dengan
//!   `clean = true`: bila ini instance terakhir yang berjalan, `pending`
//!   kembali ke 0. Selama instance lain (mis. mic kedua, D62) masih berjalan,
//!   hitungan dipertahankan agar crash dari instance itu tetap tercatat.
//! - Bila `audiodg.exe` crash sebelum ada penutupan bersih, `pending` tetap
//!   naik. Setelah [`MAX_PENDING`] proses berturut-turut seperti itu, APO
//!   melewatkan audio apa adanya sampai pengguna menekan "Perbaiki" di
//!   aplikasi ([`InitGuard::reset_by_user`]).
//!
//! Status per proses ([`ProcessState`]) dijaga satu `Mutex` di `ffi.rs`, jadi
//! baca-ubah-tulis berkas penanda tidak berbalapan antar-thread. Lock ini
//! hanya dipakai di `LockForProcess`/`UnlockForProcess`, tidak di jalur
//! pemrosesan audio. Berkas ditulis atomik (berkas sementara lalu ganti nama).
//!
//! Penanda rusak atau tidak bisa ditulis juga berarti bypass: tanpa
//! penanda, crash berulang tidak bisa dideteksi.

use std::io;

use serde::{Deserialize, Serialize};

pub const MAX_PENDING: u32 = 3;
const FORMAT: &str = "micstudio-apo-guard";
const MAX_BYTES: usize = 1024;

pub trait MarkerStore {
    /// `Ok(None)` bila penanda belum ada.
    fn load(&self) -> io::Result<Option<Vec<u8>>>;
    fn save(&self, bytes: &[u8]) -> io::Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    format: String,
    version: u32,
    pending: u32,
    disabled: bool,
}

impl State {
    fn fresh() -> Self {
        Self {
            format: FORMAT.into(),
            version: 1,
            pending: 0,
            disabled: false,
        }
    }
    fn parse(b: &[u8]) -> Option<Self> {
        if b.len() > MAX_BYTES {
            return None;
        }
        let s: State = serde_json::from_slice(b).ok()?;
        (s.format == FORMAT && s.version == 1 && s.pending <= 1000).then_some(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardDecision {
    /// Efek boleh dijalankan sesuai konfigurasi.
    Proceed,
    /// Lewati audio apa adanya. Alasan untuk diagnostik.
    Bypass(&'static str),
}

/// Status penanda milik satu proses `audiodg.exe`.
#[derive(Debug, Default)]
pub struct ProcessState {
    /// Instance yang sedang berjalan setelah `begin` memberi `Proceed`.
    active: u32,
    /// Proses ini sudah menaikkan `pending` dan belum ditutup bersih.
    counted: bool,
}

impl ProcessState {
    pub const fn new() -> Self {
        Self {
            active: 0,
            counted: false,
        }
    }
}

pub struct InitGuard<M: MarkerStore> {
    store: M,
}

impl<M: MarkerStore> InitGuard<M> {
    pub fn new(store: M) -> Self {
        Self { store }
    }

    fn save(&self, s: &State) -> io::Result<()> {
        let b = serde_json::to_vec(s).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.store.save(&b)
    }

    /// Dipanggil dari `LockForProcess`. Bila hasilnya `Proceed`, pemanggil
    /// wajib memanggil [`InitGuard::end`] tepat sekali untuk instance itu.
    pub fn begin(&self, proc_state: &mut ProcessState) -> GuardDecision {
        let mut state = match self.store.load() {
            Ok(None) => State::fresh(),
            Ok(Some(b)) => match State::parse(&b) {
                Some(s) => s,
                None => {
                    // Penanda rusak: anggap tidak aman, nonaktifkan efek.
                    let mut s = State::fresh();
                    s.disabled = true;
                    s.pending = MAX_PENDING;
                    let _ = self.save(&s);
                    return GuardDecision::Bypass("penanda inisialisasi rusak");
                }
            },
            Err(_) => return GuardDecision::Bypass("init guard cannot be read"),
        };
        if state.disabled {
            return GuardDecision::Bypass("APO dinonaktifkan setelah kegagalan berulang");
        }
        if !proc_state.counted {
            if state.pending >= MAX_PENDING {
                state.disabled = true;
                let _ = self.save(&state);
                return GuardDecision::Bypass("APO dinonaktifkan setelah kegagalan berulang");
            }
            state.pending += 1;
            if self.save(&state).is_err() {
                return GuardDecision::Bypass("init guard cannot be written");
            }
            proc_state.counted = true;
        }
        proc_state.active = proc_state.active.saturating_add(1);
        GuardDecision::Proceed
    }

    /// Akhir satu instance yang mendapat `Proceed`. `clean = true` berarti
    /// penutupan normal (`UnlockForProcess`): bila tidak ada instance lain
    /// yang masih berjalan, `pending` dikembalikan ke 0. `clean = false`
    /// (instance gagal atau dibongkar tanpa Unlock) tidak mengubah berkas.
    pub fn end(&self, proc_state: &mut ProcessState, clean: bool) -> io::Result<()> {
        proc_state.active = proc_state.active.saturating_sub(1);
        if !clean || !proc_state.counted || proc_state.active > 0 {
            return Ok(());
        }
        let mut state = match self.store.load()? {
            Some(b) => State::parse(&b).unwrap_or_else(State::fresh),
            None => State::fresh(),
        };
        if state.disabled {
            return Ok(());
        }
        state.pending = 0;
        self.save(&state)?;
        // Instance berikutnya di proses ini dihitung lagi, sehingga crash
        // setelah titik ini tetap tercatat.
        proc_state.counted = false;
        Ok(())
    }

    /// Tombol "Perbaiki" di aplikasi: aktifkan kembali.
    pub fn reset_by_user(&self) -> io::Result<()> {
        self.save(&State::fresh())
    }

    pub fn is_disabled(&self) -> bool {
        matches!(self.store.load(), Ok(Some(b)) if State::parse(&b).is_none_or(|s| s.disabled))
    }
}

/// Penanda di berkas (Windows: `ProgramData\MicStudio\guard\apo-guard.json`).
/// `audiodg.exe` berjalan sebagai LOCAL SERVICE; hanya folder `guard` yang
/// boleh ditulisinya (izin dipasang pemasang, `windows/app/src/win/secure_dir.rs`).
/// Lihat https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture
pub struct FileMarker {
    pub path: std::path::PathBuf,
}

impl MarkerStore for FileMarker {
    fn load(&self) -> io::Result<Option<Vec<u8>>> {
        match preset::fsio::read_limited(&self.path, MAX_BYTES) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn save(&self, bytes: &[u8]) -> io::Result<()> {
        preset::fsio::atomic_write(&self.path, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Mem {
        data: RefCell<Option<Vec<u8>>>,
        fail_save: bool,
    }

    impl MarkerStore for &Mem {
        fn load(&self) -> io::Result<Option<Vec<u8>>> {
            Ok(self.data.borrow().clone())
        }
        fn save(&self, b: &[u8]) -> io::Result<()> {
            if self.fail_save {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            *self.data.borrow_mut() = Some(b.to_vec());
            Ok(())
        }
    }

    fn pending(m: &Mem) -> u32 {
        State::parse(m.data.borrow().as_deref().unwrap())
            .unwrap()
            .pending
    }

    #[test]
    fn clean_sessions_never_disable() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        let mut p = ProcessState::new();
        for _ in 0..20 {
            assert_eq!(g.begin(&mut p), GuardDecision::Proceed);
            g.end(&mut p, true).unwrap();
        }
        assert!(!g.is_disabled());
    }

    /// Satu proses crash = satu kegagalan; proses baru = `ProcessState` baru.
    #[test]
    fn repeated_crashes_disable_until_user_reset() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        for _ in 0..MAX_PENDING {
            let mut p = ProcessState::new();
            assert_eq!(g.begin(&mut p), GuardDecision::Proceed); // crash: tanpa end
        }
        let mut p = ProcessState::new();
        assert!(matches!(g.begin(&mut p), GuardDecision::Bypass(_)));
        assert!(g.is_disabled());
        // Penutupan bersih saat bypass tidak mengaktifkan kembali.
        g.end(&mut p, true).unwrap();
        assert!(matches!(
            g.begin(&mut ProcessState::new()),
            GuardDecision::Bypass(_)
        ));
        g.reset_by_user().unwrap();
        assert_eq!(g.begin(&mut ProcessState::new()), GuardDecision::Proceed);
    }

    /// Banyak instance bersamaan di satu proses (mis. SFX: satu per stream)
    /// tidak boleh dianggap crash berulang.
    #[test]
    fn concurrent_streams_in_one_process_never_disable() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        let mut p = ProcessState::new();
        for _ in 0..(MAX_PENDING * 4) {
            assert_eq!(g.begin(&mut p), GuardDecision::Proceed);
        }
        assert_eq!(pending(&m), 1);
        assert!(!g.is_disabled());
        // Proses lain sesudahnya (crash ini dihitung sekali).
        let mut q = ProcessState::new();
        assert_eq!(g.begin(&mut q), GuardDecision::Proceed);
        assert_eq!(pending(&m), 2);
    }

    /// Semua stream selesai normal: proses sehat, `pending` 0, dan stream
    /// berikutnya di proses yang sama dihitung lagi.
    #[test]
    fn clean_end_resets_and_later_crash_still_counts() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        let mut p = ProcessState::new();
        g.begin(&mut p);
        g.begin(&mut p);
        g.end(&mut p, true).unwrap();
        g.end(&mut p, true).unwrap();
        assert_eq!(pending(&m), 0);
        g.begin(&mut p);
        assert_eq!(pending(&m), 1);
    }

    /// Dua mic: yang satu ditutup normal, yang lain lalu membuat proses
    /// crash. Crash itu tetap dihitung, sehingga APO akhirnya mati sendiri.
    #[test]
    fn closing_one_mic_does_not_hide_crashes_of_the_other() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        for _ in 0..MAX_PENDING {
            let mut p = ProcessState::new();
            assert_eq!(g.begin(&mut p), GuardDecision::Proceed);
            assert_eq!(g.begin(&mut p), GuardDecision::Proceed);
            g.end(&mut p, true).unwrap(); // lalu crash
        }
        assert!(matches!(
            g.begin(&mut ProcessState::new()),
            GuardDecision::Bypass(_)
        ));
        assert!(g.is_disabled());
    }

    #[test]
    fn unclean_end_keeps_count() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        let mut p = ProcessState::new();
        g.begin(&mut p);
        g.end(&mut p, false).unwrap();
        assert_eq!(pending(&m), 1);
    }

    #[test]
    fn one_crash_then_clean_recovers() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        g.begin(&mut ProcessState::new());
        let mut p = ProcessState::new();
        g.begin(&mut p);
        g.end(&mut p, true).unwrap();
        for _ in 0..MAX_PENDING {
            assert_eq!(g.begin(&mut ProcessState::new()), GuardDecision::Proceed);
        }
    }

    #[test]
    fn corrupt_or_unwritable_marker_bypasses() {
        let m = Mem::default();
        *m.data.borrow_mut() = Some(b"{rusak".to_vec());
        let g = InitGuard::new(&m);
        assert!(matches!(
            g.begin(&mut ProcessState::new()),
            GuardDecision::Bypass(_)
        ));
        assert!(g.is_disabled());
        let m2 = Mem {
            fail_save: true,
            ..Default::default()
        };
        assert!(matches!(
            InitGuard::new(&m2).begin(&mut ProcessState::new()),
            GuardDecision::Bypass(_)
        ));
    }
}
