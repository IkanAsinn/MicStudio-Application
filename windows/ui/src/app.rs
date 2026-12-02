//! Jendela Slint (hanya Windows). **BELUM DIUJI DI WINDOWS** kecuali
//! dicatat di PROGRESS.md.
//!
//! Saat dibuka, jendela membaca `ProgramData\MicStudio\user\active.json`
//! (D42) dan menampilkan isinya. Setiap perubahan (saklar efek, preset,
//! profil, slider) ditulis kembali ke berkas itu dan diterapkan APO saat
//! stream berjalan (D34). Slider ditulis setelah jeda singkat agar tidak
//! menulis puluhan kali per detik saat digeser. Bila Mic Studio belum
//! terpasang atau akun ini tidak diberi hak, perubahan tetap di memori dan
//! bilah status mengatakannya.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use preset::builtin::{builtin_presets, BuiltinPreset};
use preset::schema::{Compressor, Preset};
use preset::settings::{ActiveConfig, Profile};
use slint::{ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::model::{self, Plot};
use crate::store::{self, Link, Loaded};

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
const COMP_LABELS: [&str; 4] = ["Mati", "Ringan", "Sedang", "Kuat"];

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

struct State {
    builtins: Vec<BuiltinPreset>,
    /// Preset yang ditampilkan dan ditulis ke APO.
    current: Preset,
    effects_on: bool,
    profile: Profile,
    /// Ukuran area grafik dalam piksel logis (dari Slint).
    plot: Plot,
    /// `user\active.json`, atau `None` bila folder sistem tidak diketahui.
    path: Option<PathBuf>,
    link: Link,
    /// Ada perubahan yang belum ditulis.
    pending: bool,
}

impl State {
    fn config(&self) -> ActiveConfig {
        ActiveConfig::new(self.current.clone(), self.effects_on, self.profile)
    }
}

type Shared = Rc<RefCell<State>>;

/// Lokasi yang sama dengan pemasang dan APO: known folder ProgramData, bukan
/// variabel lingkungan.
fn active_path() -> Option<PathBuf> {
    let p = micstudio_app::paths::system_paths()?;
    Some(micstudio_apo::ffi::active_path(&p.data_dir))
}

/// Kurva digambar dalam piksel area grafik: Slint menskalakan `viewbox`
/// secara seragam, jadi ruang tetap 1000x1000 akan terlihat menyempit.
fn refresh_curve(ui: &AppWindow, p: &Preset, plot: Plot) {
    if plot.width >= 1.0 && plot.height >= 1.0 {
        let curve = model::eq_curve(p, plot, CURVE_POINTS);
        ui.set_curve(SharedString::from(curve.commands));
    }
}

fn refresh_equalizer(ui: &AppWindow, p: &Preset, plot: Plot) {
    let curve = model::eq_curve(p, PLOT, 2);
    ui.set_preset_name(SharedString::from(p.name.as_str()));
    refresh_curve(ui, p, plot);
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
                format!("{}, Q {}", c.kind, model::num(b.q, 1)),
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

/// Tampilkan seluruh keadaan (dipakai saat jendela dibuka).
fn show_all(ui: &AppWindow, s: &State) {
    let sel = store::builtin_index(&s.current, &s.builtins).map_or(-1, |i| i as i32);
    ui.set_selected_preset(sel);
    ui.set_selected_band(-1);
    ui.set_effects_on(s.effects_on);
    ui.set_profile_quality(s.profile == Profile::Kualitas);
    refresh_equalizer(ui, &s.current, s.plot);
    refresh_dynamics(ui, &s.current);
    show_link(ui, &s.link);
}

/// Tulis perubahan yang tertunda (bila ada).
fn flush(ui: &AppWindow, s: &mut State) {
    if !s.pending {
        return;
    }
    s.pending = false;
    s.link = match &s.path {
        None => Link::NotInstalled,
        Some(p) => match store::save(p, &s.config()) {
            Ok(()) => Link::Saved,
            Err(e) => e.into(),
        },
    };
    show_link(ui, &s.link);
}

/// Catat perubahan: langsung ditulis (`delay` = `None`, untuk klik) atau
/// setelah jeda (slider). Jeda dimulai ulang setiap ada perubahan baru.
fn changed(ui: &AppWindow, st: &Shared, timer: &Timer, delay: Option<Duration>) {
    st.borrow_mut().pending = true;
    match delay {
        None => {
            timer.stop();
            flush(ui, &mut st.borrow_mut());
        }
        Some(d) => {
            let weak = ui.as_weak();
            let st = st.clone();
            timer.start(TimerMode::SingleShot, d, move || {
                if let Some(ui) = weak.upgrade() {
                    flush(&ui, &mut st.borrow_mut());
                }
            });
        }
    }
}

fn select_builtin(ui: &AppWindow, s: &mut State, index: usize) -> bool {
    let Some(b) = s.builtins.get(index) else {
        return false;
    };
    s.current = b.preset.clone();
    ui.set_selected_preset(index as i32);
    ui.set_selected_band(-1);
    refresh_equalizer(ui, &s.current, s.plot);
    refresh_dynamics(ui, &s.current);
    true
}

/// Keadaan awal dari berkas. Bila tidak terbaca atau belum terpasang, efek
/// ditampilkan mati (sama dengan yang dilakukan APO) dengan Voice Boost
/// sebagai titik mulai; tidak ada yang ditulis sampai pengguna mengubah
/// sesuatu.
fn initial_state() -> State {
    let builtins = builtin_presets();
    let fallback = builtins
        .iter()
        .find(|b| b.id == "voice-boost")
        .or(builtins.first())
        .map(|b| b.preset.clone())
        .unwrap_or_else(|| Preset::neutral("Flat"));
    let path = active_path();
    let loaded = path.as_deref().map_or(Loaded::NotInstalled, store::load);
    let (current, effects_on, profile, link) = match loaded {
        Loaded::Valid(a) => (a.preset, a.effects_enabled, a.profile, Link::Loaded),
        Loaded::NotInstalled => (fallback, false, Profile::Hemat, Link::NotInstalled),
        Loaded::Unreadable(_) => (fallback, false, Profile::Hemat, Link::Unreadable),
        Loaded::Denied => (fallback, false, Profile::Hemat, Link::Denied),
    };
    State {
        builtins,
        current,
        effects_on,
        profile,
        plot: Plot {
            width: 0.0,
            height: 0.0,
        },
        path,
        link,
        pending: false,
    }
}

/// Jalankan jendela sampai ditutup.
pub fn run() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let state: Shared = Rc::new(RefCell::new(initial_state()));
    let timer = Rc::new(Timer::default());

    {
        let s = state.borrow();
        let items: Vec<PresetItem> = s
            .builtins
            .iter()
            .map(|b| PresetItem {
                id: b.id.into(),
                name: b.preset.name.as_str().into(),
            })
            .collect();
        ui.set_presets(ModelRc::new(VecModel::from(items)));
    }
    let ticks: Vec<TickData> = model::freq_ticks(PLOT)
        .into_iter()
        .map(|(x, label)| TickData {
            x: x / PLOT.width,
            label: label.into(),
        })
        .collect();
    ui.set_ticks(ModelRc::new(VecModel::from(ticks)));
    show_all(&ui, &state.borrow());

    let weak = ui.as_weak();
    let (st, tm) = (state.clone(), timer.clone());
    ui.on_select_preset(move |i| {
        if let (Some(ui), Ok(i)) = (weak.upgrade(), usize::try_from(i)) {
            if select_builtin(&ui, &mut st.borrow_mut(), i) {
                changed(&ui, &st, &tm, None);
            }
        }
    });

    let weak = ui.as_weak();
    let (st, tm) = (state.clone(), timer.clone());
    ui.on_toggle_effects(move || {
        if let Some(ui) = weak.upgrade() {
            let on = {
                let mut s = st.borrow_mut();
                s.effects_on = !s.effects_on;
                s.effects_on
            };
            ui.set_effects_on(on);
            changed(&ui, &st, &tm, None);
        }
    });

    let weak = ui.as_weak();
    let (st, tm) = (state.clone(), timer.clone());
    ui.on_set_profile(move |q| {
        if let Some(ui) = weak.upgrade() {
            let profile = if q { Profile::Kualitas } else { Profile::Hemat };
            if st.borrow().profile == profile {
                return;
            }
            st.borrow_mut().profile = profile;
            ui.set_profile_quality(q);
            changed(&ui, &st, &tm, None);
        }
    });

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_select_band(move |b| {
        if let Some(ui) = weak.upgrade() {
            let next = if ui.get_selected_band() == b { -1 } else { b };
            ui.set_selected_band(next);
            refresh_tooltip(&ui, &st.borrow().current);
        }
    });

    let weak = ui.as_weak();
    let (st, tm) = (state.clone(), timer.clone());
    ui.on_gate_moved(move |v| {
        if let Some(ui) = weak.upgrade() {
            {
                let mut s = st.borrow_mut();
                s.current.gate.enabled = true;
                s.current.gate.threshold_db = v.round().clamp(-90.0, 0.0);
                ui.set_gate_on(true);
            }
            changed(&ui, &st, &tm, Some(SLIDER_DELAY));
        }
    });
    let weak = ui.as_weak();
    let (st, tm) = (state.clone(), timer.clone());
    ui.on_ns_moved(move |v| {
        if let Some(ui) = weak.upgrade() {
            {
                let mut s = st.borrow_mut();
                s.current.noise.enabled = v >= 1.0;
                s.current.noise.strength = (v / 100.0).clamp(0.0, 1.0);
                ui.set_ns_on(s.current.noise.enabled);
            }
            changed(&ui, &st, &tm, Some(SLIDER_DELAY));
        }
    });
    let weak = ui.as_weak();
    let (st, tm) = (state.clone(), timer.clone());
    ui.on_comp_moved(move |v| {
        if let Some(ui) = weak.upgrade() {
            let level = (v.round().clamp(0.0, 3.0)) as usize;
            apply_comp_level(&mut st.borrow_mut().current.compressor, level);
            ui.set_comp_text(COMP_LABELS[level].into());
            changed(&ui, &st, &tm, Some(SLIDER_DELAY));
        }
    });

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_plot_resized(move |w, h| {
        let mut s = st.borrow_mut();
        s.plot = Plot {
            width: w.max(0.0),
            height: h.max(0.0),
        };
        if let Some(ui) = weak.upgrade() {
            refresh_curve(&ui, &s.current, s.plot);
        }
    });

    let result = ui.run();
    // Jendela ditutup sebelum jeda slider habis: tulis sekarang.
    timer.stop();
    flush(&ui, &mut state.borrow_mut());
    result
}
