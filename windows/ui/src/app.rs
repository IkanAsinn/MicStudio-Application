//! Jendela Slint (hanya Windows). **BELUM DIUJI DI WINDOWS** kecuali
//! dicatat di PROGRESS.md.
//!
//! Tahap pratinjau: preset bawaan dimuat dari `preset::builtin`, perubahan
//! hanya hidup di memori jendela. Tidak ada berkas, registry, atau setelan
//! audio yang ditulis (jalur tulis D42 belum dibuat).

use std::cell::RefCell;
use std::rc::Rc;

use preset::builtin::{builtin_presets, BuiltinPreset};
use preset::schema::{Compressor, Preset};
use slint::{ModelRc, SharedString, VecModel};

use crate::model::{self, Plot};

slint::include_modules!();

/// Ruang relatif untuk posisi titik dan label (0..1 setelah dibagi).
const PLOT: Plot = Plot {
    width: 1000.0,
    height: 1000.0,
};
const CURVE_POINTS: usize = 160;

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
    /// Salinan preset yang sedang dilihat (diubah di memori saja).
    current: Preset,
    /// Ukuran area grafik dalam piksel logis (dari Slint).
    plot: Plot,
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

fn show_preset(ui: &AppWindow, state: &mut State, index: usize) {
    let Some(b) = state.builtins.get(index) else {
        return;
    };
    state.current = b.preset.clone();
    ui.set_selected_preset(index as i32);
    ui.set_selected_band(-1);
    refresh_equalizer(ui, &state.current, state.plot);
    refresh_dynamics(ui, &state.current);
}

/// Jalankan jendela sampai ditutup.
pub fn run() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let builtins = builtin_presets();
    let items: Vec<PresetItem> = builtins
        .iter()
        .map(|b| PresetItem {
            id: b.id.into(),
            name: b.preset.name.as_str().into(),
        })
        .collect();
    ui.set_presets(ModelRc::new(VecModel::from(items)));
    let ticks: Vec<TickData> = model::freq_ticks(PLOT)
        .into_iter()
        .map(|(x, label)| TickData {
            x: x / PLOT.width,
            label: label.into(),
        })
        .collect();
    ui.set_ticks(ModelRc::new(VecModel::from(ticks)));

    let first = builtins
        .iter()
        .position(|b| b.id == "voice-boost")
        .unwrap_or(0);
    let state = Rc::new(RefCell::new(State {
        current: builtins[first].preset.clone(),
        builtins,
        plot: Plot {
            width: 0.0,
            height: 0.0,
        },
    }));
    show_preset(&ui, &mut state.borrow_mut(), first);

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_select_preset(move |i| {
        if let (Some(ui), Ok(i)) = (weak.upgrade(), usize::try_from(i)) {
            show_preset(&ui, &mut st.borrow_mut(), i);
        }
    });

    let weak = ui.as_weak();
    ui.on_toggle_effects(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_effects_on(!ui.get_effects_on());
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

    let st = state.clone();
    ui.on_gate_moved(move |v| {
        let mut s = st.borrow_mut();
        s.current.gate.enabled = true;
        s.current.gate.threshold_db = v.round().clamp(-90.0, 0.0);
    });
    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_ns_moved(move |v| {
        let mut s = st.borrow_mut();
        s.current.noise.enabled = v >= 1.0;
        s.current.noise.strength = (v / 100.0).clamp(0.0, 1.0);
        if let Some(ui) = weak.upgrade() {
            ui.set_ns_on(s.current.noise.enabled);
        }
    });
    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_comp_moved(move |v| {
        let level = (v.round().clamp(0.0, 3.0)) as usize;
        let mut s = st.borrow_mut();
        apply_comp_level(&mut s.current.compressor, level);
        if let Some(ui) = weak.upgrade() {
            ui.set_comp_text(COMP_LABELS[level].into());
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

    let weak = ui.as_weak();
    ui.on_set_profile(move |q| {
        if let Some(ui) = weak.upgrade() {
            ui.set_profile_quality(q);
        }
    });

    ui.run()
}
