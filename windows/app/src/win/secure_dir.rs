//! Pengamanan folder data `ProgramData\MicStudio`. **BELUM DIUJI DI WINDOWS.**
//!
//! `ProgramData` bisa ditulisi pengguna biasa (membuat subfolder), dan
//! junction (mount point) bisa dibuat tanpa hak khusus. Tanpa pengamanan,
//! pengguna biasa bisa menyiapkan `MicStudio` (atau isinya) lebih dulu, atau
//! menjadikannya junction, sehingga perintah admin menulis, menghapus, atau
//! mengganti izin di folder pilihan penyerang.
//!
//! Karena itu semua operasi memakai **handle**, bukan path:
//!
//! 1. Folder dibuat dengan `CreateDirectoryW` + security descriptor, sehingga
//!    izinnya terpasang saat dibuat (atomik).
//! 2. Bila sudah ada, folder dibuka dengan `FILE_FLAG_OPEN_REPARSE_POINT`
//!    (link tidak diikuti). Ditolak bila reparse point, bukan folder, atau
//!    pemiliknya bukan Administrators/SYSTEM (akun admin yang sama pun tidak
//!    diterima: proses tanpa elevasi akun itu bisa membuatnya lebih dulu).
//!    Folder yang baru dibuat diberi pemilik Administrators. DACL dipasang
//!    lewat handle (`SetSecurityInfo`), tidak pernah lewat path, sebelum isi
//!    folder diperiksa.
//! 3. Handle folder data dan cadangan ditahan tanpa `FILE_SHARE_DELETE`
//!    selama perintah berjalan, sehingga folder tidak bisa dihapus atau
//!    diganti di tengah jalan.
//! 4. Berkas yang sudah ada di dalamnya harus bukan reparse point dan dimiliki
//!    Administrators/SYSTEM (berkas yang ditanam sebelum pengamanan masih
//!    dimiliki penanamnya dan bisa diubah izinnya oleh dia).
//!
//! Izin: folder data dan `backups`: SYSTEM/Administrators penuh, Users dan
//! LOCAL SERVICE hanya baca. `guard` (penanda inisialisasi): LOCAL SERVICE
//! boleh menambah berkas dan mengubah/menghapus berkas di dalamnya, tetapi
//! tidak boleh membuat subfolder (junction) atau menghapus folder itu.
//!
//! https://learn.microsoft.com/windows/win32/secauthz/security-descriptor-string-format
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-createdirectoryw

use std::io;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_ALREADY_EXISTS, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, ACL,
    DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL, WRITE_DAC, WRITE_OWNER,
};

use super::wide;
use crate::install::Paths;

/// SYSTEM, Administrators: penuh. LOCAL SERVICE, Users: baca (0x1200a9).
const DATA_SDDL: &str =
    "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;LS)(A;OICI;0x1200a9;;;BU)";
/// Tahap pertama: hanya SYSTEM/Administrators, tanpa ACE yang diwariskan,
/// sehingga tidak ada izin yang dirambatkan ke entri lama sebelum entri itu
/// diperiksa, dan pengguna biasa tidak bisa menambah entri selama pemeriksaan.
const LOCKDOWN_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)";
/// Berkas langsung di folder data (mis. `install.json`): izin yang sama
/// dengan yang diwariskan `DATA_SDDL`, dipasang per berkas karena DACL folder
/// data tidak dirambatkan (lihat [`prepare`]).
const DATA_FILE_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;LS)(A;;0x1200a9;;;BU)";
/// Cadangan: SYSTEM, Administrators penuh; Users baca. Tanpa LOCAL SERVICE.
const BACKUP_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
/// Penanda: LOCAL SERVICE pada folder: baca + tambah berkas (0x1200ab, tanpa
/// tambah subfolder dan tanpa hapus folder); pada berkas di dalamnya (warisan
/// saja): ubah (0x1301bf), agar penulisan atomik (rename) bisa berjalan.
const GUARD_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1200ab;;;LS)(A;OICIIO;0x1301bf;;;LS)(A;OICI;0x1200a9;;;BU)";

/// Folder pengguna `user\` tahap pertama (D42): SYSTEM/Administrators penuh,
/// LOCAL SERVICE baca (diwariskan ke berkas, agar APO bisa membaca
/// `active.json` yang ditulis admin). Belum ada hak pengguna.
const USER_STAGING_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;LS)";

/// DACL akhir folder pengguna: tahap pertama ditambah satu SID pengguna.
/// Pada folder: baca + tambah berkas (0x1200ab), tanpa tambah subfolder
/// (junction) dan tanpa hapus/ganti folder itu sendiri. Pada berkas di
/// dalamnya (warisan saja): ubah (0x1301bf), agar penulisan atomik (rename)
/// bisa berjalan. `sid` sudah divalidasi (`user_sid`), sehingga aman
/// disisipkan.
fn user_sddl(sid: &str) -> String {
    format!("{USER_STAGING_SDDL}(A;;0x1200ab;;;{sid})(A;OIIO;0x1301bf;;;{sid})")
}

/// Folder program (`Program Files\MicStudio`): SYSTEM, Administrators penuh;
/// Users baca dan jalankan. DLL APO di dalamnya mewarisi izin ini (D37).
const PROGRAM_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";

fn denied(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, msg)
}

/// Security descriptor dari SDDL; dibebaskan dengan LocalFree saat drop.
struct Sd(PSECURITY_DESCRIPTOR);

impl Sd {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let s = wide(sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: string berakhiran nol; `sd` dimiliki `Self` dan dibebaskan di Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(s.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(io::Error::other)?;
        Ok(Self(sd))
    }

    /// DACL di dalam descriptor. Menolak DACL yang tidak ada atau null
    /// (null DACL berarti semua orang punya akses penuh).
    fn dacl(&self) -> io::Result<*const ACL> {
        let mut present = windows::core::BOOL::default();
        let mut defaulted = windows::core::BOOL::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: `self.0` valid selama `self` hidup; `dacl` menunjuk ke dalamnya.
        unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) }
            .map_err(io::Error::other)?;
        if !present.as_bool() || dacl.is_null() {
            return Err(io::Error::other("SDDL without DACL"));
        }
        Ok(dacl)
    }
}

impl Drop for Sd {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: dialokasikan oleh ConvertStringSecurityDescriptor...; dibebaskan sekali.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0 .0)));
            }
        }
    }
}

/// Handle yang ditutup saat drop.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle valid milik kita, ditutup sekali.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Folder data dan cadangan yang sudah diamankan. Selama nilai ini hidup,
/// kedua folder tidak bisa dihapus atau diganti (handle tanpa share delete).
pub struct DataDirLock {
    handles: Vec<Handle>,
    dirs: Vec<std::path::PathBuf>,
}

impl Drop for DataDirLock {
    /// Setelah perintah selesai: jadikan Administrators pemilik semua berkas di
    /// folder data dan cadangan. Pada kebijakan non-default "default owner =
    /// object creator", berkas yang baru ditulis perintah ini dimiliki akun
    /// admin itu sendiri dan akan ditolak `verify` pada perintah berikutnya.
    /// Aman: selama kunci ditahan, hanya admin yang bisa membuat berkas di
    /// sana, dan berkas lama sudah diverifikasi di `prepare`. `guard` (milik
    /// LOCAL SERVICE) tidak disentuh. Gagal diabaikan (perintah berikutnya
    /// akan menolak dengan pesan jelas).
    fn drop(&mut self) {
        for dir in &self.dirs {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for e in entries.flatten() {
                let path = e.path();
                let Ok(h) = open_nofollow(&path, WRITE_OWNER.0, false) else {
                    continue;
                };
                let mut info = BY_HANDLE_FILE_INFORMATION::default();
                // SAFETY: handle valid; `info` keluaran.
                if unsafe { GetFileInformationByHandle(h.0, &mut info) }.is_err() {
                    continue;
                }
                let plain_file = info.dwFileAttributes
                    & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0)
                    == 0
                    && info.nNumberOfLinks == 1;
                if plain_file {
                    let _ = set_owner_administrators(&h);
                }
            }
        }
        self.handles.clear();
    }
}

/// Buka `path` tanpa mengikuti link. `access` tambahan selain baca atribut.
/// `hold`: handle ditahan (tanpa `FILE_SHARE_DELETE`, sehingga entri tidak
/// bisa dihapus/diganti selama ditahan). Tanpa `hold`, entri hanya diperiksa
/// dan penulisan atomik yang sedang berjalan (APO) tidak terganggu.
fn open_nofollow(path: &Path, access: u32, hold: bool) -> io::Result<Handle> {
    let share = if hold {
        FILE_SHARE_READ | FILE_SHARE_WRITE
    } else {
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
    };
    let name = wide(&path.to_string_lossy());
    // SAFETY: nama berakhiran nol; handle dibungkus `Handle`.
    let h = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            FILE_READ_ATTRIBUTES.0 | READ_CONTROL.0 | access,
            share,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))?;
    Ok(Handle(h))
}

/// Jadikan grup Administrators pemilik objek (lewat handle). Hanya dipakai
/// untuk folder yang baru saja dibuat oleh panggilan ini: bila kebijakan
/// "default owner = object creator" aktif, pemiliknya akun admin itu sendiri.
fn set_owner_administrators(h: &Handle) -> io::Result<()> {
    set_owner_administrators_raw(h.0)
}

/// Seperti [`set_owner_administrators`], untuk handle milik pemanggil
/// (mis. dari `std::fs::File`), yang harus dibuka dengan `WRITE_OWNER`.
pub(crate) fn set_owner_administrators_raw(h: HANDLE) -> io::Result<()> {
    use windows::Win32::Security::{CreateWellKnownSid, SECURITY_MAX_SID_SIZE};
    let mut buf = [0u64; (SECURITY_MAX_SID_SIZE as usize).div_ceil(8)];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let sid = PSID(buf.as_mut_ptr().cast());
    // SAFETY: buffer cukup untuk SID terbesar dan hidup selama pemakaian `sid`.
    unsafe { CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(sid), &mut size) }
        .map_err(io::Error::other)?;
    // SAFETY: handle valid dengan WRITE_OWNER; `sid` valid.
    let rc = unsafe {
        SetSecurityInfo(
            h,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(sid),
            None,
            None,
            None,
        )
    };
    if rc.is_err() {
        return Err(io::Error::from_raw_os_error(rc.0 as i32));
    }
    Ok(())
}

/// Periksa handle: bukan reparse point, jenis sesuai, pemilik tepercaya.
fn verify(h: &Handle, path: &Path, want_dir: bool) -> io::Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: handle valid; `info` keluaran.
    unsafe { GetFileInformationByHandle(h.0, &mut info) }.map_err(io::Error::other)?;
    let attrs = info.dwFileAttributes;
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(denied(format!(
            "{} is a link/junction; delete it manually (as admin) and try again",
            path.display()
        )));
    }
    if !want_dir && info.nNumberOfLinks != 1 {
        // Hardlink ke berkas di luar folder: izin warisan atau penulisan bisa
        // mengenai berkas target.
        return Err(denied(format!(
            "{} has other hardlinks; delete it manually and try again",
            path.display()
        )));
    }
    if (attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != want_dir {
        return Err(denied(format!(
            "{} is not a {}",
            path.display(),
            if want_dir { "folder" } else { "file" }
        )));
    }
    let mut owner = PSID::default();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: handle valid; `owner` menunjuk ke dalam `sd`, yang dibebaskan
    // (lewat `Sd`) setelah `owner` selesai dipakai.
    let trusted = unsafe {
        let rc = GetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut sd),
        );
        let _free = Sd(sd);
        if rc.is_err() {
            return Err(io::Error::from_raw_os_error(rc.0 as i32));
        }
        !owner.is_invalid()
            && (IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
                || IsWellKnownSid(owner, WinLocalSystemSid).as_bool())
    };
    if !trusted {
        return Err(denied(format!(
            "{} is owned by a non-admin user; delete it manually (as admin) and try again",
            path.display()
        )));
    }
    Ok(())
}

/// Buat folder program dengan DACL aman secara atomik (pemilik
/// Administrators), atau periksa folder yang sudah ada: bukan link, pemilik
/// admin/SYSTEM/TrustedInstaller, dan tidak bisa ditulis non-admin (D36).
/// Izin folder yang sudah ada **tidak pernah diubah**: folder yang terlalu
/// longgar mungkin sudah berisi berkas tanaman, jadi ditolak dengan pesan.
pub(crate) fn ensure_program_dir(path: &Path) -> Result<(), String> {
    let name = wide(&path.to_string_lossy());
    let sd = Sd::from_sddl(PROGRAM_SDDL).map_err(|e| e.to_string())?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        bInheritHandle: false.into(),
    };
    // SAFETY: nama berakhiran nol; `sa` dan `sd` hidup selama panggilan.
    let created = match unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&sa)) } {
        Ok(()) => true,
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => false,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if created {
        let h = open_nofollow(path, WRITE_OWNER.0, false)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        set_owner_administrators(&h).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let sec = super::dll_acl::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    crate::dll_acl::check(&sec).map_err(|e| {
        format!(
            "{}: {e}; fix as admin: icacls \"{0}\" /setowner *S-1-5-32-544 /T, then icacls \"{0}\" /reset /T",
            path.display()
        )
    })
}

/// Folder yang sudah dibuat/dibuka dan diverifikasi, belum diberi DACL.
struct OpenDir {
    handle: Handle,
    /// DACL akhir folder ini.
    sd: Sd,
}

/// Buat folder dengan izin `sddl` secara atomik, atau buka folder yang sudah
/// ada tanpa mengikuti link, lalu verifikasi lewat handle.
fn open_dir(path: &Path, sddl: &str) -> io::Result<OpenDir> {
    let sd = Sd::from_sddl(sddl)?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        bInheritHandle: false.into(),
    };
    let name = wide(&path.to_string_lossy());
    // SAFETY: nama berakhiran nol; `sa` dan `sd` hidup selama panggilan.
    let created = match unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&sa)) } {
        Ok(()) => true,
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => false,
        Err(e) => return Err(io::Error::other(e)),
    };
    let handle = open_nofollow(path, WRITE_DAC.0 | WRITE_OWNER.0, true)?;
    if created {
        // Folder ini dibuat oleh kita (izinnya sudah terlindung sejak dibuat):
        // pastikan pemiliknya grup Administrators. Folder yang sudah ada
        // TIDAK pernah diambil alih; pemiliknya harus Administrators/SYSTEM.
        set_owner_administrators(&handle)?;
    }
    verify(&handle, path, true)?;
    Ok(OpenDir { handle, sd })
}

/// Pasang DACL terlindung lewat handle (tidak pernah lewat path).
fn apply_dacl(h: &Handle, sd: &Sd) -> io::Result<()> {
    let dacl = sd.dacl()?;
    // SAFETY: handle valid dengan WRITE_DAC; `dacl` hidup selama `sd`.
    let rc = unsafe {
        SetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl),
            None,
        )
    };
    if rc.is_err() {
        return Err(io::Error::from_raw_os_error(rc.0 as i32));
    }
    Ok(())
}

/// Pasang DACL lewat handle **tanpa merambat** ke entri di dalamnya
/// (`SetKernelObjectSecurity`, berbeda dengan `SetSecurityInfo`), sehingga
/// izin berkas target hardlink tanaman tidak pernah tersentuh. Bit
/// "protected" ikut dari descriptor (SDDL `D:P`).
fn apply_dacl_here(h: &Handle, sd: &Sd) -> io::Result<()> {
    use windows::Win32::Security::SetKernelObjectSecurity;
    sd.dacl()?;
    // SAFETY: handle valid dengan WRITE_DAC; `sd` hidup selama panggilan.
    unsafe {
        SetKernelObjectSecurity(
            h.0,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            sd.0,
        )
    }
    .map_err(io::Error::other)
}

/// Periksa semua entri langsung di `dir` (kecuali `skip`).
fn verify_entries(dir: &Path, skip: &[&str]) -> io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name();
        if skip.iter().any(|s| name.as_os_str() == *s) {
            continue;
        }
        let path = e.path();
        let h = open_nofollow(&path, 0, false)?;
        let is_dir = std::fs::symlink_metadata(&path)?.is_dir();
        verify(&h, &path, is_dir)?;
    }
    Ok(())
}

/// Pasang [`DATA_FILE_SDDL`] pada setiap berkas langsung di folder data,
/// lewat handle yang sama dengan pemeriksaannya (folder data sudah terkunci,
/// jadi entrinya tidak bisa ditukar). Folder di dalamnya tidak disentuh:
/// `backups` dan `guard` diurus [`prepare`], `user\` oleh
/// [`open_user_dir`].
fn secure_data_files(data_dir: &Path) -> io::Result<()> {
    let sd = Sd::from_sddl(DATA_FILE_SDDL)?;
    for e in std::fs::read_dir(data_dir)? {
        let path = e?.path();
        if std::fs::symlink_metadata(&path)?.is_dir() {
            continue;
        }
        let h = open_nofollow(&path, WRITE_DAC.0, false)?;
        verify(&h, &path, false)?;
        apply_dacl_here(&h, &sd)?;
    }
    Ok(())
}

/// Isi `guard` boleh milik LOCAL SERVICE (ditulis APO); cukup bukan link,
/// bukan hardlink, dan bukan folder.
fn verify_guard_entries(guard_dir: &Path) -> io::Result<()> {
    for e in std::fs::read_dir(guard_dir)? {
        let path = e?.path();
        let h = open_nofollow(&path, 0, false)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: handle valid; `info` keluaran.
        unsafe { GetFileInformationByHandle(h.0, &mut info) }.map_err(io::Error::other)?;
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
            || info.nNumberOfLinks != 1
        {
            return Err(denied(format!(
                "{} is a link, hardlink, or folder; delete it manually and try again",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Pemeriksaan baca-saja untuk `--status`: folder data dan cadangan bukan
/// link, dimiliki admin/SYSTEM, dan tidak bisa ditulis non-admin (sehingga
/// isinya tidak bisa ditukar setelah diperiksa); `guard` bukan link dan
/// dimiliki admin/SYSTEM; semua isi lolos pemeriksaan yang sama dengan
/// [`prepare`]. Tidak mengubah apa pun. Folder data yang belum ada: `Ok`.
pub fn check_readonly(p: &Paths) -> Result<(), String> {
    use super::dll_acl::read;
    use crate::dll_acl::check;
    let err = |path: &Path, e: String| format!("{}: {e}", path.display());
    match std::fs::symlink_metadata(&p.data_dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(err(&p.data_dir, e.to_string())),
        Ok(_) => {}
    }
    let backups_exist = std::fs::symlink_metadata(&p.backup_dir).is_ok();
    let dirs: &[&Path] = if backups_exist {
        &[&p.data_dir, &p.backup_dir]
    } else {
        &[&p.data_dir]
    };
    for &dir in dirs {
        let sec = read(dir).map_err(|e| err(dir, e.to_string()))?;
        check(&sec).map_err(|e| err(dir, e))?;
    }
    let guard_dir = p.data_dir.join(micstudio_apo::ffi::GUARD_DIR);
    if std::fs::symlink_metadata(&guard_dir).is_ok() {
        let mut sec = read(&guard_dir).map_err(|e| err(&guard_dir, e.to_string()))?;
        // LOCAL SERVICE memang boleh menambah berkas di `guard`.
        sec.dacl = Some(Vec::new());
        check(&sec).map_err(|e| err(&guard_dir, e))?;
        verify_guard_entries(&guard_dir).map_err(|e| e.to_string())?;
    }
    let backup_name = p
        .backup_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    verify_entries(
        &p.data_dir,
        &[backup_name.as_str(), micstudio_apo::ffi::GUARD_DIR],
    )
    .map_err(|e| e.to_string())?;
    if backups_exist {
        verify_entries(&p.backup_dir, &[]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Folder pengguna `user\` yang sedang disiapkan pemasang (D42).
pub struct UserDir {
    handle: Handle,
    /// Dibuat oleh panggilan ini (baru berisi berkas tulisan admin).
    created: bool,
    final_sd: Sd,
}

/// Buat atau buka folder pengguna. Panggil sesudah [`prepare`] (folder data
/// sudah terkunci, jadi hanya admin yang bisa membuat `user` di sana).
///
/// - Baru dibuat: DACL tahap pertama (admin saja) terpasang sejak dibuat;
///   pemasang menulis `active.json` awal, lalu [`UserDir::grant`] memasang
///   hak pengguna.
/// - Sudah ada: harus folder biasa (bukan link) milik Administrators/SYSTEM.
///   DACL akhir dipasang pada folder itu saja, **tanpa merambat** ke isinya:
///   isinya bisa berupa hardlink tanaman, dan perambatan akan mengubah izin
///   berkas targetnya. Berkas yang ditulis admin sesudahnya mewarisi DACL
///   baru (mis. bila SID pengguna berganti).
pub fn open_user_dir(p: &Paths, sid: &str) -> io::Result<UserDir> {
    let path = p.data_dir.join(micstudio_apo::ffi::USER_DIR);
    let staging = Sd::from_sddl(USER_STAGING_SDDL)?;
    let final_sd = Sd::from_sddl(&user_sddl(sid))?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: staging.0 .0,
        bInheritHandle: false.into(),
    };
    let name = wide(&path.to_string_lossy());
    // SAFETY: nama berakhiran nol; `sa` dan `staging` hidup selama panggilan.
    let created = match unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&sa)) } {
        Ok(()) => true,
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => false,
        Err(e) => return Err(io::Error::other(e)),
    };
    // Tanpa `hold`: pelepasan (juga rollback) harus bisa menghapus folder ini.
    // Penggantian tidak mungkin: pengguna tidak punya hak hapus pada folder
    // ini maupun hak tulis pada folder data.
    let handle = open_nofollow(&path, WRITE_DAC.0 | WRITE_OWNER.0, false)?;
    if created {
        set_owner_administrators(&handle)?;
    }
    verify(&handle, &path, true)?;
    if !created {
        apply_dacl_here(&handle, &final_sd)?;
    }
    Ok(UserDir {
        handle,
        created,
        final_sd,
    })
}

/// Folder pengguna sudah ada (tanpa mengikuti tautan).
pub fn user_dir_exists(p: &Paths) -> bool {
    std::fs::symlink_metadata(p.data_dir.join(micstudio_apo::ffi::USER_DIR))
        .is_ok_and(|m| m.is_dir())
}

/// Periksa folder pengguna yang sudah ada tanpa mengubah izinnya: akun yang
/// boleh mengubah setelan tetap. BELUM DIUJI DI WINDOWS.
pub fn check_user_dir(p: &Paths) -> io::Result<()> {
    let path = p.data_dir.join(micstudio_apo::ffi::USER_DIR);
    verify(&open_nofollow(&path, 0, false)?, &path, true)
}

impl UserDir {
    /// Pasang hak pengguna pada folder yang baru dibuat. Merambat ke isinya
    /// aman di sini: hanya admin yang bisa menulis ke folder itu sejak dibuat,
    /// jadi isinya hanya `active.json` tulisan pemasang.
    pub fn grant(self) -> io::Result<()> {
        if self.created {
            apply_dacl(&self.handle, &self.final_sd)?;
        }
        Ok(())
    }
}

/// Amankan folder data, cadangan, dan penanda. Dipanggil oleh setiap perintah
/// admin sebelum menyentuh berkas di sana. Tahan nilai kembaliannya sampai
/// perintah selesai.
pub fn prepare(p: &Paths) -> io::Result<DataDirLock> {
    // Urutan:
    // 1. Tiap folder dibuka/dibuat dan diverifikasi, lalu dikunci dengan DACL
    //    tahap pertama (admin saja, tanpa warisan, tanpa perambatan): pengguna
    //    biasa tidak bisa lagi menambah entri, dan izin isi lama belum diubah.
    // 2. Semua isi yang sudah ada diperiksa (pemilik, link, hardlink); entri
    //    tanaman lama ditolak.
    // 3. Baru DACL akhir dipasang. Folder data TIDAK dirambatkan: `user\`
    //    di dalamnya bisa ditulis pengguna (D42) dan isinya tidak diperiksa,
    //    jadi perambatan bisa mengenai berkas target hardlink tanaman di sana.
    //    Berkas langsung di folder data diberi izin satu per satu lewat
    //    handle yang sudah diverifikasi; `backups` dan `guard` (isinya sudah
    //    diperiksa) mendapat DACL sendiri dengan perambatan.
    let lockdown = Sd::from_sddl(LOCKDOWN_SDDL)?;
    let data = open_dir(&p.data_dir, DATA_SDDL)?;
    apply_dacl_here(&data.handle, &lockdown)?;
    let backups = open_dir(&p.backup_dir, BACKUP_SDDL)?;
    apply_dacl_here(&backups.handle, &lockdown)?;
    let guard_dir = p.data_dir.join(micstudio_apo::ffi::GUARD_DIR);
    let guard = open_dir(&guard_dir, GUARD_SDDL)?;
    apply_dacl_here(&guard.handle, &lockdown)?;

    let backup_name = p
        .backup_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    verify_entries(
        &p.data_dir,
        &[backup_name.as_str(), micstudio_apo::ffi::GUARD_DIR],
    )?;
    verify_entries(&p.backup_dir, &[])?;
    verify_guard_entries(&guard_dir)?;

    apply_dacl_here(&data.handle, &data.sd)?;
    secure_data_files(&p.data_dir)?;
    apply_dacl(&backups.handle, &backups.sd)?;
    apply_dacl(&guard.handle, &guard.sd)?;
    // Handle penanda tidak ditahan: pelepas menghapus folder itu.
    drop(guard);
    Ok(DataDirLock {
        handles: vec![data.handle, backups.handle],
        dirs: vec![p.data_dir.clone(), p.backup_dir.clone()],
    })
}
