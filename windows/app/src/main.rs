//! `MicStudio.exe`: titik masuk aplikasi.
//!
//! Perintah (tahap kerangka; UI tray belum dibuat):
//! - `--install [--endpoint ID] [--restart-audio]`  pasang APO (admin, mode bypass)
//! - `--uninstall [--restart-audio]`  lepas APO, pulihkan registry dari pre-install
//!
//! `--restart-audio` me-restart layanan audio Windows setelahnya agar
//! perubahan langsung berlaku (suara semua aplikasi terputus beberapa detik).
//! - `--restore-last-good`        pulihkan titik terakhir baik
//! - `--repair`                   reset penanda inisialisasi APO
//! - `--status`                   tampilkan status
//! - `--autostart`                dijalankan dari nilai Run (tertunda)
//!
//! Semua perintah yang menyentuh sistem hanya berjalan di Windows dan
//! **BELUM DIUJI DI WINDOWS**.

use std::process::ExitCode;

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Install {
        endpoint: Option<String>,
        restart_audio: bool,
    },
    Uninstall {
        restart_audio: bool,
    },
    RestoreLastGood,
    Repair,
    Status,
    Autostart,
    Help,
}

const RESTART_AUDIO: &str = "--restart-audio";
const INSTALL_USAGE: &str = "pemakaian: --install [--endpoint ID] [--restart-audio]";

fn parse_args(args: &[String]) -> Result<Command, String> {
    let mut it = args.iter().map(String::as_str);
    let cmd = match it.next() {
        None | Some("--help") | Some("-h") => Command::Help,
        Some("--install") => {
            let mut endpoint = None;
            let mut restart_audio = false;
            while let Some(a) = it.next() {
                match a {
                    "--endpoint" if endpoint.is_none() => match it.next() {
                        Some(id) if !id.is_empty() && !id.starts_with("--") && id.len() <= 256 => {
                            endpoint = Some(id.to_string())
                        }
                        _ => return Err(INSTALL_USAGE.into()),
                    },
                    RESTART_AUDIO if !restart_audio => restart_audio = true,
                    _ => return Err(INSTALL_USAGE.into()),
                }
            }
            Command::Install {
                endpoint,
                restart_audio,
            }
        }
        Some("--uninstall") => {
            let restart_audio = match it.next() {
                None => false,
                Some(RESTART_AUDIO) => true,
                Some(_) => return Err("pemakaian: --uninstall [--restart-audio]".into()),
            };
            Command::Uninstall { restart_audio }
        }
        Some("--restore-last-good") => Command::RestoreLastGood,
        Some("--repair") => Command::Repair,
        Some("--status") => Command::Status,
        Some(micstudio_app::autostart::AUTOSTART_FLAG) => Command::Autostart,
        Some(other) => return Err(format!("perintah tidak dikenal: {other}")),
    };
    if it.next().is_some() {
        return Err("argumen berlebih".into());
    }
    Ok(cmd)
}

const HELP: &str = "Mic Studio (kerangka; BELUM DIUJI DI WINDOWS)
  --install [--endpoint ID] [--restart-audio]
                              pasang APO pada mic HyperX Cloud III (mode bypass)
  --uninstall [--restart-audio]
                              lepas APO dan pulihkan registry dari cadangan pre-install
  --restart-audio             sesudahnya restart layanan audio Windows agar
                              perubahan langsung berlaku (suara semua aplikasi
                              terputus beberapa detik)
  --restore-last-good         pulihkan titik terakhir baik
  --repair                    aktifkan kembali APO setelah dinonaktifkan otomatis
  --status                    tampilkan status";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match parse_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    if cmd == Command::Help {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    run(cmd)
}

#[cfg(windows)]
fn run(cmd: Command) -> ExitCode {
    use micstudio_app::win::cli;
    let r = match cmd {
        Command::Install {
            endpoint,
            restart_audio,
        } => cli::install(endpoint.as_deref(), restart_audio),
        Command::Uninstall { restart_audio } => cli::uninstall(restart_audio),
        Command::RestoreLastGood => cli::restore_last_good(),
        Command::Repair => cli::repair(),
        Command::Status => cli::status(),
        Command::Autostart => cli::autostart(),
        Command::Help => Ok(()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gagal: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn run(cmd: Command) -> ExitCode {
    eprintln!("{cmd:?}: hanya tersedia di Windows. Di Linux gunakan dsp-cli dan harness-stub.");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_commands_strictly() {
        assert_eq!(parse_args(&a(&[])), Ok(Command::Help));
        assert_eq!(
            parse_args(&a(&["--install"])),
            Ok(Command::Install {
                endpoint: None,
                restart_audio: false
            })
        );
        assert_eq!(
            parse_args(&a(&["--install", "--endpoint", "{x}"])),
            Ok(Command::Install {
                endpoint: Some("{x}".into()),
                restart_audio: false
            })
        );
        assert!(parse_args(&a(&["--install", "--endpoint"])).is_err());
        assert!(parse_args(&a(&["--install", "--endpoint", ""])).is_err());
        assert_eq!(
            parse_args(&a(&["--uninstall"])),
            Ok(Command::Uninstall {
                restart_audio: false
            })
        );
        assert!(parse_args(&a(&["--uninstall", "x"])).is_err());
        assert!(parse_args(&a(&["--hapus-semua"])).is_err());
        assert_eq!(
            parse_args(&a(&["--restore-last-good"])),
            Ok(Command::RestoreLastGood)
        );
        assert_eq!(parse_args(&a(&["--autostart"])), Ok(Command::Autostart));
    }

    #[test]
    fn parses_restart_audio() {
        let both = Ok(Command::Install {
            endpoint: Some("{x}".into()),
            restart_audio: true,
        });
        assert_eq!(
            parse_args(&a(&["--install", "--endpoint", "{x}", "--restart-audio"])),
            both
        );
        assert_eq!(
            parse_args(&a(&["--install", "--restart-audio", "--endpoint", "{x}"])),
            both
        );
        assert_eq!(
            parse_args(&a(&["--uninstall", "--restart-audio"])),
            Ok(Command::Uninstall {
                restart_audio: true
            })
        );
        // Opsi ganda, nilai yang hilang, dan opsi di perintah lain ditolak.
        for bad in [
            &["--install", "--restart-audio", "--restart-audio"][..],
            &["--install", "--endpoint", "{x}", "--endpoint", "{y}"],
            &["--install", "--endpoint", "--restart-audio"],
            &["--uninstall", "--restart-audio", "--restart-audio"],
            &["--uninstall", "--endpoint", "{x}"],
            &["--status", "--restart-audio"],
            &["--repair", "--restart-audio"],
        ] {
            assert!(parse_args(&a(bad)).is_err(), "{bad:?}");
        }
    }
}
