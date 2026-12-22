//! `MicStudio.exe`: titik masuk aplikasi.
//!
//! Perintah (tahap kerangka; UI tray belum dibuat):
//! - `--install [--endpoint ID] [--user-sid SID] [--restart-audio]`  pasang APO
//!   (admin, mode bypass). `--user-sid`: akun yang boleh mengubah setelan
//!   tanpa admin (D42); bawaan: akun yang menjalankan pemasang.
//! - `--uninstall [--endpoint ID] [--restart-audio]`  lepas APO dari semua mic,
//!   atau hanya dari satu mic (D62)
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
        user_sid: Option<String>,
        restart_audio: bool,
    },
    Uninstall {
        /// Hanya mic ini (D62); `None` = pelepasan penuh.
        endpoint: Option<String>,
        restart_audio: bool,
    },
    RestoreLastGood,
    Repair,
    Status,
    Autostart,
    Help,
}

const RESTART_AUDIO: &str = "--restart-audio";
const INSTALL_USAGE: &str = "usage: --install [--endpoint ID] [--user-sid SID] [--restart-audio]";

const UNINSTALL_USAGE: &str = "usage: --uninstall [--endpoint ID] [--restart-audio]";

/// Nilai opsi: tidak kosong, bukan opsi lain, dan dibatasi panjangnya.
fn option_value(v: Option<&str>, max: usize) -> Option<String> {
    v.filter(|s| !s.is_empty() && !s.starts_with("--") && s.len() <= max)
        .map(str::to_string)
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    let mut it = args.iter().map(String::as_str);
    let cmd = match it.next() {
        None | Some("--help") | Some("-h") => Command::Help,
        Some("--install") => {
            let mut endpoint = None;
            let mut user_sid = None;
            let mut restart_audio = false;
            while let Some(a) = it.next() {
                match a {
                    "--endpoint" if endpoint.is_none() => {
                        endpoint =
                            Some(option_value(it.next(), 256).ok_or(INSTALL_USAGE.to_string())?)
                    }
                    // Divalidasi ketat (akun pengguna, kanonis) di `win::user_sid`.
                    "--user-sid" if user_sid.is_none() => {
                        user_sid =
                            Some(option_value(it.next(), 184).ok_or(INSTALL_USAGE.to_string())?)
                    }
                    RESTART_AUDIO if !restart_audio => restart_audio = true,
                    _ => return Err(INSTALL_USAGE.into()),
                }
            }
            Command::Install {
                endpoint,
                user_sid,
                restart_audio,
            }
        }
        Some("--uninstall") => {
            let mut endpoint = None;
            let mut restart_audio = false;
            while let Some(a) = it.next() {
                match a {
                    "--endpoint" if endpoint.is_none() => {
                        endpoint =
                            Some(option_value(it.next(), 256).ok_or(UNINSTALL_USAGE.to_string())?)
                    }
                    RESTART_AUDIO if !restart_audio => restart_audio = true,
                    _ => return Err(UNINSTALL_USAGE.into()),
                }
            }
            Command::Uninstall {
                endpoint,
                restart_audio,
            }
        }
        Some("--restore-last-good") => Command::RestoreLastGood,
        Some("--repair") => Command::Repair,
        Some("--status") => Command::Status,
        Some(micstudio_app::autostart::AUTOSTART_FLAG) => Command::Autostart,
        Some(other) => return Err(format!("unknown command: {other}")),
    };
    if it.next().is_some() {
        return Err("too many arguments".into());
    }
    Ok(cmd)
}

const HELP: &str = "MicStudio
  --install [--endpoint ID] [--user-sid SID] [--restart-audio]
                              install the APO. First install: on --endpoint, or
                              the Windows default mic, with effects off. Later:
                              --endpoint adds that mic and keeps your settings;
                              without it every mic already set up is updated
  --user-sid SID              account allowed to change settings without admin
                              (default: the account running the installer)
  --uninstall [--endpoint ID] [--restart-audio]
                              remove the APO from all mics, with its settings;
                              with --endpoint: only from that mic
  --restart-audio             afterwards, restart the Windows audio service so
                              changes apply right away (audio in every app
                              drops for a few seconds)
  --restore-last-good         restore the last good point
  --repair                    re-enable the APO after it was turned off automatically
  --status                    show status";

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
            user_sid,
            restart_audio,
        } => cli::install(endpoint.as_deref(), user_sid.as_deref(), restart_audio),
        Command::Uninstall {
            endpoint: Some(id),
            restart_audio,
        } => cli::uninstall_endpoint(&id, restart_audio),
        Command::Uninstall {
            endpoint: None,
            restart_audio,
        } => cli::uninstall(restart_audio),
        Command::RestoreLastGood => cli::restore_last_good(),
        Command::Repair => cli::repair(),
        Command::Status => cli::status(),
        Command::Autostart => cli::autostart(),
        Command::Help => Ok(()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("failed: {e}");
            if e.is::<cli::AudioNotRestarted>() {
                ExitCode::from(micstudio_app::install::EXIT_AUDIO_NOT_RESTARTED)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(not(windows))]
fn run(cmd: Command) -> ExitCode {
    eprintln!("{cmd:?}: only available on Windows. On Linux use dsp-cli and harness-stub.");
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
                user_sid: None,
                restart_audio: false
            })
        );
        assert_eq!(
            parse_args(&a(&["--install", "--endpoint", "{x}"])),
            Ok(Command::Install {
                endpoint: Some("{x}".into()),
                user_sid: None,
                restart_audio: false
            })
        );
        assert!(parse_args(&a(&["--install", "--endpoint"])).is_err());
        assert!(parse_args(&a(&["--install", "--endpoint", ""])).is_err());
        assert_eq!(
            parse_args(&a(&["--uninstall"])),
            Ok(Command::Uninstall {
                endpoint: None,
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
    fn parses_user_sid() {
        assert_eq!(
            parse_args(&a(&[
                "--install",
                "--user-sid",
                "S-1-5-21-1-2-3-1001",
                "--restart-audio"
            ])),
            Ok(Command::Install {
                endpoint: None,
                user_sid: Some("S-1-5-21-1-2-3-1001".into()),
                restart_audio: true
            })
        );
    }

    #[test]
    fn parses_restart_audio() {
        let both = Ok(Command::Install {
            endpoint: Some("{x}".into()),
            user_sid: None,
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
                endpoint: None,
                restart_audio: true
            })
        );
        assert_eq!(
            parse_args(&a(&["--uninstall", "--endpoint", "{x}"])),
            Ok(Command::Uninstall {
                endpoint: Some("{x}".into()),
                restart_audio: false
            })
        );
        // Nilai yang hilang tidak boleh menjadi pelepasan penuh.
        assert!(parse_args(&a(&["--uninstall", "--endpoint"])).is_err());
        assert!(parse_args(&a(&["--uninstall", "--endpoint", "--restart-audio"])).is_err());
        // Opsi ganda, nilai yang hilang, dan opsi di perintah lain ditolak.
        for bad in [
            &["--install", "--restart-audio", "--restart-audio"][..],
            &["--install", "--endpoint", "{x}", "--endpoint", "{y}"],
            &["--install", "--endpoint", "--restart-audio"],
            &["--uninstall", "--restart-audio", "--restart-audio"],
            &["--uninstall", "--endpoint", "{x}", "--endpoint", "{y}"],
            &["--repair", "--endpoint", "{x}"],
            &["--install", "--user-sid"],
            &["--install", "--user-sid", "--restart-audio"],
            &[
                "--install",
                "--user-sid",
                "S-1-5-21-1",
                "--user-sid",
                "S-1-5-21-2",
            ],
            &["--uninstall", "--user-sid", "S-1-5-21-1"],
            &["--status", "--restart-audio"],
            &["--repair", "--restart-audio"],
        ] {
            assert!(parse_args(&a(bad)).is_err(), "{bad:?}");
        }
    }
}
