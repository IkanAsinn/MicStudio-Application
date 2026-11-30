//! `MicStudio.exe`: titik masuk aplikasi.
//!
//! Perintah (tahap kerangka; UI tray belum dibuat):
//! - `--install [--endpoint ID]`  pasang APO (admin, mode bypass)
//! - `--uninstall`                lepas APO, pulihkan registry dari pre-install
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
    Install { endpoint: Option<String> },
    Uninstall,
    RestoreLastGood,
    Repair,
    Status,
    Autostart,
    Help,
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    let mut it = args.iter().map(String::as_str);
    let cmd = match it.next() {
        None | Some("--help") | Some("-h") => Command::Help,
        Some("--install") => {
            let endpoint = match (it.next(), it.next()) {
                (None, _) => None,
                (Some("--endpoint"), Some(id)) if !id.is_empty() && id.len() <= 256 => {
                    Some(id.to_string())
                }
                _ => return Err("pemakaian: --install [--endpoint ID]".into()),
            };
            Command::Install { endpoint }
        }
        Some("--uninstall") => Command::Uninstall,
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
  --install [--endpoint ID]   pasang APO pada mic HyperX Cloud III (mode bypass)
  --uninstall                 lepas APO dan pulihkan registry dari cadangan pre-install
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
        Command::Install { endpoint } => cli::install(endpoint.as_deref()),
        Command::Uninstall => cli::uninstall(),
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
            Ok(Command::Install { endpoint: None })
        );
        assert_eq!(
            parse_args(&a(&["--install", "--endpoint", "{x}"])),
            Ok(Command::Install {
                endpoint: Some("{x}".into())
            })
        );
        assert!(parse_args(&a(&["--install", "--endpoint"])).is_err());
        assert!(parse_args(&a(&["--uninstall", "x"])).is_err());
        assert!(parse_args(&a(&["--hapus-semua"])).is_err());
        assert_eq!(
            parse_args(&a(&["--restore-last-good"])),
            Ok(Command::RestoreLastGood)
        );
        assert_eq!(parse_args(&a(&["--autostart"])), Ok(Command::Autostart));
    }
}
