//! Membaca keamanan berkas/folder untuk [`crate::dll_acl`]. BELUM DIUJI DI WINDOWS.

use std::io;
use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetAce, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    READ_CONTROL,
};

use super::wide;
use crate::dll_acl::{check, Ace, ObjectSecurity};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle valid milik kita, ditutup sekali.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct Local(*mut core::ffi::c_void);
impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: dialokasikan Win32 dengan LocalAlloc; dibebaskan sekali.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0)));
            }
        }
    }
}

fn sid_string(sid: PSID) -> io::Result<String> {
    let mut s = PWSTR::null();
    // SAFETY: `sid` valid; string dibebaskan lewat `Local`.
    unsafe { ConvertSidToStringSidW(sid, &mut s) }.map_err(io::Error::other)?;
    let _free = Local(s.0.cast());
    // SAFETY: string berakhiran nol dari Win32.
    unsafe { s.to_string() }.map_err(io::Error::other)
}

// Jenis ACE (winnt.h).
const ALLOWED: [u8; 4] = [0x0, 0x5, 0x9, 0xB]; // ACCESS_ALLOWED[_OBJECT][_CALLBACK[_OBJECT]]
const DENIED: [u8; 4] = [0x1, 0x6, 0xA, 0xC];
const OBJECT_TYPES: [u8; 4] = [0x5, 0x6, 0xB, 0xC];

/// Baca pemilik, DACL, dan status reparse point tanpa mengikuti link.
pub fn read(path: &Path) -> io::Result<ObjectSecurity> {
    let name = wide(&path.to_string_lossy());
    // SAFETY: nama berakhiran nol; handle dibungkus `Handle`.
    let h = Handle(
        unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                FILE_READ_ATTRIBUTES.0 | READ_CONTROL.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }
        .map_err(io::Error::other)?,
    );
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: handle valid; `info` keluaran.
    unsafe { GetFileInformationByHandle(h.0, &mut info) }.map_err(io::Error::other)?;
    let reparse_point = info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;

    let mut owner = PSID::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: handle valid; `owner` dan `dacl` menunjuk ke dalam `sd`, yang
    // dibebaskan (lewat `Local`) setelah keduanya selesai dipakai.
    let rc = unsafe {
        GetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut dacl),
            None,
            Some(&mut sd),
        )
    };
    let _free = Local(sd.0);
    if rc.is_err() {
        return Err(io::Error::from_raw_os_error(rc.0 as i32));
    }
    if owner.is_invalid() {
        return Err(io::Error::other("tanpa pemilik"));
    }
    let owner = sid_string(owner)?;
    let dacl = if dacl.is_null() {
        None
    } else {
        // SAFETY: `dacl` valid selama `sd` hidup.
        let count = unsafe { (*dacl).AceCount };
        let mut aces = Vec::with_capacity(count as usize);
        for i in 0..u32::from(count) {
            let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
            // SAFETY: indeks < AceCount; `p` menunjuk ke dalam DACL.
            unsafe { GetAce(dacl, i, &mut p) }.map_err(io::Error::other)?;
            // SAFETY: setiap ACE diawali ACE_HEADER.
            let hdr = unsafe { &*(p as *const ACE_HEADER) };
            let allow = ALLOWED.contains(&hdr.AceType);
            if !allow && !DENIED.contains(&hdr.AceType) {
                continue; // audit, label integritas, atribut sumber daya
            }
            let base = p as *const u8;
            // Header (4) + mask (4); jenis objek: + flags (4) + GUID opsional.
            // SAFETY: tata letak ACE menurut winnt.h; dibaca tanpa asumsi alignment.
            let (mask, sid_off) = unsafe {
                let mask = std::ptr::read_unaligned(base.add(4) as *const u32);
                let mut off = 8usize;
                if OBJECT_TYPES.contains(&hdr.AceType) {
                    let flags = std::ptr::read_unaligned(base.add(8) as *const u32);
                    off = 12
                        + if flags & 1 != 0 { 16 } else { 0 }
                        + if flags & 2 != 0 { 16 } else { 0 };
                }
                (mask, off)
            };
            if sid_off + 8 > usize::from(hdr.AceSize) {
                return Err(io::Error::other("ACE rusak"));
            }
            // SAFETY: offset di dalam ACE (dicek terhadap AceSize).
            let sid = sid_string(PSID(unsafe { base.add(sid_off) } as *mut _))?;
            aces.push(Ace {
                sid,
                mask,
                allow,
                inherit_only: u32::from(hdr.AceFlags) & INHERIT_ONLY_ACE.0 != 0,
            });
        }
        Some(aces)
    };
    Ok(ObjectSecurity {
        owner,
        dacl,
        reparse_point,
    })
}

/// Periksa DLL, foldernya, dan folder induknya. Galat berisi path dan alasan.
pub fn verify_dll(dll: &Path) -> Result<(), String> {
    let mut targets = vec![dll.to_path_buf()];
    if let Some(dir) = dll.parent() {
        targets.push(dir.to_path_buf());
        if let Some(pf) = dir.parent() {
            targets.push(pf.to_path_buf());
        }
    }
    for t in targets {
        let sec = read(&t).map_err(|e| format!("{}: tidak bisa membaca izin: {e}", t.display()))?;
        check(&sec).map_err(|e| format!("{}: {e}", t.display()))?;
    }
    Ok(())
}
