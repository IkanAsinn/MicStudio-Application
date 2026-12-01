//! Jendela dan tray Mic Studio (D43).
//!
//! - [`model`]: model tampilan portabel (kurva EQ, kartu band, format angka),
//!   diuji di Linux;
//! - `app` (hanya Windows): jendela Slint. **BELUM DIUJI DI WINDOWS** kecuali
//!   dicatat di PROGRESS.md.
//!
//! Tahap ini pratinjau: perubahan di jendela belum dikirim ke APO karena
//! jalur tulis folder pengguna (D42) belum dibuat. Jendela tidak menulis
//! berkas, registry, atau setelan audio apa pun.

pub mod model;

#[cfg(windows)]
pub mod app;
