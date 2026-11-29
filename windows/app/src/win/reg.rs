//! Pembungkus kecil registry Win32. BELUM DIUJI DI WINDOWS.

use std::io;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
    RegSetValueExW, HKEY, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
    RRF_NOEXPAND, RRF_RT_ANY,
};

use super::wide;

fn err(e: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(e.0 as i32)
}

/// Key terbuka; ditutup otomatis.
pub struct Key(pub HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: handle milik kita.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

pub fn open(root: HKEY, path: &str, sam: REG_SAM_FLAGS) -> io::Result<Option<Key>> {
    let p = wide(path);
    let mut h = HKEY::default();
    // SAFETY: pointer valid selama panggilan.
    let r = unsafe { RegOpenKeyExW(root, PCWSTR(p.as_ptr()), None, sam, &mut h) };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    r.ok().map_err(|_| err(r))?;
    Ok(Some(Key(h)))
}

pub fn create(root: HKEY, path: &str, sam: REG_SAM_FLAGS) -> io::Result<Key> {
    let p = wide(path);
    let mut h = HKEY::default();
    // SAFETY: pointer valid selama panggilan.
    let r = unsafe {
        RegCreateKeyExW(
            root,
            PCWSTR(p.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            sam,
            None,
            &mut h,
            None,
        )
    };
    r.ok().map_err(|_| err(r))?;
    Ok(Key(h))
}

/// Baca nilai mentah: (tipe, byte). `None` bila tidak ada. Maksimum 64 KiB.
pub fn get_raw(key: &Key, name: &str) -> io::Result<Option<(REG_VALUE_TYPE, Vec<u8>)>> {
    let n = wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len: u32 = 0;
    // SAFETY: kueri ukuran.
    let r = unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            PCWSTR(n.as_ptr()),
            RRF_RT_ANY | RRF_NOEXPAND,
            Some(&mut ty),
            None,
            Some(&mut len),
        )
    };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    r.ok().map_err(|_| err(r))?;
    if len > 64 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "nilai registry terlalu besar",
        ));
    }
    let mut buf = vec![0u8; len as usize];
    // SAFETY: buffer sebesar `len`.
    let r = unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            PCWSTR(n.as_ptr()),
            RRF_RT_ANY | RRF_NOEXPAND,
            Some(&mut ty),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    r.ok().map_err(|_| err(r))?;
    buf.truncate(len as usize);
    Ok(Some((ty, buf)))
}

/// REG_SZ -> String (tanpa nol penutup).
pub fn decode_sz(bytes: &[u8]) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let w: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16(&w[..end]).ok()
}

pub fn set_sz(key: &Key, name: &str, value: &str) -> io::Result<()> {
    let n = wide(name);
    let v = wide(value);
    // SAFETY: slice byte dari Vec<u16> milik kita.
    let bytes = unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), v.len() * 2) };
    let r = unsafe { RegSetValueExW(key.0, PCWSTR(n.as_ptr()), None, REG_SZ, Some(bytes)) };
    r.ok().map_err(|_| err(r))
}

pub fn set_raw(key: &Key, name: &str, ty: REG_VALUE_TYPE, bytes: &[u8]) -> io::Result<()> {
    let n = wide(name);
    // SAFETY: pointer valid selama panggilan.
    let r = unsafe { RegSetValueExW(key.0, PCWSTR(n.as_ptr()), None, ty, Some(bytes)) };
    r.ok().map_err(|_| err(r))
}

pub fn delete_value(key: &Key, name: &str) -> io::Result<()> {
    let n = wide(name);
    // SAFETY: pointer valid selama panggilan.
    let r = unsafe { RegDeleteValueW(key.0, PCWSTR(n.as_ptr())) };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    r.ok().map_err(|_| err(r))
}

/// Hapus key beserta isinya. Hanya dipakai untuk key milik Mic Studio
/// (CLSID sendiri); pemanggil wajib memastikan itu.
pub fn delete_tree(root: HKEY, path: &str) -> io::Result<()> {
    let p = wide(path);
    // SAFETY: pointer valid selama panggilan.
    let r = unsafe { RegDeleteTreeW(root, PCWSTR(p.as_ptr())) };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    r.ok().map_err(|_| err(r))
}
