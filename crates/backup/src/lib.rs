//! # backup
//!
//! Cadangan otomatis sesuai bagian "Cadangan otomatis" di PLAN.md:
//! snapshot berisi konfigurasi aktif, preset pengguna, pengaturan, salinan
//! DLL APO terakhir yang stabil, gain mic terakhir, dan registrasi APO.
//!
//! - Penulisan atomik (berkas sementara lalu rename), checksum SHA-256 per
//!   isi dan untuk seluruh berkas, nomor versi format.
//! - Retensi 10 snapshot biasa + terakhir-baik + sebelum-pemasangan (dua
//!   yang terakhir tidak dihapus otomatis).
//! - Pemulihan memvalidasi semua isi dengan parser yang sama dengan aplikasi
//!   sebelum menulis apa pun, dan hanya mengembalikan data.
//! - Audio tidak pernah dicadangkan.

pub mod container;
pub mod items;
pub mod storage;
pub mod store;

pub use container::ItemKind;
pub use items::{FolderRegistry, FolderState, RegistryStore, SystemState};
pub use storage::{DirStorage, Storage};
pub use store::{
    BackupError, BackupStore, LastGoodPolicy, RestoreOptions, RestoreReport, SnapshotInfo,
    SnapshotKind, LAST_GOOD_FILE, PRE_INSTALL_FILE, RETAIN_REGULAR,
};
