//! Inti APO Mic Studio: C ABI yang dipanggil shim COM C++ (`shim/`).
//!
//! Logika di crate ini portabel dan diuji di Linux. Integrasi dengan
//! `audiodg.exe` lewat shim C++ **belum diuji di Windows**.
//!
//! Isi:
//! - [`clsid`]: CLSID terpisah untuk debug dan rilis;
//! - [`init_guard`]: penanda inisialisasi (bypass setelah crash berulang);
//! - [`install_state`]: catatan pemasangan (`install.json`), termasuk
//!   endpoint yang boleh diproses;
//! - [`ffi`]: fungsi `extern "C"` dengan `catch_unwind` dan fail-open;
//! - [`reload`]: penerapan ulang `active.json` saat stream berjalan;
//! - [`model`]: bobot DeepFilterNet profil Kualitas (D58).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod clsid;
pub mod ffi;
pub mod init_guard;
pub mod install_state;
pub mod model;
pub mod reload;

pub use ffi::MsApo;
