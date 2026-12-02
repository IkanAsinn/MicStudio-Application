//! Cara `MicStudioUi.exe` dijalankan (D46). Portabel dan diuji.

/// Bendera dari nilai Run, sama dengan yang ditulis
/// `micstudio_app::autostart::run_command`.
pub use micstudio_app::autostart::AUTOSTART_FLAG;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// Dibuka pengguna: tray dan jendela. Bila sudah berjalan, jendela
    /// instance yang ada dimunculkan.
    Open,
    /// Dari nilai Run saat login: tunggu sebentar, lalu hanya tray.
    Autostart,
}

/// Argumen tanpa nama program. Argumen lain ditolak (tidak ditebak).
pub fn parse(args: &[String]) -> Result<Launch, String> {
    match args {
        [] => Ok(Launch::Open),
        [a] if a == AUTOSTART_FLAG => Ok(Launch::Autostart),
        _ => Err(format!(
            "argumen tidak dikenal: {}. Pakai tanpa argumen, atau {AUTOSTART_FLAG}.",
            args.join(" ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_known_and_rejects_others() {
        assert_eq!(parse(&a(&[])), Ok(Launch::Open));
        assert_eq!(parse(&a(&["--autostart"])), Ok(Launch::Autostart));
        assert!(parse(&a(&["--install"])).is_err());
        assert!(parse(&a(&["--autostart", "x"])).is_err());
    }

    /// Baris perintah nilai Run dikenali kembali saat login.
    #[test]
    fn run_command_round_trips() {
        let exe = if cfg!(windows) {
            r"C:\Program Files\MicStudio\MicStudioUi.exe"
        } else {
            "/opt/micstudio/MicStudioUi"
        };
        let cmd = micstudio_app::autostart::run_command(Path::new(exe)).unwrap();
        let flag = cmd.rsplit(' ').next().unwrap().to_string();
        assert_eq!(parse(&[flag]), Ok(Launch::Autostart));
    }
}
