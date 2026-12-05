//! Jendela dan tray MicStudio (D43, D46).
//!
//! - [`model`]: model tampilan portabel (kurva EQ, kartu band, format angka),
//!   diuji di Linux;
//! - [`store`]: baca/tulis setelan aktif `user\active.json` yang dibaca APO
//!   (D42), portabel dan diuji di Linux;
//! - [`controller`]: keadaan setelan bersama tray dan jendela, termasuk
//!   pengembalian tampilan saat penulisan ditolak (D44), portabel dan diuji;
//! - [`launch`]: argumen peluncuran (biasa atau autostart), diuji;
//! - [`screens`]: isi layar Status dan Cadangan (hanya baca), diuji;
//! - `gain` (hanya Windows): gain mic Windows di thread latar;
//! - `app` dan `tray` (hanya Windows): jendela Slint dan ikon tray Win32.
//!   **BELUM DIUJI DI WINDOWS** kecuali dicatat di PROGRESS.md.
//!
//! Aplikasi hanya menulis `ProgramData\MicStudio\user\active.json` (bila
//! folder itu sudah dibuat pemasang) dan, atas pilihan pengguna di menu
//! tray, nilai autostart di `HKCU\...\Run`.

pub mod controller;
pub mod launch;
pub mod model;
pub mod screens;
pub mod store;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod gain;
#[cfg(windows)]
pub mod tray;
