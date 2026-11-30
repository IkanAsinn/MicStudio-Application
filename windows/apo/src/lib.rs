//! Inti APO Mic Studio: C ABI yang dipanggil shim COM C++ (`shim/`).
//!
//! Logika di crate ini portabel dan diuji di Linux. Integrasi dengan
//! `audiodg.exe` lewat shim C++ **belum diuji di Windows**.
//!
//! Isi:
//! - [`clsid`]: CLSID terpisah untuk debug dan rilis;
//! - [`init_guard`]: penanda inisialisasi (bypass setelah crash berulang);
//! - [`ffi`]: fungsi `extern "C"` dengan `catch_unwind` dan fail-open.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod clsid;
pub mod ffi;
pub mod init_guard;

pub use ffi::MsApo;
