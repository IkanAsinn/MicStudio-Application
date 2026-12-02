//! Isi layar Status dan Cadangan (portabel, diuji di Linux).
//!
//! Jendela berjalan tanpa admin, jadi kedua layar hanya **membaca**: hasil
//! health check (`micstudio_app::health`) dan daftar cadangan di
//! `ProgramData\MicStudio\backups`. Perbaikan dan pemulihan butuh admin;
//! layar menyebut perintahnya.

use backup::{ItemKind, SnapshotInfo, SnapshotKind};
use micstudio_app::health::Issue;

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

fn row(title: &str, note: impl Into<String>, tone: Tone) -> Row {
    Row {
        title: title.into(),
        note: note.into(),
        tone,
    }
}

/// `--install` pada pemasangan yang setengah hilang memperbaikinya. SID
/// disebut agar folder setelan tetap milik akun ini, bukan akun admin.
const FIX_INSTALL: &str =
    "Perbaiki sebagai admin: MicStudio.exe --install --user-sid <SID akun ini> --restart-audio.";

/// Baris pemeriksaan dari hasil health check. Setiap pemeriksaan selalu
/// tampil (hijau bila lolos), agar jelas apa saja yang diperiksa.
pub fn status_rows(issues: &[Issue]) -> Vec<Row> {
    if issues.contains(&Issue::NotInstalled) {
        return vec![row(
            "Mic Studio belum terpasang",
            "APO belum didaftarkan di mic. Pasang sebagai admin: MicStudio.exe --install.",
            Tone::Muted,
        )];
    }
    if issues.contains(&Issue::InstallStateCorrupt) {
        return vec![row(
            "Catatan pemasangan rusak",
            format!("install.json tidak terbaca. {FIX_INSTALL}"),
            Tone::Bad,
        )];
    }
    let mut out = Vec::new();

    let absent = issues.iter().find_map(|i| match i {
        Issue::EndpointAbsent(id) => Some(id.clone()),
        _ => None,
    });
    let missing = issues
        .iter()
        .any(|i| matches!(i, Issue::RegistrationMissing(_)));
    let com = issues.contains(&Issue::ComServerMissing);
    out.push(if let Some(id) = absent {
        row(
            "Mic Cloud 3 tidak terhubung",
            format!("Endpoint yang dipasangi tidak aktif ({id}). Colokkan headset."),
            Tone::Warn,
        )
    } else if missing || com {
        let what = match (missing, com) {
            (true, true) => "Registrasi efek dan server COM hilang",
            (true, false) => "Registrasi efek di mic hilang, mis. setelah update driver",
            _ => "Server COM APO hilang",
        };
        row(
            "APO tidak ditemukan di mic Cloud 3",
            format!("{what}. Mic tetap berfungsi, tanpa efek. {FIX_INSTALL}"),
            Tone::Bad,
        )
    } else {
        row(
            "APO terpasang di Cloud 3",
            "Efek endpoint terdaftar dan server COM ada.",
            Tone::Good,
        )
    });

    let others: Vec<&str> = issues
        .iter()
        .filter_map(|i| match i {
            Issue::RegisteredOnOtherEndpoint(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    out.push(if others.is_empty() {
        row(
            "Hanya di satu endpoint",
            "APO tidak terdaftar di perangkat lain.",
            Tone::Good,
        )
    } else {
        row(
            "APO terdaftar di perangkat lain",
            format!(
                "{} (APO menolak berjalan di sana). Bersihkan sebagai admin: MicStudio.exe --uninstall, lalu --install.",
                others.join(", ")
            ),
            Tone::Warn,
        )
    });

    out.push(if issues.contains(&Issue::GuardDirMissing) {
        row(
            "Folder penanda hilang",
            format!("APO selalu melewatkan suara tanpa efek. {FIX_INSTALL}"),
            Tone::Bad,
        )
    } else if issues.contains(&Issue::ApoDisabledByGuard) {
        row(
            "Efek dinonaktifkan otomatis",
            "APO gagal dimulai berulang kali, jadi dimatikan demi keamanan. Setelah penyebabnya beres, jalankan sebagai admin: MicStudio.exe --repair, lalu cabut-pasang headset.",
            Tone::Bad,
        )
    } else {
        row(
            "Mode fail-open siap",
            "Bila APO gagal berulang atau setelan rusak, suara dilewatkan tanpa efek.",
            Tone::Good,
        )
    });

    out.push(
        match issues.iter().find_map(|i| match i {
            Issue::ActiveConfigInvalid(why) => Some(why.clone()),
            _ => None,
        }) {
            Some(why) => row(
                "Setelan aktif tidak terbaca",
                format!("Efek mati ({why}). Ubah setelan apa pun untuk menulis ulang."),
                Tone::Warn,
            ),
            None => row(
                "Setelan aktif terbaca",
                "Dibaca APO dari ProgramData\\MicStudio\\user\\active.json.",
                Tone::Good,
            ),
        },
    );
    out
}

/// Ringkasan satu baris untuk judul layar Status.
pub fn status_summary(rows: &[Row]) -> String {
    let bad = rows.iter().filter(|r| r.tone == Tone::Bad).count();
    let warn = rows.iter().filter(|r| r.tone == Tone::Warn).count();
    match (bad, warn) {
        (0, 0) if rows.iter().all(|r| r.tone == Tone::Good) => "Semua pemeriksaan lolos.".into(),
        (0, 0) => String::new(),
        (0, w) => format!("{w} peringatan."),
        (b, 0) => format!("{b} masalah perlu diperbaiki."),
        (b, w) => format!("{b} masalah dan {w} peringatan."),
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
        SnapshotKind::Auto => "Otomatis",
        SnapshotKind::Manual => "Manual",
        SnapshotKind::PreInstall => "Sebelum pemasangan (dikunci)",
        SnapshotKind::LastGood => "Terakhir baik (dikunci)",
    }
}

fn item_name(k: ItemKind) -> Option<&'static str> {
    Some(match k {
        ItemKind::Meta => return None,
        ItemKind::ActiveConfig => "setelan aktif",
        ItemKind::PresetLibrary => "preset",
        ItemKind::AppSettings => "pengaturan",
        ItemKind::ApoDll => "DLL APO",
        ItemKind::MicGain => "gain mic",
        ItemKind::ApoRegistration => "registrasi APO",
    })
}

fn size_text(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0)).replace('.', ",")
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
            "Belum ada cadangan".to_string(),
            "Cadangan pertama dibuat saat Mic Studio dipasang (sebelum pemasangan, dikunci).".to_string(),
        ),
        Backups::Denied => (
            "Cadangan tidak bisa dibaca".to_string(),
            "Akun ini tidak diizinkan membaca ProgramData\\MicStudio\\backups.".to_string(),
        ),
        Backups::Failed(e) => ("Cadangan gagal dibaca".to_string(), e.clone()),
        Backups::Listed(l) if l.is_empty() => (
            "Belum ada cadangan".to_string(),
            "Folder cadangan kosong. Pulihkan atau pasang ulang sebagai admin bila ini tidak terduga.".to_string(),
        ),
        Backups::Listed(_) => return None,
    };
    Some((t, d))
}

/// Pemeriksaan tidak bisa dijalankan sama sekali.
pub fn status_failed(why: &str) -> Vec<Row> {
    vec![row(
        "Pemeriksaan gagal",
        format!("{why}. Jalankan MicStudio.exe --status sebagai admin untuk rincian."),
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
                    "{}. Isi: {}. {}.",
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
                "Rusak",
                format!(
                    "{} tidak lolos pemeriksaan dan tidak bisa dipulihkan.",
                    s.name
                ),
                Tone::Bad,
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_install_shows_every_check_green() {
        let rows = status_rows(&[]);
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|r| r.tone == Tone::Good));
        assert_eq!(status_summary(&rows), "Semua pemeriksaan lolos.");
    }

    #[test]
    fn not_installed_is_a_single_neutral_row() {
        let rows = status_rows(&[Issue::NotInstalled]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tone, Tone::Muted);
        assert_eq!(status_summary(&rows), "");
    }

    #[test]
    fn problems_name_the_fix() {
        let rows = status_rows(&[
            Issue::RegistrationMissing("ep".into()),
            Issue::ApoDisabledByGuard,
            Issue::ActiveConfigInvalid("rusak".into()),
            Issue::RegisteredOnOtherEndpoint("r1".into()),
        ]);
        assert_eq!(rows[0].tone, Tone::Bad);
        assert!(rows[0].note.contains("--install"));
        assert_eq!(rows[1].tone, Tone::Warn);
        assert!(rows[1].note.contains("r1"));
        assert!(rows[2].note.contains("--repair"));
        assert_eq!(rows[3].tone, Tone::Warn);
        assert_eq!(status_summary(&rows), "2 masalah dan 2 peringatan.");
    }

    #[test]
    fn absent_headset_is_a_warning_not_a_failure() {
        let rows = status_rows(&[Issue::EndpointAbsent("ep".into())]);
        assert_eq!(rows[0].tone, Tone::Warn);
    }

    #[test]
    fn empty_backup_states_explain_themselves() {
        assert!(backup_empty(&Backups::NotInstalled).is_some());
        assert!(backup_empty(&Backups::Listed(Vec::new())).is_some());
        let (t, _) = backup_empty(&Backups::Denied).unwrap();
        assert_eq!(t, "Cadangan tidak bisa dibaca");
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
        assert_eq!(rows[0].title, "Terakhir baik (dikunci)");
        assert_eq!(
            rows[0].note,
            "1970-01-01 00:00. Isi: setelan aktif, registrasi APO. 2 KB. uji"
        );
        assert_eq!(rows[1].tone, Tone::Bad);
        assert!(rows[1].note.contains("snap-0000000001.mss"));
    }
}
