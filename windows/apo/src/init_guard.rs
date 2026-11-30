//! Penanda inisialisasi: mematikan efek APO sendiri setelah kegagalan
//! berulang (PLAN.md, "Fail-open").
//!
//! Cara kerja (tanpa I/O di thread audio):
//! - `LockForProcess` -> [`InitGuard::begin`]: penghitung `pending` dinaikkan
//!   dan disimpan *sebelum* pemrosesan dimulai.
//! - `UnlockForProcess` (berhenti normal) -> [`InitGuard::end_clean`]:
//!   penghitung dikembalikan ke 0.
//! - Bila `audiodg.exe` crash di tengah, `end_clean` tidak pernah terjadi,
//!   jadi penghitung tetap naik. Setelah [`MAX_PENDING`] sesi berturut-turut
//!   tanpa penutupan bersih, APO melewatkan audio apa adanya sampai pengguna
//!   menekan "Perbaiki" di aplikasi ([`InitGuard::reset_by_user`]).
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

    pub fn begin(&self) -> GuardDecision {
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
            Err(_) => return GuardDecision::Bypass("penanda inisialisasi tidak bisa dibaca"),
        };
        if state.disabled {
            return GuardDecision::Bypass("APO dinonaktifkan setelah kegagalan berulang");
        }
        if state.pending >= MAX_PENDING {
            state.disabled = true;
            let _ = self.save(&state);
            return GuardDecision::Bypass("APO dinonaktifkan setelah kegagalan berulang");
        }
        state.pending += 1;
        match self.save(&state) {
            Ok(()) => GuardDecision::Proceed,
            Err(_) => GuardDecision::Bypass("penanda inisialisasi tidak bisa ditulis"),
        }
    }

    /// Penutupan bersih: sesi ini tidak crash.
    pub fn end_clean(&self) -> io::Result<()> {
        let mut state = match self.store.load()? {
            Some(b) => State::parse(&b).unwrap_or_else(State::fresh),
            None => State::fresh(),
        };
        if !state.disabled {
            state.pending = 0;
        }
        self.save(&state)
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

    #[test]
    fn clean_sessions_never_disable() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        for _ in 0..20 {
            assert_eq!(g.begin(), GuardDecision::Proceed);
            g.end_clean().unwrap();
        }
        assert!(!g.is_disabled());
    }

    #[test]
    fn repeated_crashes_disable_until_user_reset() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        for _ in 0..MAX_PENDING {
            assert_eq!(g.begin(), GuardDecision::Proceed); // crash: tanpa end_clean
        }
        assert!(matches!(g.begin(), GuardDecision::Bypass(_)));
        assert!(g.is_disabled());
        // Penutupan bersih saat bypass tidak mengaktifkan kembali.
        g.end_clean().unwrap();
        assert!(matches!(g.begin(), GuardDecision::Bypass(_)));
        g.reset_by_user().unwrap();
        assert_eq!(g.begin(), GuardDecision::Proceed);
    }

    #[test]
    fn one_crash_then_clean_recovers() {
        let m = Mem::default();
        let g = InitGuard::new(&m);
        g.begin();
        g.begin();
        g.end_clean().unwrap();
        for _ in 0..MAX_PENDING {
            assert_eq!(g.begin(), GuardDecision::Proceed);
        }
    }

    #[test]
    fn corrupt_or_unwritable_marker_bypasses() {
        let m = Mem::default();
        *m.data.borrow_mut() = Some(b"{rusak".to_vec());
        let g = InitGuard::new(&m);
        assert!(matches!(g.begin(), GuardDecision::Bypass(_)));
        assert!(g.is_disabled());
        let m2 = Mem {
            fail_save: true,
            ..Default::default()
        };
        assert!(matches!(
            InitGuard::new(&m2).begin(),
            GuardDecision::Bypass(_)
        ));
    }
}
