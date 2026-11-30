//! [`Platform`] sungguhan: MMDevice API + registry HKLM. BELUM DIUJI DI WINDOWS.
//!
//! Lokasi:
//! - FxProperties endpoint:
//!   `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{guid}\FxProperties`
//! - Server COM: `HKLM\SOFTWARE\Classes\CLSID\{clsid}\InprocServer32`
//!
//! TODO(windows): pastikan Administrators boleh menulis FxProperties tanpa
//! mengambil alih kepemilikan key (kita TIDAK akan mengubah kepemilikan/ACL
//! key sistem). Bila ditolak, laporkan ke pengguna; jangan cari jalan pintas.
//! TODO(windows): APO juga perlu terdaftar di
//! `HKLM\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{clsid}` (biasanya
//! lewat RegisterAPO di DllRegisterServer). Tentukan nilainya dari contoh SwapAPO.
//! TODO(windows): perubahan FxProperties baru terbaca setelah layanan
//! Audiosrv memuat ulang endpoint (cabut-pasang perangkat atau restart layanan).
//! https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects

use std::io;
use std::path::Path;

use backup::items::RegistryValue;
use windows::core::PWSTR;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCapture, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_SZ};

use super::{com_init, reg};
use crate::install::{Endpoint, Platform, MANAGED_FX_VALUES};

const MMDEVICES_CAPTURE: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture";

fn com_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// Ambil `{guid}` dari id endpoint `{0.0.1.00000000}.{guid}`; ditolak bila
/// bentuknya lain (mencegah path registry disisipi).
pub fn endpoint_guid(id: &str) -> Option<&str> {
    let g = id.strip_prefix("{0.0.1.00000000}.")?;
    let ok = g.len() == 38
        && g.starts_with('{')
        && g.ends_with('}')
        && g[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    ok.then_some(g)
}

fn is_clsid(s: &str) -> bool {
    s == micstudio_apo::clsid::CLSID_RELEASE || s == micstudio_apo::clsid::CLSID_DEBUG
}

fn fx_path(id: &str) -> io::Result<String> {
    let g = endpoint_guid(id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "id endpoint tidak sah"))?;
    Ok(format!(r"{MMDEVICES_CAPTURE}\{g}\FxProperties"))
}

fn pwstr_to_string(p: PWSTR) -> String {
    // SAFETY: PWSTR dari API COM, berakhiran nol; dibebaskan setelah disalin.
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

pub struct WinPlatform {
    enumerator: IMMDeviceEnumerator,
}

impl WinPlatform {
    pub fn new() -> io::Result<Self> {
        com_init().map_err(com_err)?;
        // SAFETY: CLSID/IID resmi MMDevice API.
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(com_err)?;
        Ok(Self { enumerator })
    }

    pub fn enumerator(&self) -> &IMMDeviceEnumerator {
        &self.enumerator
    }
}

impl Platform for WinPlatform {
    fn capture_endpoints(&self) -> io::Result<Vec<Endpoint>> {
        let mut out = Vec::new();
        // SAFETY: pemanggilan COM standar; semua objek dilepas oleh Drop.
        unsafe {
            let col = self
                .enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                .map_err(com_err)?;
            let n = col.GetCount().map_err(com_err)?.min(64);
            for i in 0..n {
                let dev = col.Item(i).map_err(com_err)?;
                let id = pwstr_to_string(dev.GetId().map_err(com_err)?);
                let store = dev.OpenPropertyStore(STGM_READ).map_err(com_err)?;
                let pv = store.GetValue(&PKEY_Device_FriendlyName).map_err(com_err)?;
                let name = PropVariantToStringAlloc(&pv)
                    .map(pwstr_to_string)
                    .unwrap_or_default();
                out.push(Endpoint {
                    id,
                    friendly_name: name,
                });
            }
        }
        Ok(out)
    }

    fn read_fx(&self, endpoint_id: &str) -> io::Result<Vec<RegistryValue>> {
        let Some(key) = reg::open(HKEY_LOCAL_MACHINE, &fx_path(endpoint_id)?, KEY_READ)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for name in MANAGED_FX_VALUES {
            if let Some((ty, bytes)) = reg::get_raw(&key, name)? {
                let (kind, data) = if ty == REG_SZ {
                    ("string", reg::decode_sz(&bytes).unwrap_or_default())
                } else {
                    // Mis. REG_MULTI_SZ efek komposit: dicatat apa adanya; pemasang
                    // menolak endpoint seperti ini, jadi tidak pernah ditulis ulang.
                    (
                        "binary_hex",
                        bytes.iter().map(|b| format!("{b:02x}")).collect(),
                    )
                };
                out.push(RegistryValue {
                    name: (*name).into(),
                    kind: kind.into(),
                    data,
                });
            }
        }
        Ok(out)
    }

    fn write_fx(
        &mut self,
        endpoint_id: &str,
        set: &[RegistryValue],
        remove: &[&str],
    ) -> io::Result<()> {
        let path = fx_path(endpoint_id)?;
        // Key FxProperties dibuat oleh Windows/driver; bila belum ada, dibuat.
        let key = reg::create(HKEY_LOCAL_MACHINE, &path, KEY_WRITE | KEY_READ)?;
        for v in set {
            if !MANAGED_FX_VALUES.contains(&v.name.as_str()) || v.kind != "string" {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "nilai tidak dikelola",
                ));
            }
            reg::set_sz(&key, &v.name, &v.data)?;
        }
        for n in remove {
            if !MANAGED_FX_VALUES.contains(n) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "nilai tidak dikelola",
                ));
            }
            reg::delete_value(&key, n)?;
        }
        Ok(())
    }

    fn com_registered(&self, clsid: &str) -> io::Result<bool> {
        if !is_clsid(clsid) {
            return Ok(false);
        }
        Ok(reg::open(
            HKEY_LOCAL_MACHINE,
            &format!(r"SOFTWARE\Classes\CLSID\{clsid}"),
            KEY_READ,
        )?
        .is_some())
    }

    fn register_com(&mut self, clsid: &str, dll: &Path) -> io::Result<()> {
        if !is_clsid(clsid) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CLSID bukan milik Mic Studio",
            ));
        }
        let dll = dll
            .to_str()
            .filter(|s| !s.contains('"'))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path DLL tidak sah"))?;
        let base = format!(r"SOFTWARE\Classes\CLSID\{clsid}");
        let k = reg::create(HKEY_LOCAL_MACHINE, &base, KEY_WRITE)?;
        reg::set_sz(&k, "", micstudio_apo::clsid::FRIENDLY_NAME)?;
        let k = reg::create(
            HKEY_LOCAL_MACHINE,
            &format!(r"{base}\InprocServer32"),
            KEY_WRITE,
        )?;
        reg::set_sz(&k, "", dll)?;
        reg::set_sz(&k, "ThreadingModel", "Both")?;
        Ok(())
    }

    fn unregister_com(&mut self, clsid: &str) -> io::Result<()> {
        // Hanya CLSID milik Mic Studio yang boleh dihapus.
        if !is_clsid(clsid) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CLSID bukan milik Mic Studio",
            ));
        }
        reg::delete_tree(
            HKEY_LOCAL_MACHINE,
            &format!(r"SOFTWARE\Classes\CLSID\{clsid}"),
        )
    }
}

/// Buka IMMDevice berdasarkan id.
pub fn device(
    enumerator: &IMMDeviceEnumerator,
    id: &str,
) -> io::Result<windows::Win32::Media::Audio::IMMDevice> {
    let w = super::wide(id);
    // SAFETY: string berakhiran nol.
    unsafe { enumerator.GetDevice(windows::core::PCWSTR(w.as_ptr())) }.map_err(com_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_guid_is_strict() {
        assert!(endpoint_guid("{0.0.1.00000000}.{12345678-1234-1234-1234-123456789abc}").is_some());
        assert!(endpoint_guid("{0.0.0.00000000}.{12345678-1234-1234-1234-123456789abc}").is_none());
        assert!(endpoint_guid(r"{0.0.1.00000000}.{..\..\..\Run}").is_none());
    }
}
