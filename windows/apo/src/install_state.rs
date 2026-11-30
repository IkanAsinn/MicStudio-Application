//! Catatan pemasangan `install.json` di folder data. Ditulis pemasang
//! (`micstudio-app`), dibaca pelepas, health check, dan APO.
//!
//! APO memakainya untuk memastikan ia hanya memproses audio di endpoint yang
//! dipasangi: pengguna biasa bisa menulis FxProperties endpoint mana pun
//! (riset Fase 4), sehingga CLSID kita bisa muncul di endpoint lain.

use serde::{Deserialize, Serialize};

pub const INSTALL_STATE_FILE: &str = "install.json";
pub const INSTALL_FORMAT: &str = "micstudio-install";
/// Versi 3: EFX (`,7`) dan `created_modes` (D35). Versi 1 (EFX tanpa
/// daftar mode) dan 2 (SFX) hanya dipakai di VM uji dan ditolak.
pub const INSTALL_VERSION: u32 = 3;
/// Batas ukuran berkas saat dibaca.
pub const MAX_INSTALL_STATE_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallState {
    pub format: String,
    pub version: u32,
    /// Id endpoint MMDevice, mis. `{0.0.1.00000000}.{guid}`.
    pub endpoint_id: String,
    pub clsid: String,
    /// Nilai mode EFX belum ada sebelum pemasangan dan dibuat oleh pemasang;
    /// pelepas hanya menghapusnya bila `true`.
    pub created_modes: bool,
}

impl InstallState {
    /// Parser ketat: format, versi, panjang id, dan CLSID harus milik kita.
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() > MAX_INSTALL_STATE_BYTES {
            return None;
        }
        let s: Self = serde_json::from_slice(b).ok()?;
        (s.format == INSTALL_FORMAT
            && s.version == INSTALL_VERSION
            && !s.endpoint_id.is_empty()
            && s.endpoint_id.len() <= 256
            && !s.endpoint_id.chars().any(char::is_control)
            && (s.clsid == crate::clsid::CLSID_RELEASE || s.clsid == crate::clsid::CLSID_DEBUG))
            .then_some(s)
    }

    /// Apakah `endpoint_id` (dari `IMMDevice::GetId`) adalah endpoint yang
    /// dipasangi, untuk CLSID profil pustaka ini.
    pub fn allows(&self, endpoint_id: &str) -> bool {
        self.clsid == crate::clsid::current() && self.endpoint_id.eq_ignore_ascii_case(endpoint_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> String {
        format!(
            r#"{{"format":"micstudio-install","version":3,"endpoint_id":"{{0.0.1.00000000}}.{{a}}","clsid":"{}","created_modes":true}}"#,
            crate::clsid::current()
        )
    }

    #[test]
    fn parser_is_strict() {
        assert!(InstallState::parse(b"{}").is_none());
        assert!(InstallState::parse(ok().as_bytes()).is_some());
        let bad = ok().replace(
            crate::clsid::current(),
            "{00000000-0000-0000-0000-000000000000}",
        );
        assert!(InstallState::parse(bad.as_bytes()).is_none());
        // Versi lama (1, 2) dan field yang hilang ditolak.
        assert!(
            InstallState::parse(ok().replace("\"version\":3", "\"version\":2").as_bytes())
                .is_none()
        );
        assert!(
            InstallState::parse(ok().replace(",\"created_modes\":true", "").as_bytes()).is_none()
        );
        let big = vec![b' '; MAX_INSTALL_STATE_BYTES + 1];
        assert!(InstallState::parse(&big).is_none());
    }

    #[test]
    fn allows_only_recorded_endpoint() {
        let s = InstallState::parse(ok().as_bytes()).unwrap();
        assert!(s.allows("{0.0.1.00000000}.{a}"));
        assert!(s.allows("{0.0.1.00000000}.{A}"));
        assert!(!s.allows("{0.0.0.00000000}.{a}"));
        assert!(!s.allows(""));
    }
}
