//! Membaca mic yang dipasangi dan menambah mic baru dari jendela tanpa admin
//! (D62). **BELUM DIUJI DI WINDOWS.**

use std::io;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_HIDE};

use super::platform::{endpoint_guid, WinPlatform};
use crate::health::{self, Mics};

/// Batas tunggu `--install` (termasuk restart layanan audio).
const ADD_TIMEOUT: Duration = Duration::from_secs(180);

/// Keadaan mic sekarang. Dijalankan di thread sendiri (COM MTA), sehingga
/// aman dipanggil dari thread UI yang memakai STA. Hanya membaca.
pub fn read() -> io::Result<Mics> {
    std::thread::Builder::new()
        .name("micstudio-mics".into())
        .spawn(|| {
            let paths = crate::paths::system_paths()
                .ok_or_else(|| io::Error::other("system folder unknown"))?;
            health::mics(
                &WinPlatform::new()?,
                &paths,
                micstudio_apo::clsid::current(),
            )
        })?
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("reading the mics failed")))
}

/// Pasang MicStudio juga ke mic `endpoint` lewat `MicStudio.exe` di Program
/// Files dengan izin admin (UAC), lalu tunggu selesai. Memblok: panggil dari
/// thread latar. Akun jendela tetap menjadi akun yang boleh mengubah setelan.
pub fn add(endpoint: &str) -> Result<(), String> {
    // Id masuk ke baris perintah: hanya bentuk `{0.0.1.00000000}.{guid}`.
    if !matches!(endpoint_guid(endpoint), Some(("Capture", _))) {
        return Err("invalid mic id".into());
    }
    let paths = crate::paths::system_paths().ok_or("system folder unknown")?;
    let exe = paths
        .dll
        .parent()
        .ok_or("program folder unknown")?
        .join("MicStudio.exe");
    if !exe.is_file() {
        return Err(format!("{} is missing; reinstall MicStudio", exe.display()));
    }
    // Yang dijalankan sebagai admin tidak boleh bisa diganti pengguna biasa.
    super::dll_acl::verify_dll(&exe)
        .map_err(|e| format!("{} is not secure: {e}", exe.display()))?;
    let sid = super::user_sid::current()?.sid;
    let file = super::wide(exe.to_str().ok_or("invalid program path")?);
    let args = super::wide(&format!(
        "--install --endpoint \"{endpoint}\" --user-sid {sid} --restart-audio"
    ));

    // SAFETY: panggilan Win32 standar; string berakhiran nol hidup sampai
    // panggilan selesai, handle proses ditutup tepat sekali, dan COM dilepas
    // hanya bila inisialisasinya berhasil.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            hwnd: GetForegroundWindow(),
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        let started = ShellExecuteExW(&mut info);
        let result = match started {
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => {
                Err("the admin prompt was declined".to_string())
            }
            Err(e) => Err(e.to_string()),
            Ok(()) if info.hProcess.is_invalid() => Err("the installer did not start".into()),
            Ok(()) => wait(info.hProcess),
        };
        if com {
            CoUninitialize();
        }
        result
    }
}

/// Tunggu proses, tutup handle-nya, dan terjemahkan kode keluarnya.
///
/// # Safety
/// `process` handle proses yang valid dan dimiliki pemanggil.
unsafe fn wait(process: HANDLE) -> Result<(), String> {
    let mut code = 0u32;
    // SAFETY: dijamin pemanggil.
    unsafe {
        let done = WaitForSingleObject(process, ADD_TIMEOUT.as_millis() as u32) == WAIT_OBJECT_0;
        let read = done.then(|| GetExitCodeProcess(process, &mut code));
        let _ = CloseHandle(process);
        match read {
            Some(Ok(())) if code == 0 => Ok(()),
            Some(Ok(())) => Err(format!("the installer reported an error (exit {code})")),
            Some(Err(e)) => Err(e.to_string()),
            None => Err("the installer is taking too long".into()),
        }
    }
}
