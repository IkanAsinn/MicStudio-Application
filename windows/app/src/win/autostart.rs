//! Autostart lewat `HKCU\...\Run` (tanpa admin). BELUM DIUJI DI WINDOWS.
//! https://learn.microsoft.com/windows/win32/setupapi/run-and-runonce-registry-keys

use std::io;

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

use super::reg;
use crate::autostart::{run_command, RUN_VALUE_NAME};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let key = reg::create(HKEY_CURRENT_USER, RUN_KEY, KEY_SET_VALUE | KEY_READ)?;
    if enabled {
        let exe = std::env::current_exe()?;
        let cmd = run_command(&exe).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "path aplikasi tidak bisa dikutip aman",
            )
        })?;
        reg::set_sz(&key, RUN_VALUE_NAME, &cmd)
    } else {
        reg::delete_value(&key, RUN_VALUE_NAME)
    }
}

pub fn is_enabled() -> io::Result<bool> {
    Ok(match reg::open(HKEY_CURRENT_USER, RUN_KEY, KEY_READ)? {
        Some(k) => reg::get_raw(&k, RUN_VALUE_NAME)?.is_some(),
        None => false,
    })
}
