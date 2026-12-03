//! Pengaturan aplikasi dan berkas konfigurasi aktif yang dibaca APO.
//!
//! Berkas konfigurasi aktif (`active.json` di ProgramData) adalah sumber
//! kebenaran APO saat boot. Fungsi [`decide_active`] menerjemahkan isinya ke
//! keputusan: pakai efek, atau lewati audio apa adanya (fail-open) bila
//! berkas hilang/rusak.

use dsp_core::{ChainParams, NsProfile};
use serde::{Deserialize, Serialize};

use crate::builtin::BUILTIN_IDS;
use crate::error::{Error, Result};
use crate::schema::{from_text, parse_envelope, Preset};

pub const SETTINGS_FORMAT: &str = "micstudio-settings";
pub const SETTINGS_VERSION: u32 = 1;
pub const ACTIVE_FORMAT: &str = "micstudio-active";
pub const ACTIVE_VERSION: u32 = 1;
pub const MAX_SETTINGS_BYTES: usize = 16 * 1024;
pub const MAX_ACTIVE_BYTES: usize = 80 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    #[default]
    Hemat,
    Kualitas,
}

impl From<Profile> for NsProfile {
    fn from(p: Profile) -> Self {
        match p {
            Profile::Hemat => NsProfile::Hemat,
            Profile::Kualitas => NsProfile::Kualitas,
        }
    }
}

/// Pengaturan aplikasi pengendali.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSettings {
    pub format: String,
    pub version: u32,
    /// Id preset aktif (bawaan atau `user-N`).
    pub active_preset: String,
    /// Saklar Efek Aktif/Mati. Default mati (pemasangan pertama = bypass).
    #[serde(default)]
    pub effects_enabled: bool,
    #[serde(default)]
    pub profile: Profile,
    #[serde(default = "yes")]
    pub autostart: bool,
    /// Jeda autostart (detik) agar tidak membebani boot.
    #[serde(default = "default_delay")]
    pub autostart_delay_s: u32,
    #[serde(default = "yes")]
    pub auto_backup: bool,
    /// Tombol pintas global (mis. "Ctrl+Alt+B"). Belum diputuskan
    /// (DECISIONS.md), default tidak ada.
    #[serde(default)]
    pub hotkey: Option<String>,
    /// Gain mic Windows terakhir (skalar 0..1) untuk diterapkan ulang.
    #[serde(default)]
    pub last_mic_gain: Option<f32>,
}

fn yes() -> bool {
    true
}

fn default_delay() -> u32 {
    12
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            format: SETTINGS_FORMAT.into(),
            version: SETTINGS_VERSION,
            active_preset: "flat".into(),
            effects_enabled: false,
            profile: Profile::Hemat,
            autostart: true,
            autostart_delay_s: default_delay(),
            auto_backup: true,
            hotkey: None,
            last_mic_gain: None,
        }
    }
}

/// Id preset sah: salah satu id bawaan atau `user-<1..12 digit>`.
pub fn is_valid_preset_id(id: &str) -> bool {
    if BUILTIN_IDS.contains(&id) {
        return true;
    }
    match id.strip_prefix("user-") {
        Some(d) => !d.is_empty() && d.len() <= 12 && d.bytes().all(|b| b.is_ascii_digit()),
        None => false,
    }
}

/// Format tombol pintas: 1-3 pengubah (Ctrl/Alt/Shift/Win) lalu satu tombol
/// A-Z, 0-9, atau F1-F24, dipisah `+`.
pub fn is_valid_hotkey(s: &str) -> bool {
    if s.len() > 32 {
        return false;
    }
    let parts: Vec<&str> = s.split('+').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return false;
    }
    let (key, mods) = parts.split_last().expect("minimal dua bagian");
    let mut seen = Vec::new();
    for m in mods {
        if !["Ctrl", "Alt", "Shift", "Win"].contains(m) || seen.contains(m) {
            return false;
        }
        seen.push(*m);
    }
    let k = key.as_bytes();
    match k {
        [c] => c.is_ascii_uppercase() || c.is_ascii_digit(),
        [b'F', rest @ ..] if !rest.is_empty() && rest.len() <= 2 => std::str::from_utf8(rest)
            .ok()
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n) && !rest.starts_with(b"0")),
        _ => false,
    }
}

impl AppSettings {
    pub fn validate(&self) -> Result<()> {
        if self.format != SETTINGS_FORMAT {
            return Err(Error::WrongFormat(self.format.chars().take(40).collect()));
        }
        if self.version != SETTINGS_VERSION {
            return Err(Error::UnsupportedVersion(self.version));
        }
        if !is_valid_preset_id(&self.active_preset) {
            return Err(Error::invalid("active_preset", "invalid id"));
        }
        if self.autostart_delay_s > 120 {
            return Err(Error::invalid("autostart_delay_s", "maximum 120 seconds"));
        }
        if let Some(h) = &self.hotkey {
            if !is_valid_hotkey(h) {
                return Err(Error::invalid("hotkey", "invalid format"));
            }
        }
        if let Some(g) = self.last_mic_gain {
            if !(g.is_finite() && (0.0..=1.0).contains(&g)) {
                return Err(Error::invalid("last_mic_gain", "must be 0..1"));
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<Vec<u8>> {
        self.validate()?;
        serde_json::to_vec_pretty(self).map_err(|e| Error::Syntax(e.to_string()))
    }
}

pub fn parse_settings(bytes: &[u8]) -> Result<AppSettings> {
    let text = parse_envelope(bytes, SETTINGS_FORMAT, SETTINGS_VERSION, MAX_SETTINGS_BYTES)?;
    let s: AppSettings = from_text(text)?;
    s.validate()?;
    Ok(s)
}

/// Konfigurasi aktif untuk APO: preset lengkap (bukan id) agar APO tidak
/// bergantung pada pustaka preset atau aplikasi pengendali.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveConfig {
    pub format: String,
    pub version: u32,
    pub effects_enabled: bool,
    #[serde(default)]
    pub profile: Profile,
    pub preset: Preset,
}

impl ActiveConfig {
    pub fn new(preset: Preset, effects_enabled: bool, profile: Profile) -> Self {
        Self {
            format: ACTIVE_FORMAT.into(),
            version: ACTIVE_VERSION,
            effects_enabled,
            profile,
            preset,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.format != ACTIVE_FORMAT {
            return Err(Error::WrongFormat(self.format.chars().take(40).collect()));
        }
        if self.version != ACTIVE_VERSION {
            return Err(Error::UnsupportedVersion(self.version));
        }
        self.preset.validate()
    }

    pub fn to_json(&self) -> Result<Vec<u8>> {
        self.validate()?;
        serde_json::to_vec_pretty(self).map_err(|e| Error::Syntax(e.to_string()))
    }
}

pub fn parse_active(bytes: &[u8]) -> Result<ActiveConfig> {
    let text = parse_envelope(bytes, ACTIVE_FORMAT, ACTIVE_VERSION, MAX_ACTIVE_BYTES)?;
    let a: ActiveConfig = from_text(text)?;
    a.validate()?;
    Ok(a)
}

/// Keputusan APO setelah membaca konfigurasi aktif.
#[allow(clippy::large_enum_variant)] // dibuat sekali saat init, bukan di jalur audio
#[derive(Debug, Clone, PartialEq)]
pub enum ActiveDecision {
    /// Lewati audio apa adanya. Alasan untuk diagnostik (tanpa audio).
    Bypass(String),
    Apply {
        params: ChainParams,
        effects_enabled: bool,
        profile: NsProfile,
    },
}

/// Fail-open: `None` (berkas tidak ada) atau isi rusak -> `Bypass`.
pub fn decide_active(bytes: Option<&[u8]>) -> ActiveDecision {
    let Some(b) = bytes else {
        return ActiveDecision::Bypass("active configuration missing".into());
    };
    match parse_active(b) {
        Ok(a) => ActiveDecision::Apply {
            params: a.preset.to_chain_params(),
            effects_enabled: a.effects_enabled,
            profile: a.profile.into(),
        },
        Err(e) => ActiveDecision::Bypass(format!("active configuration damaged: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_defaults() {
        let s = AppSettings::default();
        assert!(!s.effects_enabled, "pemasangan pertama harus bypass");
        let b = s.to_json().unwrap();
        assert_eq!(parse_settings(&b).unwrap(), s);
        let min = br#"{"format":"micstudio-settings","version":1,"active_preset":"warm"}"#;
        let p = parse_settings(min).unwrap();
        assert!(p.autostart && p.auto_backup && !p.effects_enabled);
    }

    #[test]
    fn settings_reject_bad_values() {
        let mut s = AppSettings::default();
        s.active_preset = "../../evil".into();
        assert!(s.validate().is_err());
        let mut s = AppSettings::default();
        s.hotkey = Some("Ctrl+Ctrl+B".into());
        assert!(s.validate().is_err());
        let mut s = AppSettings::default();
        s.last_mic_gain = Some(1.5);
        assert!(s.validate().is_err());
        let mut s = AppSettings::default();
        s.autostart_delay_s = 10_000;
        assert!(s.validate().is_err());
    }

    #[test]
    fn hotkeys() {
        for ok in ["Ctrl+Alt+B", "Win+F12", "Ctrl+Shift+Alt+9", "Alt+F1"] {
            assert!(is_valid_hotkey(ok), "{ok}");
        }
        for bad in [
            "B",
            "Ctrl+",
            "Ctrl+b",
            "Ctrl+F0",
            "Ctrl+F25",
            "Ctrl+F01",
            "Hyper+B",
            "Ctrl+Alt+Shift+Win+B",
            "",
        ] {
            assert!(!is_valid_hotkey(bad), "{bad}");
        }
    }

    #[test]
    fn preset_ids() {
        assert!(is_valid_preset_id("voice-boost"));
        assert!(is_valid_preset_id("user-12"));
        for bad in [
            "user-",
            "user-1a",
            "User-1",
            "../x",
            "user-1234567890123",
            "",
        ] {
            assert!(!is_valid_preset_id(bad), "{bad}");
        }
    }

    #[test]
    fn active_failopen() {
        assert!(matches!(decide_active(None), ActiveDecision::Bypass(_)));
        assert!(matches!(
            decide_active(Some(b"{rusak")),
            ActiveDecision::Bypass(_)
        ));
        assert!(matches!(
            decide_active(Some(b"")),
            ActiveDecision::Bypass(_)
        ));
        let p = crate::builtin::builtin("voice-boost").unwrap().preset;
        let a = ActiveConfig::new(p.clone(), true, Profile::Hemat);
        let bytes = a.to_json().unwrap();
        match decide_active(Some(&bytes)) {
            ActiveDecision::Apply {
                params,
                effects_enabled,
                ..
            } => {
                assert!(effects_enabled);
                assert_eq!(params, p.to_chain_params());
            }
            other => panic!("{other:?}"),
        }
        // Terpotong di tengah -> bypass.
        assert!(matches!(
            decide_active(Some(&bytes[..bytes.len() / 2])),
            ActiveDecision::Bypass(_)
        ));
    }
}
