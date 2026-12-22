//! Catatan pemasangan `install.json` di folder data. Ditulis pemasang
//! (`micstudio-app`), dibaca pelepas, health check, dan APO.
//!
//! APO memakainya untuk memastikan ia hanya memproses audio di mic yang
//! dipilih pengguna: pengguna biasa bisa menulis FxProperties endpoint mana pun
//! (riset Fase 4), sehingga CLSID kita bisa muncul di endpoint lain.

use serde::{Deserialize, Serialize};

pub const INSTALL_STATE_FILE: &str = "install.json";
pub const INSTALL_FORMAT: &str = "micstudio-install";
/// Versi 4 (D62): daftar mic pilihan pengguna. Versi 3 (rilis v0.1.0, satu
/// endpoint) tetap dibaca; versi 1 dan 2 hanya dipakai di VM uji dan ditolak.
pub const INSTALL_VERSION: u32 = 4;
const INSTALL_VERSION_SINGLE: u32 = 3;
/// Batas ukuran berkas saat dibaca.
pub const MAX_INSTALL_STATE_BYTES: usize = 4096;
/// Jumlah mic maksimum yang bisa dipasangi.
pub const MAX_ENDPOINTS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledEndpoint {
    /// Id endpoint MMDevice, mis. `{0.0.1.00000000}.{guid}`.
    pub id: String,
    /// Nilai mode EFX belum ada sebelum pemasangan dan dibuat oleh pemasang;
    /// pelepas hanya menghapusnya bila `true`.
    pub created_modes: bool,
}

/// Catatan pemasangan: mic yang dipilih pengguna dan CLSID yang dipakai.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallState {
    pub clsid: String,
    /// Satu sampai [`MAX_ENDPOINTS`] endpoint, tanpa duplikat.
    pub endpoints: Vec<InstalledEndpoint>,
}

#[derive(Deserialize)]
struct Header {
    format: String,
    version: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileV3 {
    #[serde(rename = "format")]
    _format: String,
    #[serde(rename = "version")]
    _version: u32,
    endpoint_id: String,
    clsid: String,
    created_modes: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileV4 {
    format: String,
    version: u32,
    clsid: String,
    endpoints: Vec<InstalledEndpoint>,
}

impl InstallState {
    /// Parser ketat: format, versi, jumlah dan panjang id, dan CLSID harus
    /// milik kita.
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() > MAX_INSTALL_STATE_BYTES {
            return None;
        }
        let h: Header = serde_json::from_slice(b).ok()?;
        if h.format != INSTALL_FORMAT {
            return None;
        }
        let s = match h.version {
            INSTALL_VERSION_SINGLE => {
                let f: FileV3 = serde_json::from_slice(b).ok()?;
                Self {
                    clsid: f.clsid,
                    endpoints: vec![InstalledEndpoint {
                        id: f.endpoint_id,
                        created_modes: f.created_modes,
                    }],
                }
            }
            INSTALL_VERSION => {
                let f: FileV4 = serde_json::from_slice(b).ok()?;
                Self {
                    clsid: f.clsid,
                    endpoints: f.endpoints,
                }
            }
            _ => return None,
        };
        s.is_valid().then_some(s)
    }

    fn is_valid(&self) -> bool {
        (self.clsid == crate::clsid::CLSID_RELEASE || self.clsid == crate::clsid::CLSID_DEBUG)
            && (1..=MAX_ENDPOINTS).contains(&self.endpoints.len())
            && self.endpoints.iter().enumerate().all(|(i, e)| {
                !e.id.is_empty()
                    && e.id.len() <= 256
                    && !e.id.chars().any(char::is_control)
                    && !self.endpoints[..i]
                        .iter()
                        .any(|o| o.id.eq_ignore_ascii_case(&e.id))
            })
    }

    /// Isi `install.json` (versi 4). `None` bila tidak bisa dibaca kembali
    /// oleh [`Self::parse`]: catatan seperti itu tidak boleh ditulis.
    pub fn to_json(&self) -> Option<Vec<u8>> {
        let b = serde_json::to_vec_pretty(&FileV4 {
            format: INSTALL_FORMAT.into(),
            version: INSTALL_VERSION,
            clsid: self.clsid.clone(),
            endpoints: self.endpoints.clone(),
        })
        .ok()?;
        (Self::parse(&b).as_ref() == Some(self)).then_some(b)
    }

    pub fn endpoint(&self, id: &str) -> Option<&InstalledEndpoint> {
        self.endpoints
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(id))
    }

    /// Apakah `endpoint_id` (dari `IMMDevice::GetId`) termasuk mic yang
    /// dipasangi, untuk CLSID profil pustaka ini.
    pub fn allows(&self, endpoint_id: &str) -> bool {
        self.clsid == crate::clsid::current() && self.endpoint(endpoint_id).is_some()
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

    fn many(ids: &[&str]) -> InstallState {
        InstallState {
            clsid: crate::clsid::current().into(),
            endpoints: ids
                .iter()
                .map(|id| InstalledEndpoint {
                    id: (*id).into(),
                    created_modes: false,
                })
                .collect(),
        }
    }

    #[test]
    fn several_endpoints_roundtrip_and_all_are_allowed() {
        let s = many(&["{0.0.1.00000000}.{a}", "{0.0.1.00000000}.{b}"]);
        let b = s.to_json().unwrap();
        let back = InstallState::parse(&b).unwrap();
        assert_eq!(back, s);
        assert!(back.allows("{0.0.1.00000000}.{A}") && back.allows("{0.0.1.00000000}.{b}"));
        assert!(!back.allows("{0.0.1.00000000}.{c}"));
    }

    #[test]
    fn endpoint_list_is_bounded_and_unique() {
        assert!(many(&[]).to_json().is_none());
        assert!(many(&["{x}", "{X}"]).to_json().is_none(), "duplikat");
        assert!(many(&["a\nb"]).to_json().is_none());
        let ids: Vec<String> = (0..=MAX_ENDPOINTS).map(|i| format!("ep{i}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        assert!(many(&refs).to_json().is_none());
        assert!(many(&refs[1..]).to_json().is_some());
        // Bentuk versi 3 dengan nomor versi 4, dan sebaliknya, ditolak.
        assert!(
            InstallState::parse(ok().replace("\"version\":3", "\"version\":4").as_bytes())
                .is_none()
        );
    }
}
