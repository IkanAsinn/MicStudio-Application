//! SID akun pengguna yang diberi hak tulis pada folder `user\` (D42).
//! **BELUM DIUJI DI WINDOWS** kecuali dicatat di PROGRESS.md.
//!
//! Sumber SID: `--user-sid` (nanti diisi aplikasi tray yang memanggil
//! pemasang dengan UAC), atau bila tidak ada, akun pemilik token proses ini
//! (pada laptop satu pengguna dengan UAC, itu akun yang sama). SID disisipkan
//! ke string SDDL, jadi harus divalidasi ketat lebih dulu: hanya SID akun
//! pengguna (`S-1-5-21-…`, `SidTypeUser`), dalam bentuk kanonis.

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
use windows::Win32::Security::{
    GetTokenInformation, IsValidSid, LookupAccountSidW, SidTypeUser, TokenUser, PSID, SID_NAME_USE,
    TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::wide;

/// Akun pengguna yang sudah divalidasi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAccount {
    /// SID kanonis, aman disisipkan ke SDDL.
    pub sid: String,
    /// `DOMAIN\nama`, untuk ditampilkan.
    pub name: String,
}

/// Bentuk teks saja (tanpa Win32): `S-1-5-21-` lalu angka dan tanda hubung.
/// Mencegah karakter SDDL (`(`, `)`, `;`) masuk ke security descriptor.
pub(crate) fn plausible_user_sid(s: &str) -> bool {
    s.len() <= 184
        && s.starts_with("S-1-5-21-")
        && s[2..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
        && !s.contains("--")
        && !s.ends_with('-')
}

/// SID yang dialokasikan Windows (LocalFree saat drop).
struct LocalSid(PSID);

impl Drop for LocalSid {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: dialokasikan ConvertStringSidToSidW; dibebaskan sekali.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0 .0)));
            }
        }
    }
}

fn sid_to_string(sid: PSID) -> Result<String, String> {
    let mut s = PWSTR::null();
    // SAFETY: `sid` valid; `s` dialokasikan Windows dan dibebaskan di bawah.
    unsafe {
        ConvertSidToStringSidW(sid, &mut s).map_err(|e| e.to_string())?;
        let out = s.to_string().map_err(|e| e.to_string());
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}

fn account_name(sid: PSID) -> Result<(String, SID_NAME_USE), String> {
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let mut n = name.len() as u32;
    let mut d = domain.len() as u32;
    let mut kind = SID_NAME_USE::default();
    // SAFETY: buffer dan panjangnya cocok; `sid` valid.
    unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut n,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut d,
            &mut kind,
        )
    }
    .map_err(|e| format!("akun tidak ditemukan: {e}"))?;
    let name = String::from_utf16_lossy(&name[..n as usize]);
    let domain = String::from_utf16_lossy(&domain[..d as usize]);
    Ok((format!("{domain}\\{name}"), kind))
}

/// Validasi SID dari luar (`--user-sid`): bentuk teks, dapat diurai Windows,
/// kanonis (hasil urai dikembalikan ke teks yang sama), dan akun pengguna.
pub fn validate(s: &str) -> Result<UserAccount, String> {
    let bad = |why: &str| format!("--user-sid {s:?} ditolak: {why}");
    if !plausible_user_sid(s) {
        return Err(bad("harus SID akun pengguna (S-1-5-21-...)"));
    }
    let w = wide(s);
    let mut sid = PSID::default();
    // SAFETY: string berakhiran nol; SID dibebaskan oleh `LocalSid`.
    unsafe { ConvertStringSidToSidW(PCWSTR(w.as_ptr()), &mut sid) }
        .map_err(|e| bad(&e.to_string()))?;
    let sid = LocalSid(sid);
    // SAFETY: `sid.0` dari ConvertStringSidToSidW.
    if !unsafe { IsValidSid(sid.0) }.as_bool() {
        return Err(bad("SID tidak sah"));
    }
    let canonical = sid_to_string(sid.0).map_err(|e| bad(&e))?;
    if canonical != s {
        return Err(bad("bukan bentuk kanonis"));
    }
    let (name, kind) = account_name(sid.0).map_err(|e| bad(&e))?;
    if kind != SidTypeUser {
        return Err(bad("bukan akun pengguna"));
    }
    Ok(UserAccount {
        sid: canonical,
        name,
    })
}

/// Akun pemilik token proses ini, divalidasi seperti [`validate`].
pub fn current() -> Result<UserAccount, String> {
    let mut token = HANDLE::default();
    // SAFETY: handle proses semu; token ditutup di bawah.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(|e| format!("token proses: {e}"))?;
    let mut buf = vec![0u64; 64];
    let mut len = 0u32;
    // SAFETY: buffer 512 byte cukup untuk TOKEN_USER (SID maksimum 68 byte);
    // `len` keluaran.
    let r = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 8) as u32,
            &mut len,
        )
    };
    // SAFETY: handle milik kita, ditutup sekali.
    unsafe {
        let _ = CloseHandle(token);
    }
    r.map_err(|e| format!("token proses: {e}"))?;
    // SAFETY: GetTokenInformation(TokenUser) mengisi TOKEN_USER di awal buffer
    // yang selaras 8 byte; SID-nya menunjuk ke dalam buffer yang masih hidup.
    let sid = unsafe { (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid };
    let s = sid_to_string(sid)?;
    validate(&s).map_err(|e| {
        format!(
            "{e}. Proses ini berjalan sebagai {s}; berikan akun pengguna aplikasi dengan --user-sid"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plausible_rejects_sddl_injection_and_wellknown() {
        assert!(plausible_user_sid("S-1-5-21-1-2-3-1001"));
        for bad in [
            "S-1-5-18",
            "S-1-1-0",
            "S-1-5-32-545",
            "S-1-5-21-1)(A;;FA;;;WD",
            "S-1-5-21-1-2-3-1001;",
            "S-1-5-21-",
            "S-1-5-21--1",
            "",
        ] {
            assert!(!plausible_user_sid(bad), "{bad}");
        }
    }

    /// Di Windows: proses tes berjalan sebagai akun pengguna biasa/admin.
    #[test]
    fn current_user_is_a_user_account() {
        let a = current().unwrap();
        assert!(a.sid.starts_with("S-1-5-21-"));
        assert_eq!(validate(&a.sid).unwrap(), a);
        assert!(validate("S-1-5-21-1-2-3-999999").is_err(), "akun tidak ada");
        assert!(validate("S-1-5-32-544").is_err(), "grup");
    }
}
