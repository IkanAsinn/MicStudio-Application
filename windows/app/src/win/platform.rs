//! [`Platform`] sungguhan: MMDevice API + registry HKLM. BELUM DIUJI DI WINDOWS.
//!
//! Lokasi:
//! - FxProperties endpoint:
//!   `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\{Capture|Render}\{guid}\FxProperties`
//! - Server COM: `HKLM\SOFTWARE\Classes\CLSID\{clsid}\InprocServer32`
//! - Registrasi APO: `HKLM\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{clsid}`.
//!   Nilainya meniru yang ditulis Equalizer APO 1.4.2 (riset Fase 4,
//!   `docs/research/fase4/equalizer-apo-vm.md`), kecuali `Flags` yang harus
//!   sama dengan `sm_RegProperties` di shim C++.
//!
//! Izin `FxProperties` (riset Fase 4, `docs/research/fase4/equalizer-apo-vm.md`):
//! pemiliknya SYSTEM, Administrators hanya punya `SetValue` + `ReadKey`
//! (tanpa `CreateSubKey`). Karena itu key dibuka dengan
//! `KEY_QUERY_VALUE | KEY_SET_VALUE` dan **tidak pernah dibuat**; kepemilikan
//! dan ACL key sistem tidak pernah diubah.
//! TODO(windows): perubahan FxProperties baru terbaca setelah layanan
//! Audiosrv memuat ulang endpoint (cabut-pasang perangkat atau restart layanan).
//! https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects

use std::io;
use std::path::Path;

use backup::items::RegistryValue;
use windows::core::PWSTR;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eAll, eCapture, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE,
    DEVICE_STATEMASK_ALL, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_DWORD,
    REG_MULTI_SZ, REG_SZ,
};

use super::{com_init, reg};
use crate::install::{Endpoint, Platform, READ_FX_VALUES, WRITABLE_FX_VALUES};

const MMDEVICES_AUDIO: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio";
/// `PKEY_AudioEndpoint_Disable_SysFx` (mmdeviceapi.h) di FxProperties: DWORD 1
/// berarti efek sistem ("Audio enhancements") dimatikan untuk endpoint ini.
/// https://learn.microsoft.com/windows/win32/coreaudio/pkey-audioendpoint-disable-sysfx
const DISABLE_SYSFX: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
const APO_REGISTRY: &str = r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects";

/// IID `IAudioProcessingObject`; sama dengan `APOInterface0` milik Equalizer
/// APO dan APO bawaan Windows.
const IID_AUDIO_PROCESSING_OBJECT: &str = "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}";

/// `APO_FLAG_INPLACE | SAMPLESPERFRAME_MUST_MATCH | FRAMESPERSECOND_MUST_MATCH
/// | BITSPERSAMPLE_MUST_MATCH` = 0xF. Harus sama dengan `sm_RegProperties` di
/// `windows/apo/shim/MicStudioApo.cpp`. Equalizer APO memakai 0xD (tanpa
/// SAMPLESPERFRAME) karena bisa mengubah jumlah kanal; MicStudio tidak.
const APO_FLAGS: u32 = 0xF;

/// Nilai DWORD entri `AudioProcessingObjects` (urutan sama dengan Equalizer APO).
const APO_DWORDS: [(&str, u32); 9] = [
    ("MajorVersion", 1),
    ("MinorVersion", 0),
    ("Flags", APO_FLAGS),
    ("MinInputConnections", 1),
    ("MaxInputConnections", 1),
    ("MinOutputConnections", 1),
    ("MaxOutputConnections", 1),
    ("MaxInstances", u32::MAX),
    ("NumAPOInterfaces", 1),
];

/// Nama, hak cipta, dan antarmuka untuk entri `AudioProcessingObjects`.
/// Hak cipta sama dengan teks di shim C++.
fn apo_strings() -> [(&'static str, &'static str); 3] {
    [
        ("FriendlyName", micstudio_apo::clsid::FRIENDLY_NAME),
        ("Copyright", "Hak cipta pemilik repo"),
        ("APOInterface0", IID_AUDIO_PROCESSING_OBJECT),
    ]
}

fn com_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// Pisahkan id endpoint `{0.0.1.00000000}.{guid}` (capture) atau
/// `{0.0.0.00000000}.{guid}` (render) menjadi (subkey alur, `{guid}`). Bentuk
/// lain ditolak (mencegah path registry disisipi).
pub fn endpoint_guid(id: &str) -> Option<(&'static str, &str)> {
    let (flow, g) = if let Some(g) = id.strip_prefix("{0.0.1.00000000}.") {
        ("Capture", g)
    } else {
        ("Render", id.strip_prefix("{0.0.0.00000000}.")?)
    };
    let ok = g.len() == 38
        && g.starts_with('{')
        && g.ends_with('}')
        && g[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    ok.then_some((flow, g))
}

fn is_clsid(s: &str) -> bool {
    s == micstudio_apo::clsid::CLSID_RELEASE || s == micstudio_apo::clsid::CLSID_DEBUG
}

fn fx_path(id: &str) -> io::Result<String> {
    let (flow, g) = endpoint_guid(id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid endpoint id"))?;
    Ok(format!(r"{MMDEVICES_AUDIO}\{flow}\{g}\FxProperties"))
}

/// REG_MULTI_SZ -> entri dipisah `;`. `None` bila tidak bisa diwakili
/// (entri kosong di tengah, atau mengandung `;`/karakter kontrol).
fn decode_multi_sz(bytes: &[u8]) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let w: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let mut entries = Vec::new();
    for part in w.split(|&c| c == 0) {
        if part.is_empty() {
            break;
        }
        let e = String::from_utf16(part).ok()?;
        if e.contains(';') || e.chars().any(char::is_control) {
            return None;
        }
        entries.push(e);
    }
    Some(entries.join(";"))
}

/// Entri dipisah `;` -> byte REG_MULTI_SZ (UTF-16LE, diakhiri dua nol).
fn encode_multi_sz(data: &str) -> Vec<u8> {
    let mut w: Vec<u16> = Vec::new();
    for e in data.split(';') {
        w.extend(e.encode_utf16());
        w.push(0);
    }
    w.push(0);
    w.iter().flat_map(|c| c.to_le_bytes()).collect()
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
                out.push(Endpoint {
                    id,
                    friendly_name: friendly_name(&dev)?,
                });
            }
        }
        Ok(out)
    }

    /// Format perangkat dari `PKEY_AudioEngine_DeviceFormat` (WAVEFORMATEX
    /// dalam VT_BLOB). Terbukti di VM 2026-12-03: cocok dengan registry untuk
    /// mono 48/44,1/96 kHz dan stereo 44,1 kHz, dan mengikuti perubahan format.
    fn capture_format(&self, endpoint_id: &str) -> io::Result<Option<(u32, u32)>> {
        use windows::Win32::Media::Audio::PKEY_AudioEngine_DeviceFormat;
        use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
        use windows::Win32::System::Variant::VT_BLOB;
        let dev = device(&self.enumerator, endpoint_id)?;
        // SAFETY: pemanggilan COM standar; PROPVARIANT dibersihkan sebelum
        // keluar, blob hanya dibaca sebatas `cbSize`.
        unsafe {
            let store = dev.OpenPropertyStore(STGM_READ).map_err(com_err)?;
            let mut pv = store
                .GetValue(&PKEY_AudioEngine_DeviceFormat)
                .map_err(com_err)?;
            let inner = &pv.Anonymous.Anonymous;
            let mut out = None;
            if inner.vt == VT_BLOB {
                let b = inner.Anonymous.blob;
                if !b.pBlobData.is_null() && b.cbSize >= 16 {
                    let d = std::slice::from_raw_parts(b.pBlobData, b.cbSize as usize);
                    // WAVEFORMATEX: nChannels di byte 2, nSamplesPerSec di byte 4.
                    let ch = u16::from_le_bytes([d[2], d[3]]);
                    let rate = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
                    out = Some((rate, u32::from(ch)));
                }
            }
            let _ = PropVariantClear(&mut pv);
            Ok(out)
        }
    }

    /// Belum diuji di Windows.
    fn default_capture_endpoint(&self) -> io::Result<Option<String>> {
        // HRESULT_FROM_WIN32(ERROR_NOT_FOUND): tidak ada mic aktif.
        const E_NOTFOUND: windows::core::HRESULT = windows::core::HRESULT(0x8007_0490_u32 as i32);
        // SAFETY: pemanggilan COM standar; objek dilepas oleh Drop.
        unsafe {
            match self.enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) {
                Ok(dev) => Ok(Some(pwstr_to_string(dev.GetId().map_err(com_err)?))),
                Err(e) if e.code() == E_NOTFOUND => Ok(None),
                Err(e) => Err(com_err(e)),
            }
        }
    }

    /// Belum diuji di Windows. Property store endpoint tetap terbaca saat
    /// perangkat dicabut.
    fn endpoint_name(&self, endpoint_id: &str) -> io::Result<Option<String>> {
        let name = friendly_name(&device(&self.enumerator, endpoint_id)?)?;
        Ok((!name.is_empty()).then_some(name))
    }

    /// Belum diuji di Windows: apakah pilihan Off di Settings Windows 11
    /// menulis nilai ini belum dibuktikan. Nilai tidak ada atau berbentuk
    /// lain dianggap "tidak dimatikan".
    fn enhancements_off(&self, endpoint_id: &str) -> io::Result<bool> {
        let Some(key) = reg::open(HKEY_LOCAL_MACHINE, &fx_path(endpoint_id)?, KEY_READ)? else {
            return Ok(false);
        };
        Ok(reg::get_raw(&key, DISABLE_SYSFX)?
            .is_some_and(|(ty, b)| ty == REG_DWORD && b == 1u32.to_le_bytes()))
    }

    fn all_endpoint_ids(&self) -> io::Result<Vec<String>> {
        let mut out = Vec::new();
        // SAFETY: pemanggilan COM standar; semua objek dilepas oleh Drop.
        unsafe {
            let col = self
                .enumerator
                .EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))
                .map_err(com_err)?;
            let n = col.GetCount().map_err(com_err)?.min(1024);
            for i in 0..n {
                let dev = col.Item(i).map_err(com_err)?;
                out.push(pwstr_to_string(dev.GetId().map_err(com_err)?));
            }
        }
        Ok(out)
    }

    fn read_fx(&self, endpoint_id: &str) -> io::Result<Vec<RegistryValue>> {
        let Some(key) = reg::open(HKEY_LOCAL_MACHINE, &fx_path(endpoint_id)?, KEY_READ)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for name in READ_FX_VALUES {
            if let Some((ty, bytes)) = reg::get_raw(&key, name)? {
                let hex = || bytes.iter().map(|b| format!("{b:02x}")).collect();
                let (kind, data) = if ty == REG_SZ {
                    match reg::decode_sz(&bytes) {
                        Some(d) => ("string", d),
                        None => ("binary_hex", hex()),
                    }
                } else if ty == REG_MULTI_SZ {
                    match decode_multi_sz(&bytes) {
                        Some(d) => ("multi_sz", d),
                        None => ("binary_hex", hex()),
                    }
                } else {
                    // Bentuk lain (mis. biner): dicatat apa adanya. Di slot efek
                    // ini dianggap efek pihak lain, jadi tidak pernah ditimpa.
                    ("binary_hex", hex())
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
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "value not managed by MicStudio",
            )
        };
        for v in set {
            if !WRITABLE_FX_VALUES.contains(&v.name.as_str())
                || !matches!(v.kind.as_str(), "string" | "multi_sz")
            {
                return Err(invalid());
            }
        }
        if remove.iter().any(|n| !READ_FX_VALUES.contains(n)) {
            return Err(invalid());
        }
        let path = fx_path(endpoint_id)?;
        // Key FxProperties dibuat Windows; tidak pernah dibuat di sini.
        // Administrators hanya punya SetValue + ReadKey pada key ini.
        let Some(key) = reg::open(HKEY_LOCAL_MACHINE, &path, KEY_QUERY_VALUE | KEY_SET_VALUE)?
        else {
            return if set.is_empty() {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "endpoint FxProperties key does not exist",
                ))
            };
        };
        for v in set {
            if v.kind == "multi_sz" {
                reg::set_raw(&key, &v.name, REG_MULTI_SZ, &encode_multi_sz(&v.data))?;
            } else {
                reg::set_sz(&key, &v.name, &v.data)?;
            }
        }
        for n in remove {
            if !READ_FX_VALUES.contains(n) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "value not managed by MicStudio",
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
        // Terpasang = server COM *dan* entri AudioProcessingObjects ada.
        // Bila salah satu hilang, pemasang memperbaikinya.
        let com = reg::open(
            HKEY_LOCAL_MACHINE,
            &format!(r"SOFTWARE\Classes\CLSID\{clsid}\InprocServer32"),
            KEY_READ,
        )?
        .is_some();
        let apo = reg::open(
            HKEY_LOCAL_MACHINE,
            &format!(r"{APO_REGISTRY}\{clsid}"),
            KEY_READ,
        )?
        .is_some();
        Ok(com && apo)
    }

    fn register_com(&mut self, clsid: &str, dll: &Path) -> io::Result<()> {
        if !is_clsid(clsid) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CLSID does not belong to MicStudio",
            ));
        }
        let dll = dll
            .to_str()
            .filter(|s| !s.contains('"'))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid DLL path"))?;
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
        let k = reg::create(
            HKEY_LOCAL_MACHINE,
            &format!(r"{APO_REGISTRY}\{clsid}"),
            KEY_WRITE,
        )?;
        for (n, v) in apo_strings() {
            reg::set_sz(&k, n, v)?;
        }
        for (n, v) in APO_DWORDS {
            reg::set_raw(&k, n, REG_DWORD, &v.to_le_bytes())?;
        }
        Ok(())
    }

    fn unregister_com(&mut self, clsid: &str) -> io::Result<bool> {
        // Hanya CLSID milik MicStudio yang boleh dihapus.
        if !is_clsid(clsid) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CLSID does not belong to MicStudio",
            ));
        }
        let mut removed = false;
        for path in [
            format!(r"{APO_REGISTRY}\{clsid}"),
            format!(r"SOFTWARE\Classes\CLSID\{clsid}"),
        ] {
            if reg::open(HKEY_LOCAL_MACHINE, &path, KEY_READ)?.is_some() {
                reg::delete_tree(HKEY_LOCAL_MACHINE, &path)?;
                removed = true;
            }
        }
        Ok(removed)
    }
}

/// Nama tampilan perangkat (kosong bila tidak berupa teks).
fn friendly_name(dev: &windows::Win32::Media::Audio::IMMDevice) -> io::Result<String> {
    // SAFETY: pemanggilan COM standar; objek dilepas oleh Drop.
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ).map_err(com_err)?;
        let pv = store.GetValue(&PKEY_Device_FriendlyName).map_err(com_err)?;
        Ok(PropVariantToStringAlloc(&pv)
            .map(pwstr_to_string)
            .unwrap_or_default())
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
        let g = "{12345678-1234-1234-1234-123456789abc}";
        assert_eq!(
            endpoint_guid(&format!("{{0.0.1.00000000}}.{g}")),
            Some(("Capture", g))
        );
        assert_eq!(
            endpoint_guid(&format!("{{0.0.0.00000000}}.{g}")),
            Some(("Render", g))
        );
        assert!(endpoint_guid(&format!("{{0.0.2.00000000}}.{g}")).is_none());
        assert!(endpoint_guid(r"{0.0.1.00000000}.{..\..\..\Run}").is_none());
    }

    /// Entri `AudioProcessingObjects` harus cocok dengan `sm_RegProperties`
    /// di shim C++: flag, hak cipta, dan nama.
    #[test]
    fn apo_registry_matches_shim() {
        let cpp = include_str!("../../../apo/shim/MicStudioApo.cpp");
        let flags = "static_cast<APO_FLAG>(APO_FLAG_SAMPLESPERFRAME_MUST_MATCH | \
APO_FLAG_FRAMESPERSECOND_MUST_MATCH |";
        let squashed: String = cpp.split_whitespace().collect::<Vec<_>>().join(" ");
        let want: String = flags.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(squashed.contains(&want));
        assert!(squashed.contains("APO_FLAG_BITSPERSAMPLE_MUST_MATCH | APO_FLAG_INPLACE));"));
        assert_eq!(APO_FLAGS, 0x2 | 0x4 | 0x8 | 0x1);
        for (n, v) in apo_strings() {
            if n == "Copyright" {
                assert!(cpp.contains(&format!("L\"{v}\"")));
            }
        }
        let h = include_str!("../../../apo/shim/clsid.h");
        assert!(h.contains(&format!("L\"{}\"", micstudio_apo::clsid::FRIENDLY_NAME)));
    }

    #[test]
    fn multi_sz_roundtrip() {
        let d = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3};{9E90EA20-B493-4FD1-A1A8-7E1361A956CF}";
        assert_eq!(decode_multi_sz(&encode_multi_sz(d)).as_deref(), Some(d));
        // Bentuk dari ekspor registry Equalizer APO: satu entri + dua nol.
        let one = encode_multi_sz("{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}");
        assert_eq!(&one[one.len() - 4..], &[0, 0, 0, 0]);
    }
}
