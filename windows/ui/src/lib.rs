//! Jendela dan tray Mic Studio (D43).
//!
//! - [`model`]: model tampilan portabel (kurva EQ, kartu band, format angka),
//!   diuji di Linux;
//! - [`store`]: baca/tulis setelan aktif `user\active.json` yang dibaca APO
//!   (D42), portabel dan diuji di Linux;
//! - `app` (hanya Windows): jendela Slint. **BELUM DIUJI DI WINDOWS** kecuali
//!   dicatat di PROGRESS.md.
//!
//! Jendela hanya menulis `ProgramData\MicStudio\user\active.json`, dan
//! hanya bila folder itu sudah dibuat pemasang. Tidak ada registry atau
//! berkas lain yang ditulis.

pub mod model;
pub mod store;

#[cfg(windows)]
pub mod app;
