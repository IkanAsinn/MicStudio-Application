//! # dsp-core
//!
//! Inti pengolah suara Mic Studio. Dipakai bersama oleh `dsp-cli`, harness,
//! dan APO Windows.
//!
//! Rantai: gain -> high-pass -> noise suppression -> gate -> EQ -> kompresor
//! -> limiter. Format target: mono, 48 kHz, frame 10 ms (sample rate lain
//! 8-192 kHz didukung tanpa noise suppression).
//!
//! Aturan jalur audio ([`Processor::process`]): tanpa alokasi, tanpa lock,
//! tanpa panic; NaN/Inf/denormal ditangani dan semua parameter dibatasi
//! rentangnya. Efek mulai dalam keadaan mati (suara asli).

#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

pub mod biquad;
pub mod chain;
pub mod dynamics;
pub mod exchange;
pub mod meter;
pub mod ns;
pub mod params;
pub mod util;

pub use chain::{CompiledParams, InitError, Processor};
pub use meter::{MeterSnapshot, Meters};
pub use ns::{NoiseSuppressor, NsProfile};
pub use params::{BandKind, BandParams, ChainParams, MAX_EQ_BANDS};

/// Sample rate utama (Cloud 3 USB).
pub const SAMPLE_RATE: u32 = 48_000;
/// Ukuran frame 10 ms pada 48 kHz.
pub const FRAME_SIZE: usize = 480;
