//! Gain mic Windows (IAudioEndpointVolume) untuk mic yang dipasangi, dari
//! thread latar sendiri. **BELUM DIUJI DI WINDOWS** kecuali dicatat di
//! PROGRESS.md.
//!
//! Thread UI Slint/winit memakai COM STA; panggilan IAudioEndpointVolume
//! dijalankan di thread MTA terpisah agar tidak bentrok dan tidak menahan
//! jendela. Geseran slider yang menumpuk digabung: hanya nilai terakhir yang
//! diterapkan. Endpoint dibaca ulang dari `install.json` tiap kali, jadi
//! pemasangan ulang di mic lain langsung diikuti.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use micstudio_app::install::Platform;
use micstudio_app::win::platform::WinPlatform;
use micstudio_app::win::volume;

use crate::model::MicGain;

/// Hasil untuk UI: keadaan terbaru dan apakah nilainya boleh menimpa posisi
/// slider (tidak, bila batch ini berisi geseran pengguna; posisi slider
/// sudah benar dan menimpanya saat diseret membuat slider meloncat).
pub type Report = Box<dyn Fn(MicGain, bool) + Send + Sync>;

enum Cmd {
    Read,
    Set(f32),
}

static WORKER: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

fn send(cmd: Cmd, report: impl FnOnce() -> Report) {
    let Ok(mut w) = WORKER.lock() else {
        return;
    };
    let cmd = match w.as_ref() {
        Some(tx) => match tx.send(cmd) {
            Ok(()) => return,
            // Thread berhenti: buat ulang di bawah dengan perintah yang sama.
            Err(e) => e.0,
        },
        None => cmd,
    };
    *w = None;
    let (tx, rx) = channel();
    let report = report();
    let spawned = std::thread::Builder::new()
        .name("micstudio-gain".into())
        .spawn(move || run(rx, report));
    if spawned.is_ok() && tx.send(cmd).is_ok() {
        *w = Some(tx);
    }
}

/// Baca gain sekarang (jendela dibuka, halaman Noise and Gate dibuka).
pub fn read(report: impl FnOnce() -> Report) {
    send(Cmd::Read, report);
}

/// Atur gain (skalar 0..1, sudah dibatasi oleh pemanggil).
pub fn set(scalar: f32, report: impl FnOnce() -> Report) {
    if scalar.is_finite() {
        send(Cmd::Set(scalar.clamp(0.0, 1.0)), report);
    }
}

fn run(rx: Receiver<Cmd>, report: Report) {
    // COM MTA untuk thread ini; gagal berarti semua permintaan "Unavailable".
    let platform = WinPlatform::new().ok();
    while let Ok(first) = rx.recv() {
        let mut target = None;
        let mut next = Some(first);
        while let Some(c) = next.take().or_else(|| rx.try_recv().ok()) {
            if let Cmd::Set(v) = c {
                target = Some(v);
            }
        }
        let state = match &platform {
            Some(p) => apply(p, target),
            None => MicGain::Failed,
        };
        report(state, target.is_none());
    }
}

fn apply(p: &WinPlatform, target: Option<f32>) -> MicGain {
    let Some(paths) = micstudio_app::paths::system_paths() else {
        return MicGain::Failed;
    };
    let id = match micstudio_app::health::installed_endpoint_id(&paths) {
        Ok(Some(id)) => id,
        Ok(None) => return MicGain::NotInstalled,
        Err(_) => return MicGain::Failed,
    };
    match p.capture_endpoints() {
        Ok(eps) if eps.iter().any(|e| e.id == id) => {}
        Ok(_) => return MicGain::Disconnected,
        Err(_) => return MicGain::Failed,
    }
    if let Some(v) = target {
        if volume::set_mic_gain(p.enumerator(), &id, v).is_err() {
            return MicGain::Failed;
        }
    }
    match volume::get_mic_gain_and_mute(p.enumerator(), &id) {
        Ok((scalar, muted)) => MicGain::Level { scalar, muted },
        Err(_) => MicGain::Failed,
    }
}
