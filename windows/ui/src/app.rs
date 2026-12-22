//! Aplikasi MicStudio: tray dan jendela Slint (hanya Windows). **BELUM
//! DIUJI DI WINDOWS** kecuali dicatat di PROGRESS.md.
//!
//! Satu proses per sesi login (D46). Tray hidup selama aplikasi berjalan;
//! jendela dibuat saat dibuka dan dilepas saat ditutup (PLAN.md: RAM kecil
//! saat jendela tertutup). Keduanya mengubah setelan lewat
//! [`Controller`], yang menulis `ProgramData\MicStudio\user\active.json`
//! (D42); APO menerapkannya saat stream berjalan (D34).
//!
//! Slider ditulis setelah jeda singkat agar tidak menulis puluhan kali per
//! detik. Bila MicStudio belum terpasang, perubahan tetap di memori sebagai
//! pratinjau. Bila akun ini tidak diberi hak atau penulisan gagal, tampilan
//! kembali ke setelan yang terakhir diketahui ada di berkas (D44). Bilah
//! status dan tooltip tray menjelaskan keadaannya.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use preset::schema::{Compressor, Preset};
use preset::settings::Profile;
use slint::{
    CloseRequestResponse, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel,
};

use crate::controller::{Commit, Controller};
use crate::gain;
use crate::launch::Launch;
use crate::model::{self, Plot};
use crate::screens::{self, Backups, MicCard, QualityCheck, Row};
use crate::store::Link;
use crate::tray::{self, Action, Menu, Tray};
use micstudio_app::win::meter::LevelMeter;
use micstudio_app::win::monitor::Monitor;

slint::include_modules!();

/// Ruang relatif untuk posisi titik dan label (0..1 setelah dibagi).
const PLOT: Plot = Plot {
    width: 1000.0,
    height: 1000.0,
};
const CURVE_POINTS: usize = 160;
/// Jeda tulis setelah slider terakhir digeser.
const SLIDER_DELAY: Duration = Duration::from_millis(300);

/// Tingkat kompresor di slider (D6): 0 mati, 1 ringan, 2 sedang, 3 kuat.
const COMP_LABELS: [&str; 4] = ["Off", "Light", "Medium", "Strong"];

fn comp_level(c: &Compressor) -> usize {
    if !c.enabled {
        0
    } else if c.ratio <= 2.5 {
        1
    } else if c.ratio <= 4.5 {
        2
    } else {
        3
    }
}

fn apply_comp_level(c: &mut Compressor, level: usize) {
    let (enabled, threshold_db, ratio) = match level {
        0 => (false, c.threshold_db, c.ratio),
        1 => (true, -18.0, 2.0),
        2 => (true, -20.0, 3.0),
        _ => (true, -26.0, 6.0),
    };
    c.enabled = enabled;
    c.threshold_db = threshold_db;
    c.ratio = ratio;
}

type Shared = Rc<RefCell<Controller>>;

/// Keadaan proses. Tidak pernah dipinjam selama loop pesan berjalan di
/// luar fungsi di bawah (callback Slint dan tray memakai `try_borrow`).
struct App {
    ctrl: Shared,
    timer: Rc<Timer>,
    window: Option<AppWindow>,
    tray: Option<Tray>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Ukuran area grafik jendela (piksel logis, dari Slint).
    static PLOT_SIZE: Cell<Plot> = const { Cell::new(Plot { width: 0.0, height: 0.0 }) };
    /// Aksi tray yang menunggu dijalankan di luar prosedur jendela Win32.
    static ACTIONS: RefCell<VecDeque<Action>> = const { RefCell::new(VecDeque::new()) };
    /// Titik EQ yang sedang diseret.
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
    /// Dengar mic secara langsung (D55); berhenti saat jendela ditutup.
    static MONITOR: RefCell<Option<Monitor>> = const { RefCell::new(None) };
    /// Pemeriksa berkala: monitor berhenti sendiri (mis. perangkat dicabut).
    static MONITOR_WATCH: Timer = Timer::default();
    /// Meter level mic; dibuka hanya selama halaman Noise and Gate terlihat.
    static METER: RefCell<Option<LevelMeter>> = const { RefCell::new(None) };
    /// Meter gagal dibuka; dicoba lagi saat halaman dibuka ulang.
    static METER_FAILED: Cell<bool> = const { Cell::new(false) };
    static METER_TIMER: Timer = Timer::default();
    /// Mic sedang dibuka di thread latar (meter; "Listen to mic").
    static METER_OPENING: Cell<bool> = const { Cell::new(false) };
    static LISTEN_OPENING: Cell<bool> = const { Cell::new(false) };
    /// Naik setiap pembukaan dibatalkan: hasil yang terlambat dibuang.
    static METER_GEN: Cell<u64> = const { Cell::new(0) };
    static LISTEN_GEN: Cell<u64> = const { Cell::new(0) };
    /// Pemeriksaan diminta lagi saat yang lama masih berjalan.
    static RECHECK: Cell<bool> = const { Cell::new(false) };
    /// Mic yang ditawarkan tombol "Add this mic" (id endpoint).
    static ADD_MIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Interval gambar meter (sekitar 30 kali per detik).
const METER_TICK: Duration = Duration::from_millis(33);
/// Turun penuh dalam sekitar 1,5 detik.
const METER_FALL: f32 = 0.022;

/// Jarak maksimum (piksel) dari titik EQ agar tekanan dianggap mengenainya.
const NODE_HIT_RADIUS: f32 = 14.0;

/// Seretan titik EQ: band, nilainya saat ditekan, dan posisi tekan (pecahan
/// grafik). Gerakan dihitung relatif agar titik tidak melompat ke penunjuk.
#[derive(Clone, Copy)]
struct Drag {
    band: usize,
    start: preset::schema::Band,
    x0: f32,
    y0: f32,
    moved: bool,
}

/// Lokasi yang sama dengan pemasang dan APO: known folder ProgramData, bukan
/// variabel lingkungan.
fn active_path() -> Option<PathBuf> {
    let p = micstudio_app::paths::system_paths()?;
    Some(micstudio_apo::ffi::active_path(&p.data_dir))
}

/// Jeda autostart dari `settings.json` (PLAN.md: 10-15 detik), dibatasi.
fn autostart_delay() -> Duration {
    let settings = micstudio_app::paths::system_paths()
        .and_then(|p| {
            preset::fsio::read_limited_nofollow(
                &p.data_dir.join("settings.json"),
                preset::settings::MAX_SETTINGS_BYTES,
            )
            .ok()
        })
        .and_then(|b| preset::settings::parse_settings(&b).ok())
        .unwrap_or_default();
    Duration::from_secs(micstudio_app::autostart::startup_delay_secs(
        &settings, true,
    ))
}

// ---------------------------------------------------------------- tampilan

/// Kurva digambar dalam piksel area grafik: Slint menskalakan `viewbox`
/// secara seragam, jadi ruang tetap 1000x1000 akan terlihat menyempit.
fn refresh_curve(ui: &AppWindow, p: &Preset) {
    let plot = PLOT_SIZE.get();
    if plot.width >= 1.0 && plot.height >= 1.0 {
        let curve = model::eq_curve(p, plot, CURVE_POINTS);
        ui.set_curve(SharedString::from(curve.commands));
    }
}

/// Daftar preset jendela: bawaan lalu milik pengguna (D54).
fn refresh_presets(ui: &AppWindow, c: &Controller) {
    let items: Vec<PresetItem> = c
        .preset_names()
        .into_iter()
        .enumerate()
        .map(|(i, name)| PresetItem {
            id: i.to_string().into(),
            name: name.into(),
            user: i >= c.builtins.len(),
        })
        .collect();
    ui.set_presets(ModelRc::new(VecModel::from(items)));
}

fn refresh_equalizer(ui: &AppWindow, c: &Controller) {
    let p = &c.current;
    ui.set_selected_preset(c.selected_preset().map_or(-1, |i| i as i32));
    ui.set_eq_edited(c.eq_edited());
    ui.set_ab_active(c.ab_state().is_some());
    ui.set_ab_listening_b(c.ab_state().unwrap_or(false));
    let curve = model::eq_curve(p, PLOT, 2);
    ui.set_preset_name(SharedString::from(p.name.as_str()));
    refresh_curve(ui, p);
    let nodes: Vec<NodeData> = curve
        .nodes
        .iter()
        .map(|n| NodeData {
            x: n.x / PLOT.width,
            y: n.y / PLOT.height,
            band: n.band as i32,
        })
        .collect();
    ui.set_nodes(ModelRc::new(VecModel::from(nodes)));
    let cards: Vec<BandCardData> = model::band_cards(p)
        .into_iter()
        .map(|c| BandCardData {
            title: c.title.into(),
            kind: c.kind.into(),
            freq: c.freq.into(),
            detail: c.detail.into(),
            gain: c.gain.into(),
            q: c.q.into(),
            band: c.band.map_or(-1, |b| b as i32),
        })
        .collect();
    ui.set_cards(ModelRc::new(VecModel::from(cards)));
    refresh_tooltip(ui, p);
}

fn refresh_tooltip(ui: &AppWindow, p: &Preset) {
    let sel = ui.get_selected_band();
    let band = usize::try_from(sel).ok().and_then(|i| p.eq.get(i));
    let (title, detail) = match band {
        Some(b) => {
            let card = model::band_cards(&Preset {
                high_pass: Default::default(),
                eq: vec![*b],
                ..p.clone()
            });
            let c = &card[card.len() - 1];
            let gain = model::signed(b.gain_db, 1);
            (
                format!("{}, {gain} dB", c.freq),
                format!("{}, {}", c.kind, model::q_label(b.q)),
            )
        }
        None => (String::new(), String::new()),
    };
    ui.set_tooltip_title(title.into());
    ui.set_tooltip_detail(detail.into());
}

fn refresh_dynamics(ui: &AppWindow, p: &Preset) {
    ui.set_gate_on(p.gate.enabled);
    ui.set_gate_db(p.gate.threshold_db);
    ui.set_ns_on(p.noise.enabled);
    ui.set_ns_percent(p.noise.strength * 100.0);
    let level = comp_level(&p.compressor);
    ui.set_comp_level(level as f32);
    ui.set_comp_text(COMP_LABELS[level].into());
}

fn show_link(ui: &AppWindow, link: &Link) {
    let (ok, text) = link.status();
    ui.set_link_ok(ok);
    ui.set_link_text(text.into());
}

/// Tampilkan seluruh keadaan (jendela dibuka, atau setelan dikembalikan).
fn show_all(ui: &AppWindow, c: &Controller) {
    ui.set_selected_band(-1);
    ui.set_effects_on(c.effects_on);
    ui.set_profile_quality(c.profile == Profile::Kualitas);
    refresh_equalizer(ui, c);
    refresh_dynamics(ui, &c.current);
    show_link(ui, &c.link);
}

fn tray_tip(c: &Controller) -> String {
    format!("MicStudio: {}", c.tray_status())
}

/// Perbarui tooltip tray (bila tray ada dan tidak sedang dipinjam).
fn update_tray(c: &Controller) {
    APP.with(|a| {
        if let Ok(a) = a.try_borrow() {
            if let Some(t) = a.as_ref().and_then(|a| a.tray.as_ref()) {
                t.set_state(&tray_tip(c), c.effects_active());
            }
        }
    });
}

/// Setelah menulis: gambar ulang semua bila dikembalikan, selain itu cukup
/// bilah status.
fn after_commit(ui: Option<&AppWindow>, c: &Controller, r: Commit) {
    if let Some(ui) = ui {
        match r {
            Commit::Reverted => show_all(ui, c),
            _ => show_link(ui, &c.link),
        }
    }
    update_tray(c);
}

/// Catat perubahan: langsung ditulis (`delay` = `None`, untuk klik) atau
/// setelah jeda (slider). Jeda dimulai ulang setiap ada perubahan baru.
fn changed(ui: &AppWindow, ctrl: &Shared, timer: &Timer, delay: Option<Duration>) {
    match delay {
        None => {
            timer.stop();
            let mut c = ctrl.borrow_mut();
            let r = c.commit();
            after_commit(Some(ui), &c, r);
        }
        Some(d) => {
            let weak = ui.as_weak();
            let ctrl = ctrl.clone();
            timer.start(TimerMode::SingleShot, d, move || {
                let mut c = ctrl.borrow_mut();
                let r = c.commit();
                after_commit(weak.upgrade().as_ref(), &c, r);
            });
        }
    }
}

// --------------------------------------------------------- status, cadangan

/// Hasil pemeriksaan di thread latar.
struct Checks {
    status: Vec<Row>,
    device: MicCard,
    backups: Backups,
    offset_secs: i64,
    /// Kesiapan profil Kualitas (D60).
    quality: QualityCheck,
}

/// Selisih zona waktu lokal saat ini (detik, termasuk musim panas).
fn local_offset_secs() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    // SAFETY: struktur keluaran milik kita.
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    let extra = match id {
        2 => tz.DaylightBias, // TIME_ZONE_ID_DAYLIGHT
        1 => tz.StandardBias, // TIME_ZONE_ID_STANDARD
        _ => 0,
    };
    -i64::from(tz.Bias + extra) * 60
}

/// Hanya membaca. `DirStorage::open` membuat folder bila belum ada, jadi
/// keberadaannya diperiksa dulu (aplikasi ini tidak membuat folder sistem).
fn list_backups(dir: &std::path::Path) -> Backups {
    use std::io::ErrorKind;
    let denied_or = |e: std::io::Error| match e.kind() {
        ErrorKind::PermissionDenied => Backups::Denied,
        _ => Backups::Failed(e.to_string()),
    };
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Backups::NotInstalled,
        Err(e) => return denied_or(e),
        Ok(m) if !m.is_dir() => return Backups::Failed("backups is not a folder".into()),
        Ok(_) => {}
    }
    let storage = match backup::DirStorage::open(dir) {
        Ok(s) => s,
        Err(e) => return denied_or(e),
    };
    match backup::BackupStore::new(storage, env!("CARGO_PKG_VERSION")).list() {
        Ok(l) => Backups::Listed(l),
        Err(backup::BackupError::Io(e)) => denied_or(e),
        Err(e) => Backups::Failed(e.to_string()),
    }
}

/// Mic yang dipasangi dan sedang tersambung, atau alasan untuk ditampilkan.
/// Bisa menunggu layanan audio: jangan panggil dari thread UI.
fn current_mic() -> Result<String, String> {
    match micstudio_app::win::mics::read() {
        Ok(m) => match m.current {
            Some(e) => Ok(e.id),
            None if m.installed => Err("No mic with MicStudio is connected.".into()),
            None => Err("MicStudio is not installed on a mic yet.".into()),
        },
        Err(e) => Err(screens::audio_error(&e.to_string())),
    }
}

/// Buka mic di thread latar (layanan audio yang lambat tidak boleh membekukan
/// jendela), lalu serahkan hasilnya ke `done` di thread UI.
fn open_mic<T: Send + 'static>(
    start: fn(&str) -> std::io::Result<T>,
    done: impl FnOnce(Result<T, String>) + Send + Clone + 'static,
) {
    let failed = done.clone();
    let spawned = std::thread::Builder::new()
        .name("micstudio-open-mic".into())
        .spawn(move || {
            let r = current_mic()
                .and_then(|id| start(&id).map_err(|e| screens::audio_error(&e.to_string())));
            let _ = slint::invoke_from_event_loop(move || done(r));
        });
    if let Err(e) = spawned {
        failed(Err(screens::audio_error(&e.to_string())));
    }
}

/// Mulai atau hentikan "Listen to mic". Gagal memulai ditampilkan di bawah
/// tombol; tidak ada yang ditulis ke disk.
fn toggle_listen(ui: &AppWindow) {
    if LISTEN_OPENING.get() || MONITOR.with(|m| m.borrow().is_some()) {
        stop_listen();
        ui.set_listening(false);
        ui.set_listen_note("".into());
        return;
    }
    LISTEN_OPENING.set(true);
    ui.set_listen_note("Starting...".into());
    let gen = LISTEN_GEN.get();
    let weak = ui.as_weak();
    open_mic(Monitor::start, move |r| {
        if LISTEN_GEN.get() != gen {
            return;
        }
        LISTEN_OPENING.set(false);
        if let Some(ui) = weak.upgrade() {
            listen_opened(&ui, r);
        }
    });
}

fn listen_opened(ui: &AppWindow, r: Result<Monitor, String>) {
    match r {
        Ok(m) => {
            MONITOR.with(|c| *c.borrow_mut() = Some(m));
            ui.set_listening(true);
            ui.set_listen_note("".into());
            let weak = ui.as_weak();
            MONITOR_WATCH.with(|t| {
                t.start(TimerMode::Repeated, Duration::from_millis(500), move || {
                    let stopped = MONITOR.with(|c| {
                        let mut c = c.borrow_mut();
                        let dead = c.as_ref().is_some_and(|m| !m.running());
                        if dead {
                            *c = None;
                        }
                        dead || c.is_none()
                    });
                    if stopped {
                        MONITOR_WATCH.with(|t| t.stop());
                        if let Some(ui) = weak.upgrade() {
                            ui.set_listening(false);
                            ui.set_listen_note(
                                "Listening stopped: the mic or output device changed.".into(),
                            );
                        }
                    }
                });
            });
        }
        Err(e) => {
            ui.set_listening(false);
            ui.set_listen_note(e.into());
        }
    }
}

/// Mulai menggerakkan meter (halaman Noise and Gate dibuka).
fn start_meter(ui: &AppWindow) {
    METER_FAILED.set(false);
    ui.set_meter_note("".into());
    let weak = ui.as_weak();
    METER_TIMER.with(|t| t.start(TimerMode::Repeated, METER_TICK, move || meter_tick(&weak)));
}

/// Tutup stream meter dan hentikan gambarnya.
fn stop_meter() {
    METER_TIMER.with(|t| t.stop());
    release_meter();
}

/// Lepas mic dan batalkan pembukaan yang masih berjalan.
fn release_meter() {
    METER_GEN.set(METER_GEN.get().wrapping_add(1));
    METER_OPENING.set(false);
    drop(METER.with(|m| m.borrow_mut().take()));
}

fn meter_opened(ui: &AppWindow, r: Result<LevelMeter, String>) {
    match r {
        Ok(m) => {
            let raw = m.has_input();
            METER.with(|c| *c.borrow_mut() = Some(m));
            ui.set_meter_in_available(raw);
            ui.set_meter_note(if raw {
                "".into()
            } else {
                "In: not available, this mic has no raw mode. Out: after effects. Yellow line: gate threshold.".into()
            });
        }
        Err(note) => {
            METER_FAILED.set(true);
            ui.set_meter_note(note.into());
        }
    }
}

fn meter_tick(weak: &slint::Weak<AppWindow>) {
    let Some(ui) = weak.upgrade() else {
        stop_meter();
        return;
    };
    if ui.get_page() != 1 {
        stop_meter();
        return;
    }
    // Jendela diminimalkan: lepas mic, buka lagi saat terlihat.
    if ui.window().is_minimized() || !ui.window().is_visible() {
        release_meter();
        ui.set_meter_in(0.0);
        ui.set_meter_out(0.0);
        return;
    }
    if METER.with(|m| m.borrow().is_none()) {
        if METER_FAILED.get() || METER_OPENING.replace(true) {
            return;
        }
        let gen = METER_GEN.get();
        let weak = weak.clone();
        open_mic(LevelMeter::start, move |r| {
            if METER_GEN.get() != gen {
                return;
            }
            METER_OPENING.set(false);
            if let Some(ui) = weak.upgrade() {
                meter_opened(&ui, r);
            }
        });
        return;
    }
    let peaks = METER.with(|m| {
        let mut m = m.borrow_mut();
        match m.as_ref() {
            Some(x) if x.running() => Some(x.take_peaks()),
            _ => {
                *m = None;
                None
            }
        }
    });
    match peaks {
        Some((input, output)) => {
            let i = input.map_or(0.0, model::meter_pos);
            ui.set_meter_in(model::meter_step(ui.get_meter_in(), i, METER_FALL));
            ui.set_meter_out(model::meter_step(
                ui.get_meter_out(),
                model::meter_pos(output),
                METER_FALL,
            ));
        }
        None => {
            METER_FAILED.set(true);
            ui.set_meter_in(0.0);
            ui.set_meter_out(0.0);
            ui.set_meter_note(
                "The meters stopped: the mic changed. Open this page again to retry.".into(),
            );
        }
    }
}

/// Hentikan "Listen to mic" (jendela ditutup atau aplikasi keluar).
fn stop_listen() {
    LISTEN_GEN.set(LISTEN_GEN.get().wrapping_add(1));
    LISTEN_OPENING.set(false);
    MONITOR_WATCH.with(|t| t.stop());
    drop(MONITOR.with(|m| m.borrow_mut().take()));
}

/// Hasil thread gain mic ke jendela (bila masih terbuka).
fn gain_report() -> gain::Report {
    Box::new(|g, set_value| {
        let _ = slint::invoke_from_event_loop(move || {
            APP.with(|a| {
                let Ok(a) = a.try_borrow() else {
                    return;
                };
                if let Some(ui) = a.as_ref().and_then(|app| app.window.as_ref()) {
                    show_mic_gain(ui, g, set_value);
                }
            });
        });
    })
}

fn show_mic_gain(ui: &AppWindow, g: model::MicGain, set_value: bool) {
    let (ready, percent, muted, note) = model::mic_gain_view(g);
    ui.set_mic_gain_ready(ready);
    ui.set_mic_gain_muted(muted);
    ui.set_mic_gain_note(note.into());
    if ready && set_value {
        ui.set_mic_gain(percent);
    }
}

/// Dijalankan di thread latar: COM (MTA) dan registry tidak menyentuh loop
/// Slint. Tidak ada yang ditulis.
fn run_checks() -> Checks {
    let offset_secs = local_offset_secs();
    let Some(p) = micstudio_app::paths::system_paths() else {
        return Checks {
            status: screens::status_failed("system folder unknown"),
            device: screens::mic_card_unknown(),
            backups: Backups::Failed("system folder unknown".into()),
            offset_secs,
            quality: QualityCheck::Unknown,
        };
    };
    let checked = micstudio_app::win::platform::WinPlatform::new().and_then(|pl| {
        let issues = micstudio_app::health::check(&pl, &p)?;
        let mics = micstudio_app::health::mics(&pl, &p, micstudio_apo::clsid::current())?;
        Ok((issues, mics))
    });
    let (status, device) = match checked {
        Ok((issues, mics)) => (
            screens::status_rows(&issues, &mics),
            screens::mic_card(&issues, &mics),
        ),
        Err(e) => (
            screens::status_failed(&e.to_string()),
            screens::mic_card_unknown(),
        ),
    };
    Checks {
        status,
        device,
        backups: list_backups(&p.backup_dir),
        offset_secs,
        quality: quality_check(&p.dll),
    }
}

/// Pemeriksaan yang sama dengan APO sebelum memuat model DeepFilterNet
/// (CPU, berkas di samping DLL, hash). Membaca sekitar 39 MB; thread latar.
fn quality_check(dll: &std::path::Path) -> QualityCheck {
    use micstudio_apo::model::{check_file, path_beside, ModelError};
    match check_file(&path_beside(dll)) {
        Ok(()) => QualityCheck::Ready,
        Err(ModelError::NoSimd) => QualityCheck::NoCpu,
        Err(ModelError::Read) => QualityCheck::Missing,
        Err(ModelError::Hash | ModelError::Parse(_)) => QualityCheck::Damaged,
        Err(ModelError::NoPath) => QualityCheck::Unknown,
    }
}

fn rows_model(rows: Vec<Row>) -> ModelRc<RowData> {
    let v: Vec<RowData> = rows
        .into_iter()
        .map(|r| RowData {
            title: r.title.into(),
            note: r.note.into(),
            tone: r.tone.code(),
        })
        .collect();
    ModelRc::new(VecModel::from(v))
}

fn show_checks(ui: &AppWindow, c: Checks) {
    ui.set_device_name(c.device.name.into());
    ui.set_device_note(c.device.note.into());
    ui.set_mic_ready(c.device.ready);
    let (id, note) = c.device.add.unzip();
    ADD_MIC.with(|a| *a.borrow_mut() = id);
    ui.set_add_mic_note(note.unwrap_or_default().into());
    ui.set_status_summary(screens::status_summary(&c.status).into());
    ui.set_quality_note(screens::quality_note(&c.quality).into());
    ui.set_status_rows(rows_model(c.status));
    match screens::backup_empty(&c.backups) {
        Some((title, body)) => {
            ui.set_backup_empty_title(title.into());
            ui.set_backup_empty_body(body.into());
            ui.set_backup_rows(rows_model(Vec::new()));
        }
        None => {
            if let Backups::Listed(l) = &c.backups {
                ui.set_backup_rows(rows_model(screens::backup_rows(l, c.offset_secs)));
            }
        }
    }
    ui.set_status_checking(false);
    if RECHECK.take() {
        start_checks(ui);
    }
}

/// Perangkat audio Windows berubah (headset dicabut, dipasang, atau mic
/// default berganti): perbarui kartu, gain, dan meter. Hanya bila jendela
/// terbuka.
fn devices_changed() {
    with_app(|app| {
        let Some(ui) = &app.window else { return };
        start_checks(ui);
        gain::read(gain_report);
        if ui.get_page() == 1 {
            stop_meter();
            start_meter(ui);
        }
    });
}

/// Satu thread pemantau perangkat per proses, dimulai saat jendela pertama
/// dibuka. Diam (tanpa polling) sampai Windows mengirim perubahan; rentetan
/// perubahan dari satu colokan digabung.
fn watch_devices() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    const SETTLE: Duration = Duration::from_millis(700);
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("micstudio-devices".into())
            .spawn(|| {
                let Ok(pl) = micstudio_app::win::platform::WinPlatform::new() else {
                    return;
                };
                let Ok((_watch, rx)) =
                    micstudio_app::win::notify::DeviceWatcher::start(pl.enumerator())
                else {
                    return;
                };
                while rx.recv().is_ok() {
                    while rx.recv_timeout(SETTLE).is_ok() {}
                    if slint::invoke_from_event_loop(devices_changed).is_err() {
                        return;
                    }
                }
            });
    });
}

/// Tombol "Add this mic": pemasang dijalankan sebagai admin di thread latar.
fn add_mic(ui: &AppWindow) {
    let Some(id) = ADD_MIC.with(|a| a.borrow().clone()) else {
        return;
    };
    if ui.get_adding_mic() {
        return;
    }
    // Layanan audio direstart: lepas mic lebih dulu.
    stop_listen();
    ui.set_listening(false);
    ui.set_listen_note("".into());
    ui.set_adding_mic(true);
    ui.set_add_mic_error("".into());
    let weak = ui.as_weak();
    let done = move |r: Result<micstudio_app::install::AddOutcome, String>| {
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_adding_mic(false);
            ui.set_add_mic_error(screens::add_mic_message(&r).into());
            devices_changed();
        });
    };
    let failed = done.clone();
    let spawned = std::thread::Builder::new()
        .name("micstudio-add-mic".into())
        .spawn(move || done(micstudio_app::win::mics::add(&id)));
    if let Err(e) = spawned {
        failed(Err(e.to_string()));
    }
}

/// Mulai pemeriksaan (jendela dibuka atau "Periksa ulang").
fn start_checks(ui: &AppWindow) {
    if ui.get_status_checking() {
        RECHECK.set(true);
        return;
    }
    ui.set_status_checking(true);
    let weak = ui.as_weak();
    let spawned = std::thread::Builder::new()
        .name("micstudio-checks".into())
        .spawn(move || {
            let c = run_checks();
            // Jendela sudah ditutup: hasil dibuang.
            let _ = weak.upgrade_in_event_loop(move |ui| show_checks(&ui, c));
        });
    if let Err(e) = spawned {
        show_checks(
            ui,
            Checks {
                status: screens::status_failed(&e.to_string()),
                device: screens::mic_card_unknown(),
                backups: Backups::Failed(e.to_string()),
                offset_secs: 0,
                quality: QualityCheck::Ready,
            },
        );
    }
}

// ------------------------------------------------------------------ jendela

fn build_window(ctrl: &Shared, timer: &Rc<Timer>) -> Result<AppWindow, slint::PlatformError> {
    let ui = AppWindow::new()?;
    {
        let mut c = ctrl.borrow_mut();
        c.load_user_presets(micstudio_app::paths::user_presets_dir());
        refresh_presets(&ui, &c);
    }
    let ticks: Vec<TickData> = model::freq_ticks(PLOT)
        .into_iter()
        .map(|(x, label)| TickData {
            x: x / PLOT.width,
            label: label.into(),
        })
        .collect();
    ui.set_ticks(ModelRc::new(VecModel::from(ticks)));
    show_all(&ui, &ctrl.borrow());

    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_select_preset(move |i| {
        if let (Some(ui), Ok(i)) = (weak.upgrade(), usize::try_from(i)) {
            let ok = {
                let mut c = st.borrow_mut();
                let ok = c.select_preset(i);
                if ok {
                    ui.set_selected_band(-1);
                    refresh_equalizer(&ui, &c);
                    refresh_dynamics(&ui, &c.current);
                }
                ok
            };
            if ok {
                changed(&ui, &st, &tm, None);
            }
        }
    });

    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_toggle_effects(move || {
        if let Some(ui) = weak.upgrade() {
            let on = {
                let mut c = st.borrow_mut();
                let on = !c.effects_on;
                c.set_effects(on);
                on
            };
            ui.set_effects_on(on);
            changed(&ui, &st, &tm, None);
        }
    });

    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_set_profile(move |q| {
        if let Some(ui) = weak.upgrade() {
            let profile = if q { Profile::Kualitas } else { Profile::Hemat };
            if !st.borrow_mut().set_profile(profile) {
                return;
            }
            ui.set_profile_quality(q);
            changed(&ui, &st, &tm, None);
        }
    });

    let weak = ui.as_weak();
    let st = ctrl.clone();
    ui.on_select_band(move |b| {
        if let Some(ui) = weak.upgrade() {
            let next = if ui.get_selected_band() == b { -1 } else { b };
            ui.set_selected_band(next);
            refresh_tooltip(&ui, &st.borrow().current);
        }
    });

    // Geser titik EQ (pecahan grafik dari Slint). Ditulis 300 ms setelah
    // gerakan terakhir dan langsung saat tombol dilepas.
    let weak = ui.as_weak();
    let st = ctrl.clone();
    ui.on_drag_start(move |x, y| {
        let Some(ui) = weak.upgrade() else { return };
        let c = st.borrow();
        let plot = PLOT_SIZE.get();
        let nodes = model::eq_curve(&c.current, plot, 2).nodes;
        let hit = model::nearest_node(&nodes, x * plot.width, y * plot.height, NODE_HIT_RADIUS);
        DRAG.set(hit.and_then(|band| {
            Some(Drag {
                band,
                start: *c.current.eq.get(band)?,
                x0: x,
                y0: y,
                moved: false,
            })
        }));
        ui.set_selected_band(hit.map_or(-1, |b| b as i32));
        refresh_tooltip(&ui, &c.current);
    });

    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_drag_move(move |x, y| {
        let (Some(ui), Some(mut d)) = (weak.upgrade(), DRAG.get()) else {
            return;
        };
        let band = model::drag_band(d.start, x - d.x0, y - d.y0);
        {
            let mut c = st.borrow_mut();
            if c.current.eq.get(d.band) == Some(&band) {
                return;
            }
            c.edit(|p| {
                if let Some(b) = p.eq.get_mut(d.band) {
                    *b = band;
                }
            });
            refresh_equalizer(&ui, &c);
        }
        d.moved = true;
        DRAG.set(Some(d));
        changed(&ui, &st, &tm, Some(SLIDER_DELAY));
    });

    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_drag_end(move || {
        if let (Some(ui), Some(d)) = (weak.upgrade(), DRAG.take()) {
            if d.moved {
                changed(&ui, &st, &tm, None);
            }
        }
    });

    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_reset_eq(move || {
        let Some(ui) = weak.upgrade() else { return };
        let reset = {
            let mut c = st.borrow_mut();
            let reset = c.reset_eq();
            if reset {
                refresh_equalizer(&ui, &c);
            }
            reset
        };
        if reset {
            changed(&ui, &st, &tm, None);
        }
    });

    // Tipe dan Q band dari kartu (D54): langsung ditulis.
    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_band_kind(move |band, step| {
        edit_band(&weak, &st, &tm, band, |b| model::cycle_kind(b, step));
    });
    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_band_q(move |band, step| {
        edit_band(&weak, &st, &tm, band, |b| model::step_q(b, step));
    });

    // Preset baru dari setelan saat ini (D54).
    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_save_preset(move |name| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let saved = {
            let mut c = st.borrow_mut();
            let r = c.save_new_preset(name.as_str());
            match &r {
                Ok(()) => {
                    refresh_presets(&ui, &c);
                    refresh_equalizer(&ui, &c);
                    ui.set_preset_error(SharedString::new());
                }
                Err(e) => ui.set_preset_error(e.as_str().into()),
            }
            r.is_ok()
        };
        if saved {
            changed(&ui, &st, &tm, None);
        }
        saved
    });

    // Bandingkan A/B (D54).
    let weak = ui.as_weak();
    let st = ctrl.clone();
    ui.on_ab_start(move || {
        if let Some(ui) = weak.upgrade() {
            let mut c = st.borrow_mut();
            c.ab_start();
            refresh_equalizer(&ui, &c);
        }
    });
    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_ab_listen(move |b| {
        let Some(ui) = weak.upgrade() else { return };
        let switched = {
            let mut c = st.borrow_mut();
            let switched = c.ab_listen(b);
            if switched {
                ui.set_selected_band(-1);
                refresh_equalizer(&ui, &c);
                refresh_dynamics(&ui, &c.current);
            }
            switched
        };
        if switched {
            changed(&ui, &st, &tm, None);
        }
    });
    let weak = ui.as_weak();
    let st = ctrl.clone();
    ui.on_ab_end(move || {
        if let Some(ui) = weak.upgrade() {
            let mut c = st.borrow_mut();
            c.ab_end();
            refresh_equalizer(&ui, &c);
        }
    });

    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_gate_moved(move |v| {
        if let Some(ui) = weak.upgrade() {
            st.borrow_mut().edit(|p| {
                p.gate.enabled = true;
                p.gate.threshold_db = v.round().clamp(-90.0, 0.0);
            });
            ui.set_gate_on(true);
            changed(&ui, &st, &tm, Some(SLIDER_DELAY));
        }
    });
    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_ns_moved(move |v| {
        if let Some(ui) = weak.upgrade() {
            let on = v >= 1.0;
            st.borrow_mut().edit(|p| {
                p.noise.enabled = on;
                p.noise.strength = (v / 100.0).clamp(0.0, 1.0);
            });
            ui.set_ns_on(on);
            changed(&ui, &st, &tm, Some(SLIDER_DELAY));
        }
    });
    let weak = ui.as_weak();
    let (st, tm) = (ctrl.clone(), timer.clone());
    ui.on_comp_moved(move |v| {
        if let Some(ui) = weak.upgrade() {
            let level = (v.round().clamp(0.0, 3.0)) as usize;
            st.borrow_mut()
                .edit(|p| apply_comp_level(&mut p.compressor, level));
            ui.set_comp_text(COMP_LABELS[level].into());
            changed(&ui, &st, &tm, Some(SLIDER_DELAY));
        }
    });

    let weak = ui.as_weak();
    let st = ctrl.clone();
    ui.on_plot_resized(move |w, h| {
        PLOT_SIZE.set(Plot {
            width: w.max(0.0),
            height: h.max(0.0),
        });
        if let Some(ui) = weak.upgrade() {
            refresh_curve(&ui, &st.borrow().current);
        }
    });

    let weak = ui.as_weak();
    ui.on_recheck(move || {
        if let Some(ui) = weak.upgrade() {
            start_checks(&ui);
        }
        gain::read(gain_report);
    });
    start_checks(&ui);
    watch_devices();
    let weak = ui.as_weak();
    ui.on_add_mic(move || {
        if let Some(ui) = weak.upgrade() {
            add_mic(&ui);
        }
    });

    // Gain mic Windows: dibaca saat jendela dan halaman Noise and Gate dibuka
    // (bisa diubah di pengaturan Sound Windows), ditulis saat slider digeser.
    ui.on_mic_gain_moved(|v| {
        if let Some(s) = model::mic_gain_scalar(v) {
            gain::set(s, gain_report);
        }
    });
    let weak = ui.as_weak();
    ui.on_listen_toggle(move || {
        if let Some(ui) = weak.upgrade() {
            toggle_listen(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_page_shown(move |page| {
        if page == 1 {
            gain::read(gain_report);
            if let Some(ui) = weak.upgrade() {
                start_meter(&ui);
            }
        } else {
            stop_meter();
        }
    });
    gain::read(gain_report);

    ui.window().on_close_requested(|| {
        close_window();
        CloseRequestResponse::HideWindow
    });
    Ok(ui)
}

/// Ubah satu band EQ dari kartunya lalu tulis langsung.
fn edit_band(
    weak: &slint::Weak<AppWindow>,
    st: &Shared,
    tm: &Timer,
    band: i32,
    f: impl FnOnce(preset::schema::Band) -> preset::schema::Band,
) {
    let (Some(ui), Ok(i)) = (weak.upgrade(), usize::try_from(band)) else {
        return;
    };
    {
        let mut c = st.borrow_mut();
        let Some(old) = c.current.eq.get(i).copied() else {
            return;
        };
        let new = f(old);
        if new == old {
            return;
        }
        c.edit(|p| p.eq[i] = new);
        refresh_equalizer(&ui, &c);
    }
    changed(&ui, st, tm, None);
}

/// Buka jendela, atau munculkan bila sudah ada.
fn open_window() {
    APP.with(|a| {
        let Ok(mut a) = a.try_borrow_mut() else {
            return;
        };
        let Some(app) = a.as_mut() else {
            return;
        };
        if let Some(w) = &app.window {
            w.window().set_minimized(false);
            let _ = w.show();
            return;
        }
        app.ctrl.borrow_mut().reload();
        match build_window(&app.ctrl, &app.timer) {
            Ok(ui) => {
                let _ = ui.show();
                app.window = Some(ui);
            }
            Err(e) => {
                if let Some(t) = &app.tray {
                    t.set_tip(&format!("MicStudio: the window failed to open ({e})"));
                }
            }
        }
    });
}

/// Jendela ditutup: tulis sisa perubahan, lalu lepas jendela setelah
/// callback ini selesai. Tanpa tray, aplikasi ikut keluar.
fn close_window() {
    let has_tray = APP.with(|a| {
        let Ok(a) = a.try_borrow() else {
            return true;
        };
        let Some(app) = a.as_ref() else {
            return false;
        };
        app.timer.stop();
        let mut c = app.ctrl.borrow_mut();
        c.commit();
        // Perbandingan A/B hanya berlaku selama jendela terbuka; yang sedang
        // didengar tetap dipakai.
        c.ab_end();
        stop_listen();
        stop_meter();
        if let Some(t) = &app.tray {
            t.set_state(&tray_tip(&c), c.effects_active());
        }
        app.tray.is_some()
    });
    Timer::single_shot(Duration::ZERO, move || {
        APP.with(|a| {
            if let Ok(mut a) = a.try_borrow_mut() {
                if let Some(app) = a.as_mut() {
                    app.window = None;
                }
            }
        });
        if !has_tray {
            let _ = slint::quit_event_loop();
        }
    });
}

// --------------------------------------------------------------------- tray

fn tray_menu() -> Menu {
    let autostart_on = micstudio_app::win::autostart::is_enabled().unwrap_or(false);
    APP.with(|a| {
        let fallback = || Menu {
            status: "busy".into(),
            presets: Vec::new(),
            effects_on: false,
            autostart_on,
        };
        let Ok(a) = a.try_borrow() else {
            return fallback();
        };
        let Some(app) = a.as_ref() else {
            return fallback();
        };
        let Ok(mut c) = app.ctrl.try_borrow_mut() else {
            return fallback();
        };
        c.reload();
        let sel = c.selected_builtin();
        Menu {
            status: c.tray_status(),
            presets: c
                .builtins
                .iter()
                .enumerate()
                .map(|(i, b)| (b.preset.name.clone(), sel == Some(i)))
                .collect(),
            effects_on: c.effects_on,
            autostart_on,
        }
    })
}

/// Dipanggil dari prosedur jendela tray: simpan aksinya, jalankan setelah
/// prosedur itu selesai (di loop Slint, tanpa masuk ulang).
fn queue_action(a: Action) {
    ACTIONS.with(|q| q.borrow_mut().push_back(a));
    let _ = slint::invoke_from_event_loop(run_actions);
}

fn run_actions() {
    while let Some(a) = ACTIONS.with(|q| q.borrow_mut().pop_front()) {
        handle(a);
    }
}

fn handle(a: Action) {
    match a {
        Action::Open => open_window(),
        Action::Quit => {
            close_window();
            let _ = slint::quit_event_loop();
        }
        Action::ToggleAutostart => {
            let on = micstudio_app::win::autostart::is_enabled().unwrap_or(false);
            if let Err(e) = micstudio_app::win::autostart::set_enabled(!on) {
                with_app(|app| {
                    if let Some(t) = &app.tray {
                        t.set_tip(&format!("MicStudio: failed to change autostart ({e})"));
                    }
                });
            }
        }
        Action::SelectPreset(_) | Action::ToggleEffects => with_app(|app| {
            app.timer.stop();
            let mut c = app.ctrl.borrow_mut();
            let applied = match a {
                Action::SelectPreset(i) => c.select_builtin(i),
                _ => {
                    let on = !c.effects_on;
                    c.set_effects(on);
                    true
                }
            };
            if !applied {
                return;
            }
            c.commit();
            if let Some(ui) = &app.window {
                // Perubahan dari tray: jendela digambar ulang seluruhnya.
                show_all(ui, &c);
            }
            if let Some(t) = &app.tray {
                t.set_state(&tray_tip(&c), c.effects_active());
            }
        }),
    }
}

fn with_app(f: impl FnOnce(&App)) {
    APP.with(|a| {
        if let Ok(a) = a.try_borrow() {
            if let Some(app) = a.as_ref() {
                f(app);
            }
        }
    });
}

// ------------------------------------------------------------------ mulai

/// Jalankan aplikasi sampai keluar dari menu tray (atau jendela ditutup
/// bila tray tidak bisa dipasang).
pub fn run(launch: Launch) -> Result<(), String> {
    let Some(_instance) = tray::Instance::acquire() else {
        // Sudah berjalan: dari menu Start, munculkan jendela yang ada.
        if launch == Launch::Open {
            tray::signal_open();
        }
        return Ok(());
    };
    if launch == Launch::Autostart {
        std::thread::sleep(autostart_delay());
    }
    let ctrl: Shared = Rc::new(RefCell::new(Controller::load(active_path())));
    let tip = tray_tip(&ctrl.borrow());
    let active = ctrl.borrow().effects_active();
    let tray = Tray::install(
        tray::Handler {
            menu: Box::new(tray_menu),
            action: Box::new(queue_action),
        },
        &tip,
        active,
    )
    .ok();
    if tray.is_none() && launch == Launch::Autostart {
        // Tanpa tray dan tanpa jendela, aplikasi tidak terlihat sama sekali.
        return Err("the tray icon could not be added".into());
    }
    let open = launch == Launch::Open || tray.is_none();
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            ctrl,
            timer: Rc::new(Timer::default()),
            window: None,
            tray,
        })
    });
    if open {
        open_window();
    }
    let result = slint::run_event_loop_until_quit().map_err(|e| e.to_string());
    // Keluar: tulis sisa perubahan, lepas jendela, lalu ikon tray.
    stop_listen();
    stop_meter();
    let app = APP.with(|a| a.borrow_mut().take());
    if let Some(app) = app {
        app.timer.stop();
        let _ = app.ctrl.borrow_mut().commit();
        drop(app.window);
        drop(app.tray);
    }
    result
}
