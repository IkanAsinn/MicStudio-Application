//! # dsp-core
//!
//! Inti pengolah suara Mic Studio. Dipakai bersama oleh `dsp-cli`, harness,
//! dan APO Windows.
//!
//! Rantai: gain -> high-pass -> noise suppression -> gate -> EQ -> kompresor
//! -> limiter. Rantai berjalan mono, 48 kHz, frame 10 ms; format mic lain
//! (multikanal, rate lain) disesuaikan oleh [`adapt::FormatAdapter`] (D49).
//!
//! Aturan jalur audio ([`Processor::process`]): tanpa alokasi, tanpa lock,
//! tanpa panic; NaN/Inf/denormal ditangani dan semua parameter dibatasi
//! rentangnya. Efek mulai dalam keadaan mati (suara asli).

#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

pub mod adapt;
pub mod biquad;
pub mod chain;
pub mod dynamics;
pub mod exchange;
pub mod handoff;
pub mod meter;
pub mod ns;
pub mod params;
pub mod resample;
pub mod util;

pub use adapt::{format_supported, FormatAdapter};
pub use chain::{CompiledParams, InitError, Processor};
pub use meter::{MeterSnapshot, Meters};
pub use ns::{NoiseSuppressor, NsProfile};
pub use params::{BandKind, BandParams, ChainParams, MAX_EQ_BANDS};

/// Sample rate rantai. Mic dengan rate atau jumlah kanal lain diproses lewat
/// [`FormatAdapter`] (D49).
pub const SAMPLE_RATE: u32 = 48_000;
/// Ukuran frame 10 ms pada 48 kHz.
pub const FRAME_SIZE: usize = 480;
