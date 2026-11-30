//! # preset
//!
//! Skema preset Mic Studio (JSON berversi), parser ketat, 9 preset bawaan,
//! pustaka preset pengguna, pengaturan aplikasi, dan berkas konfigurasi
//! aktif untuk APO. Berkas di sini hanya data: tidak ada yang dieksekusi.

#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

pub mod builtin;
pub mod error;
pub mod fsio;
pub mod library;
pub mod schema;
pub mod settings;

pub use builtin::{builtin, builtin_presets, BuiltinPreset, BUILTIN_IDS};
pub use error::{Error, Result};
pub use library::{AbCompare, PresetLibrary};
pub use schema::{parse_preset, Band, BandType, Preset};
pub use settings::{
    decide_active, parse_active, parse_settings, ActiveConfig, ActiveDecision, AppSettings, Profile,
};
