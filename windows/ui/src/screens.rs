//! Isi layar Status dan Cadangan (portabel, diuji di Linux).
//!
//! Jendela berjalan tanpa admin, jadi kedua layar hanya **membaca**: hasil
//! health check (`micstudio_app::health`) dan daftar cadangan di
//! `ProgramData\MicStudio\backups`. Perbaikan dan pemulihan butuh admin;
//! layar menyebut perintahnya.

use backup::{ItemKind, SnapshotInfo, SnapshotKind};
use micstudio_app::health::{AddMic, Issue, Mics};
use micstudio_app::install::AddOutcome;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Muted,
}

impl Tone {
    /// Nilai untuk Slint (`RowData.tone`).
    pub fn code(self) -> i32 {
        match self {
            Tone::Good => 0,
            Tone::Warn => 1,
            Tone::Bad => 2,
            Tone::Muted => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub note: String,
    pub tone: Tone,
}

fn row(title: impl Into<String>, note: impl Into<String>, tone: Tone) -> Row {
    Row {
        title: title.into(),
        note: note.into(),
        tone,
    }
}

/// `--install` pada pemasangan yang setengah hilang memperbaikinya. SID
/// disebut agar folder setelan tetap milik akun ini, bukan akun admin.
const FIX_INSTALL: &str =
    "Fix as admin: MicStudio --install --user-sid <SID of this account> --restart-audio.";

/// Kartu perangkat di panel kiri. Tidak ada nama perangkat yang ditanam:
/// semuanya dari endpoint Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicCard {
    pub name: String,
    pub note: String,
    /// Efek benar-benar sampai ke mic yang tersambung. `false` membuat status
    /// "Effects on" dan bilah bawah tidak hijau.
    pub ready: bool,
    /// Mic yang bisa ditambahkan dengan satu klik: (id endpoint, penjelasan).
    pub add: Option<(String, String)>,
}

/// Efek tidak bisa berjalan di mic `id` karena masalah ini.
fn blocks(i: &Issue, id: &str) -> bool {
    match i {
        Issue::RegistrationMissing(x)
        | Issue::EnhancementsOff(x)
        | Issue::FormatUnsupported { id: x, .. } => x.eq_ignore_ascii_case(id),
        Issue::ComServerMissing | Issue::GuardDirMissing | Issue::ApoDisabledByGuard => true,
        _ => false,
    }
}

pub fn mic_card(issues: &[Issue], mics: &Mics) -> MicCard {
    let card = |name: &str, note: String, ready| MicCard {
        name: name.into(),
        note,
        ready,
        add: None,
    };
    if issues.contains(&Issue::NotInstalled) {
        return card("No mic set up", "MicStudio is not installed".into(), false);
    }
    if issues.contains(&Issue::InstallStateCorrupt) {
        return card("Unknown mic", "Install record is damaged".into(), false);
    }
    let other = mics.uncovered_default.as_ref();
    let mut c = match (&mics.current, other) {
        (Some(e), _) => {
            let blocked = issues.iter().any(|i| blocks(i, &e.id));
            let note = if issues.contains(&Issue::EnhancementsOff(e.id.clone())) {
                "Connected, but Windows has Audio enhancements off for this mic.".into()
            } else if blocked {
                "Connected, but effects cannot run. See Status and Repair.".into()
            } else if let Some((d, _)) = other {
                format!(
                    "Connected. Windows is using {} by default, without effects.",
                    d.friendly_name
                )
            } else {
                "Connected".into()
            };
            card(&e.friendly_name, note, !blocked)
        }
        (None, d) => {
            let mut parts = Vec::new();
            if !mics.unplugged.is_empty() {
                parts.push(format!("MicStudio is on {}.", mics.unplugged.join(", ")));
            }
            parts.push(match d {
                Some((d, _)) => {
                    format!("Windows is using {}, without effects.", d.friendly_name)
                }
                None => "Plug in the headset.".into(),
            });
            card("Mic not connected", parts.join(" "), false)
        }
    };
    c.add = match other {
        Some((d, AddMic::Possible)) => Some((
            d.id.clone(),
            format!(
                "Add MicStudio to {}. Asks for admin, and audio in all apps drops for a few seconds.",
                d.friendly_name
            ),
        )),
        _ => None,
    };
    c
}

/// Kartu perangkat bila pemeriksaan gagal dijalankan. (Sebelum selesai,
/// jendela menampilkan nilai bawaan di `app.slint`: "Checking...".)
pub fn mic_card_unknown() -> MicCard {
    MicCard {
        name: "Microphone".into(),
        note: "Status unknown".into(),
        ready: false,
        add: None,
    }
}

/// Galat WASAPI saat membuka mic (Listen to mic, meter) dalam kalimat biasa.
/// `e` = teks galat Windows, yang memuat HRESULT.
pub fn audio_error(e: &str) -> String {
    let known = [
        // AUDCLNT_E_DEVICE_INVALIDATED
        (
            "88890004",
            "The mic was disconnected or changed. Try again.",
        ),
        // AUDCLNT_E_DEVICE_IN_USE
        ("8889000A", "Another app is using the device exclusively."),
        // E_ACCESSDENIED
        (
            "80070005",
            "Windows is blocking mic access. Check Settings, Privacy and security, Microphone.",
        ),
        // ERROR_NOT_FOUND
        ("80070490", "No speakers or headphones were found."),
    ];
    let upper = e.to_uppercase();
    known
        .iter()
        .find(|(code, _)| upper.contains(code))
        .map_or_else(
            || format!("The mic could not be opened ({e})."),
            |(_, t)| (*t).into(),
        )
}

/// Pesan setelah "Add this mic"; kosong bila tidak ada yang perlu dikatakan.
pub fn add_mic_message(r: &Result<AddOutcome, String>) -> String {
    match r {
        Ok(AddOutcome::Added) => String::new(),
        Ok(AddOutcome::AudioNotRestarted) => {
            "The mic was added, but Windows audio could not be restarted. Restart Windows to get effects.".into()
        }
        Ok(AddOutcome::StillRunning) => {
            "Setup is still running. Wait a moment, then use Check again in Status and Repair.".into()
        }
        Err(e) => format!("The mic was not added: {e}."),
    }
}

/// Baris pemeriksaan dari hasil health check. Setiap pemeriksaan selalu
/// tampil (hijau bila lolos), agar jelas apa saja yang diperiksa.
pub fn status_rows(issues: &[Issue], mics: &Mics) -> Vec<Row> {
    if issues.contains(&Issue::NotInstalled) {
        return vec![row(
            "MicStudio is not installed",
            "The APO is not registered on the mic. Install as admin: MicStudio --install.",
            Tone::Muted,
        )];
    }
    if issues.contains(&Issue::InstallStateCorrupt) {
        return vec![row(
            "Install record is damaged",
            // `--install` saja menolak bila lebih dari satu mic masih memuat
            // CLSID kita tanpa catatan yang bisa dipercaya.
            format!("install.json cannot be read. First remove as admin: MicStudio --uninstall. Then set up again. {FIX_INSTALL} Effects start off again and other mics must be added again; saved presets stay."),
            Tone::Bad,
        )];
    }
    let mut out = Vec::new();

    let absent = issues.iter().any(|i| matches!(i, Issue::EndpointAbsent(_)));
    let missing = issues.iter().find_map(|i| match i {
        Issue::RegistrationMissing(id) => Some(id),
        _ => None,
    });
    let com = issues.contains(&Issue::ComServerMissing);
    let mut names: Vec<&str> = mics
        .current
        .iter()
        .map(|e| e.friendly_name.as_str())
        .collect();
    names.extend(mics.unplugged.iter().map(String::as_str));
    out.push(if let Some(id) = missing {
        row(
            "APO not found on the mic",
            format!(
                "Effect registration on the mic is missing, e.g. after a driver update. The mic still works, without effects. Fix as admin: MicStudio --install --endpoint \"{id}\" --user-sid <SID of this account> --restart-audio."
            ),
            Tone::Bad,
        )
    } else if com {
        row(
            "APO not found on the mic",
            format!("APO COM server is missing. The mic still works, without effects. {FIX_INSTALL}"),
            Tone::Bad,
        )
    } else if absent {
        row(
            "No mic with MicStudio is connected",
            if names.is_empty() {
                "Plug in the headset MicStudio was set up on.".to_string()
            } else {
                format!("MicStudio is set up on: {}.", names.join(", "))
            },
            Tone::Warn,
        )
    } else {
        row(
            format!(
                "APO installed on {}",
                mics.current
                    .as_ref()
                    .map_or("the mic", |e| e.friendly_name.as_str())
            ),
            if mics.unplugged.is_empty() {
                "Endpoint effect is registered and the COM server is present.".to_string()
            } else {
                format!(
                    "Endpoint effect is registered and the COM server is present. Also set up, not connected: {}.",
                    mics.unplugged.join(", ")
                )
            },
            Tone::Good,
        )
    });

    if let Some((d, add)) = &mics.uncovered_default {
        let why = match add {
            AddMic::Possible => {
                "Use Add this mic on the left to get effects there too.".to_string()
            }
            AddMic::ForeignEffect => {
                "It already has effects from another maker, so MicStudio leaves it alone.".into()
            }
            AddMic::Refused(e) => format!("It cannot be added: {e}."),
        };
        out.push(row(
            format!("Windows is using {} by default", d.friendly_name),
            format!("MicStudio is not on that mic. {why}"),
            if mics.current.is_none() {
                Tone::Warn
            } else {
                Tone::Muted
            },
        ));
    }

    if issues
        .iter()
        .any(|i| matches!(i, Issue::EnhancementsOff(_)))
    {
        out.push(row(
            "Audio enhancements is off in Windows",
            "Effects do not run while it is off. Open Settings, System, Sound, choose your mic, then set Audio enhancements to Device Default Effects.",
            Tone::Bad,
        ));
    }

    for i in issues {
        if let Issue::FormatUnsupported {
            name,
            rate,
            channels,
            ..
        } = i
        {
            out.push(row(
                "Mic format is not supported",
                format!("{name}: {channels} channel(s) at {rate} Hz. Audio passes through without effects."),
                Tone::Warn,
            ));
        }
    }

    let others: Vec<&str> = issues
        .iter()
        .filter_map(|i| match i {
            Issue::RegisteredOnOtherEndpoint(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    out.push(if others.is_empty() {
        row(
            "Only on the mics you chose",
            "The APO is not registered on any other device.",
            Tone::Good,
        )
    } else {
        row(
            "APO registered on another device",
            format!(
                "{} (the APO refuses to run there). Clean up as admin: MicStudio --uninstall --endpoint \"<that id>\" --restart-audio.",
                others.join(", ")
            ),
            Tone::Warn,
        )
    });

    out.push(if issues.contains(&Issue::GuardDirMissing) {
        row(
            "Guard folder is missing",
            format!("The APO always passes audio through without effects. {FIX_INSTALL}"),
            Tone::Bad,
        )
    } else if issues.contains(&Issue::ApoDisabledByGuard) {
        row(
            "Effects were turned off automatically",
            "The APO failed to start several times, so it was turned off for safety. Once the cause is fixed, run as admin: MicStudio --repair, then unplug and replug the headset.",
            Tone::Bad,
        )
    } else {
        row(
            "Fail-open mode ready",
            "If the APO keeps failing or the settings are damaged, audio passes through without effects.",
            Tone::Good,
        )
    });

    out.push(
        match issues.iter().find_map(|i| match i {
            Issue::ActiveConfigInvalid(why) => Some(why.clone()),
            _ => None,
        }) {
            Some(why) => row(
                "Active settings cannot be read",
                format!("Effects off ({why}). Change any setting to write them again."),
                Tone::Warn,
            ),
            None => row(
                "Active settings are readable",
                "Read by the APO from ProgramData\\MicStudio\\user\\active.json.",
                Tone::Good,
            ),
        },
    );
    out
}

fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 {
        one
    } else {
        many
    }
}

/// Ringkasan satu baris untuk judul layar Status.
pub fn status_summary(rows: &[Row]) -> String {
    let bad = rows.iter().filter(|r| r.tone == Tone::Bad).count();
    let warn = rows.iter().filter(|r| r.tone == Tone::Warn).count();
    match (bad, warn) {
        // Baris netral (keterangan) tidak membatalkan hasil yang baik.
        (0, 0) if rows.iter().any(|r| r.tone == Tone::Good) => "All checks passed.".into(),
        (0, 0) => String::new(),
        (0, w) => format!("{w} {}.", plural(w, "warning", "warnings")),
        (b, 0) => format!("{b} {} to fix.", plural(b, "problem", "problems")),
        (b, w) => format!(
            "{b} {} and {w} {}.",
            plural(b, "problem", "problems"),
            plural(w, "warning", "warnings")
        ),
    }
}

/// Waktu lokal `YYYY-MM-DD HH:MM` dari detik Unix dan selisih zona (detik).
pub fn format_time(unix: u64, offset_secs: i64) -> String {
    let t = unix as i64 + offset_secs;
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    // Algoritma "civil from days" (Howard Hinnant), kalender Gregorius.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60
    )
}

fn kind_title(k: SnapshotKind) -> &'static str {
    match k {
        SnapshotKind::Auto => "Automatic",
        SnapshotKind::Manual => "Manual",
        SnapshotKind::PreInstall => "Before install (locked)",
        SnapshotKind::LastGood => "Last good (locked)",
    }
}

fn item_name(k: ItemKind) -> Option<&'static str> {
    Some(match k {
        ItemKind::Meta => return None,
        ItemKind::ActiveConfig => "active settings",
        ItemKind::PresetLibrary => "presets",
        ItemKind::AppSettings => "app settings",
        ItemKind::ApoDll => "DLL APO",
        ItemKind::MicGain => "mic gain",
        ItemKind::ApoRegistration => "APO registration",
    })
}

fn size_text(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// Hasil membaca folder cadangan.
#[derive(Debug)]
pub enum Backups {
    /// Folder `backups` belum ada (belum terpasang).
    NotInstalled,
    /// Akun ini tidak boleh membaca folder itu.
    Denied,
    Failed(String),
    Listed(Vec<SnapshotInfo>),
}

/// Judul dan isi bila daftar kosong; `None` bila ada baris untuk ditampilkan.
pub fn backup_empty(b: &Backups) -> Option<(String, String)> {
    let (t, d) = match b {
        Backups::NotInstalled => (
            "No backups yet".to_string(),
            "The first backup is made when MicStudio is installed (before install, locked)."
                .to_string(),
        ),
        Backups::Denied => (
            "Backups cannot be read".to_string(),
            "This account is not allowed to read ProgramData\\MicStudio\\backups.".to_string(),
        ),
        Backups::Failed(e) => ("Failed to read backups".to_string(), e.clone()),
        Backups::Listed(l) if l.is_empty() => (
            "No backups yet".to_string(),
            "The backup folder is empty. Restore or reinstall as admin if this is unexpected."
                .to_string(),
        ),
        Backups::Listed(_) => return None,
    };
    Some((t, d))
}

/// Pemeriksaan tidak bisa dijalankan sama sekali.
pub fn status_failed(why: &str) -> Vec<Row> {
    vec![row(
        "Checks failed",
        format!("{why}. Run MicStudio --status as admin for details."),
        Tone::Warn,
    )]
}

/// Baris daftar cadangan (urutan dari `BackupStore::list`: terbaru dulu).
pub fn backup_rows(list: &[SnapshotInfo], offset_secs: i64) -> Vec<Row> {
    list.iter()
        .map(|s| match &s.meta {
            Some(m) => {
                let items: Vec<&str> = s.items.iter().filter_map(|k| item_name(*k)).collect();
                let mut note = format!(
                    "{}. Contents: {}. {}.",
                    format_time(m.created_unix, offset_secs),
                    if items.is_empty() {
                        "-".into()
                    } else {
                        items.join(", ")
                    },
                    size_text(s.size)
                );
                if !m.reason.is_empty() {
                    note = format!("{note} {}", m.reason);
                }
                row(
                    kind_title(m.kind),
                    note,
                    if m.kind.is_locked() {
                        Tone::Good
                    } else {
                        Tone::Muted
                    },
                )
            }
            None => row(
                "Damaged",
                format!("{} failed verification and cannot be restored.", s.name),
                Tone::Bad,
            ),
        })
        .collect()
}

/// Kesiapan profil Kualitas di PC ini (D60): hasil pemeriksaan yang sama
/// dengan APO sebelum memuat model DeepFilterNet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QualityCheck {
    /// Belum diperiksa atau siap dipakai: tanpa catatan.
    Ready,
    /// CPU tanpa AVX2/FMA/F16C.
    NoCpu,
    /// Berkas model tidak ada atau tak terbaca.
    Missing,
    /// Berkas model tidak sama dengan yang dikirim pemasang.
    Damaged,
    /// Lokasi pemasangan tidak diketahui.
    Unknown,
}

/// Catatan di bawah pilihan profil; kosong bila Kualitas bisa dipakai.
pub fn quality_note(q: &QualityCheck) -> String {
    let why = match q {
        QualityCheck::Ready => return String::new(),
        QualityCheck::NoCpu => "this CPU lacks AVX2/FMA/F16C",
        QualityCheck::Missing => {
            "the noise model file is missing. Reinstall MicStudio to restore it"
        }
        QualityCheck::Damaged => {
            "the noise model file is damaged or changed. Reinstall MicStudio to restore it"
        }
        QualityCheck::Unknown => "the install folder could not be found",
    };
    format!("Quality is not available on this PC: {why}. Eco (RNNoise) is used instead.")
}

#[cfg(test)]
mod tests {

    #[test]
    fn quality_note_only_when_unavailable() {
        assert_eq!(quality_note(&QualityCheck::Ready), "");
        for q in [
            QualityCheck::NoCpu,
            QualityCheck::Missing,
            QualityCheck::Damaged,
            QualityCheck::Unknown,
        ] {
            let n = quality_note(&q);
            assert!(n.starts_with("Quality is not available"), "{n}");
            assert!(n.ends_with("Eco (RNNoise) is used instead."), "{n}");
        }
        assert!(quality_note(&QualityCheck::Damaged).contains("Reinstall"));
    }
    use super::*;
    use micstudio_app::install::Endpoint;

    fn ep(id: &str, name: &str) -> Endpoint {
        Endpoint {
            id: id.into(),
            friendly_name: name.into(),
        }
    }

    fn on(name: &str) -> Mics {
        Mics {
            installed: true,
            current: Some(ep("ep", name)),
            ..Mics::default()
        }
    }

    /// Mic default Windows adalah `name`, tempat MicStudio tidak terpasang.
    fn uncovered(name: &str, add: AddMic) -> Mics {
        Mics {
            installed: true,
            unplugged: vec!["HyperX".into()],
            uncovered_default: Some((ep("ear", name), add)),
            ..Mics::default()
        }
    }

    #[test]
    fn healthy_install_shows_every_check_green() {
        let rows = status_rows(&[], &on("Headset Microphone (EarPods)"));
        assert_eq!(
            rows[0].title,
            "APO installed on Headset Microphone (EarPods)"
        );
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|r| r.tone == Tone::Good));
        assert_eq!(status_summary(&rows), "All checks passed.");
    }

    #[test]
    fn not_installed_is_a_single_neutral_row() {
        let rows = status_rows(&[Issue::NotInstalled], &Mics::default());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tone, Tone::Muted);
        assert_eq!(status_summary(&rows), "");
    }

    #[test]
    fn problems_name_the_fix() {
        let rows = status_rows(
            &[
                Issue::RegistrationMissing("ep".into()),
                Issue::ApoDisabledByGuard,
                Issue::ActiveConfigInvalid("rusak".into()),
                Issue::RegisteredOnOtherEndpoint("r1".into()),
            ],
            &on("Mic"),
        );
        assert_eq!(rows[0].tone, Tone::Bad);
        assert!(rows[0].note.contains("--install"));
        assert_eq!(rows[1].tone, Tone::Warn);
        assert!(rows[1].note.contains("r1"));
        assert!(rows[2].note.contains("--repair"));
        assert_eq!(rows[3].tone, Tone::Warn);
        assert_eq!(status_summary(&rows), "2 problems and 2 warnings.");
    }

    #[test]
    fn unsupported_format_is_never_green() {
        let rows = status_rows(
            &[Issue::FormatUnsupported {
                id: "ep".into(),
                name: "Mic".into(),
                rate: 47_000,
                channels: 2,
            }],
            &on("Mic"),
        );
        assert!(rows
            .iter()
            .any(|r| r.tone == Tone::Warn && r.note.contains("47000 Hz")));
        assert_ne!(status_summary(&rows), "All checks passed.");
    }

    #[test]
    fn absent_headset_is_a_warning_not_a_failure() {
        let rows = status_rows(&[Issue::EndpointAbsent("ep".into())], &Mics::default());
        assert_eq!(rows[0].tone, Tone::Warn);
    }

    /// Laporan pengguna 2026-12-22: HyperX dicabut, EarPods dipakai.
    #[test]
    fn swapped_headset_names_both_mics_and_offers_to_add() {
        let issues = [Issue::EndpointAbsent("hx".into())];
        let m = uncovered("EarPods", AddMic::Possible);
        let c = mic_card(&issues, &m);
        assert!(!c.ready);
        assert_eq!(c.name, "Mic not connected");
        assert_eq!(
            c.note,
            "MicStudio is on HyperX. Windows is using EarPods, without effects."
        );
        assert_eq!(c.add.as_ref().unwrap().0, "ear");
        let rows = status_rows(&issues, &m);
        assert!(rows[0].note.contains("HyperX"));
        assert!(rows[1].title.contains("EarPods") && rows[1].tone == Tone::Warn);

        let c = mic_card(&issues, &uncovered("Realtek", AddMic::ForeignEffect));
        assert_eq!(c.add, None);
        assert!(!c.ready);
    }

    #[test]
    fn effects_are_never_reported_ready_when_blocked() {
        assert!(mic_card(&[], &on("Mic")).ready);
        for i in [
            Issue::EnhancementsOff("ep".into()),
            Issue::RegistrationMissing("ep".into()),
            Issue::ComServerMissing,
            Issue::GuardDirMissing,
            Issue::ApoDisabledByGuard,
            Issue::NotInstalled,
            Issue::InstallStateCorrupt,
        ] {
            assert!(
                !mic_card(std::slice::from_ref(&i), &on("Mic")).ready,
                "{i:?}"
            );
            let rows = status_rows(&[i], &on("Mic"));
            assert_ne!(status_summary(&rows), "All checks passed.");
        }
        // Masalah di mic lain tidak menandai mic yang sedang dipakai.
        assert!(mic_card(&[Issue::EnhancementsOff("x".into())], &on("Mic")).ready);
        let format = |id: &str| Issue::FormatUnsupported {
            id: id.into(),
            name: "Webcam".into(),
            rate: 47_000,
            channels: 2,
        };
        assert!(mic_card(&[format("x")], &on("Mic")).ready);
        assert!(!mic_card(&[format("ep")], &on("Mic")).ready);
        assert!(status_rows(&[format("x")], &on("Mic"))
            .iter()
            .any(|r| r.note.starts_with("Webcam:")));
        assert!(!mic_card_unknown().ready);
    }

    /// Mic terpasang tersambung, tetapi Windows memakai mic lain sebagai
    /// default: keterangan saja (aplikasi bisa memilih mic sendiri).
    #[test]
    fn other_default_mic_is_information_when_ours_is_connected() {
        let m = Mics {
            current: Some(ep("hx", "HyperX")),
            unplugged: vec![],
            ..uncovered("Webcam", AddMic::Possible)
        };
        let c = mic_card(&[], &m);
        assert!(c.ready && c.add.is_some() && c.note.contains("Webcam"));
        assert_eq!(status_summary(&status_rows(&[], &m)), "All checks passed.");
    }

    #[test]
    fn device_card_never_names_a_fixed_headset() {
        assert_eq!(mic_card(&[], &on("EarPods")).name, "EarPods");
        assert_eq!(
            mic_card(&[Issue::NotInstalled], &Mics::default()).name,
            "No mic set up"
        );
        let c = mic_card(&[Issue::EndpointAbsent("ep".into())], &Mics::default());
        assert_eq!(
            (c.name.as_str(), c.note.as_str()),
            ("Mic not connected", "Plug in the headset.")
        );
        for i in [Issue::EndpointAbsent("ep".into()), Issue::ComServerMissing] {
            for r in status_rows(&[i], &Mics::default()) {
                assert!(!r.title.contains("Cloud"), "{}", r.title);
            }
        }
    }

    /// "not added" hanya bila memang gagal terpasang.
    #[test]
    fn add_result_is_reported_as_it_happened() {
        assert_eq!(add_mic_message(&Ok(AddOutcome::Added)), "");
        assert!(add_mic_message(&Ok(AddOutcome::AudioNotRestarted)).contains("was added"));
        assert!(!add_mic_message(&Ok(AddOutcome::StillRunning)).contains("not added"));
        assert!(add_mic_message(&Err("x".into())).contains("not added: x"));
    }

    #[test]
    fn damaged_record_advice_uninstalls_first() {
        let n = &status_rows(&[Issue::InstallStateCorrupt], &Mics::default())[0].note;
        assert!(n.find("--uninstall").unwrap() < n.find("--install").unwrap());
    }

    #[test]
    fn audio_errors_are_plain_sentences() {
        let t = audio_error("(0x88890004)");
        assert!(t.contains("disconnected") && !t.contains("0x"));
        assert!(audio_error("Access is denied. (0x80070005)").contains("Privacy"));
        assert!(audio_error("aneh (0x1)").contains("0x1"));
    }

    #[test]
    fn empty_backup_states_explain_themselves() {
        assert!(backup_empty(&Backups::NotInstalled).is_some());
        assert!(backup_empty(&Backups::Listed(Vec::new())).is_some());
        let (t, _) = backup_empty(&Backups::Denied).unwrap();
        assert_eq!(t, "Backups cannot be read");
        let one = SnapshotInfo {
            name: "x.mss".into(),
            size: 1,
            meta: None,
            items: vec![],
        };
        assert!(backup_empty(&Backups::Listed(vec![one])).is_none());
        assert_eq!(status_failed("x")[0].tone, Tone::Warn);
    }

    #[test]
    fn time_formatting() {
        assert_eq!(format_time(0, 0), "1970-01-01 00:00");
        // 2026-12-02 07:30 UTC = 14:30 WIB (UTC+7).
        assert_eq!(format_time(1_796_196_600, 7 * 3600), "2026-12-02 14:30");
        assert_eq!(format_time(951_782_400, 0), "2000-02-29 00:00");
    }

    #[test]
    fn backup_rows_describe_kind_and_contents() {
        let meta = backup::store::Meta {
            format: "micstudio-snapshot-meta".into(),
            version: 1,
            created_unix: 0,
            kind: SnapshotKind::LastGood,
            reason: "uji".into(),
            app_version: "0.1.0".into(),
        };
        let rows = backup_rows(
            &[
                SnapshotInfo {
                    name: "last-good.mss".into(),
                    size: 2048,
                    meta: Some(meta),
                    items: vec![
                        ItemKind::Meta,
                        ItemKind::ActiveConfig,
                        ItemKind::ApoRegistration,
                    ],
                },
                SnapshotInfo {
                    name: "snap-0000000001.mss".into(),
                    size: 10,
                    meta: None,
                    items: vec![],
                },
            ],
            0,
        );
        assert_eq!(rows[0].title, "Last good (locked)");
        assert_eq!(
            rows[0].note,
            "1970-01-01 00:00. Contents: active settings, APO registration. 2 KB. uji"
        );
        assert_eq!(rows[1].tone, Tone::Bad);
        assert!(rows[1].note.contains("snap-0000000001.mss"));
    }
}
