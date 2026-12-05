//! Dengar mic secara langsung (monitor, D55): suara mic yang dipasangi,
//! sesudah efek MicStudio diproses di audiodg, diputar ke speaker atau
//! headphone default. **BELUM DIUJI DI WINDOWS** kecuali dicatat di
//! PROGRESS.md.
//!
//! Hanya memori: sampel disalin dari buffer capture WASAPI ke buffer render
//! WASAPI di thread sendiri; tidak ada yang ditulis ke disk atau jaringan.
//! Capture dibuka dengan format mix perangkat render (Windows mengonversi
//! kanal dan rate, `AUTOCONVERTPCM`), jadi salinannya langsung. Latensi
//! dibatasi: bila antrean render melewati [`MAX_LATENCY_MS`], data mic
//! dibuang agar suara tidak makin tertinggal. Sampel di-clamp ke -1..1 dan
//! NaN/Inf menjadi 0.
//!
//! https://learn.microsoft.com/windows/win32/coreaudio/capturing-a-stream
//! https://learn.microsoft.com/windows/win32/coreaudio/rendering-a-stream

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
    AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

use super::com_init;
use super::platform::device;

/// Antrean render maksimum sebelum data mic dibuang.
pub const MAX_LATENCY_MS: u32 = 60;
/// Ukuran buffer yang diminta untuk kedua stream (100 ns).
const BUFFER_HNS: i64 = 400_000;
const AUTOCONVERTPCM: u32 = 0x8000_0000;
const SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const BUFFERFLAGS_SILENT: u32 = 0x2;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

fn com_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// Monitor yang berjalan. Berhenti saat di-drop.
pub struct Monitor {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Monitor {
    /// Mulai memutar mic `capture_id` ke perangkat output default. Kembali
    /// setelah kedua stream berjalan, atau dengan galat.
    pub fn start(capture_id: &str) -> io::Result<Monitor> {
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let id = capture_id.to_owned();
        let (s, d) = (stop.clone(), done.clone());
        let thread = std::thread::Builder::new()
            .name("micstudio-monitor".into())
            .spawn(move || {
                if let Err(e) = run(&id, &s, &tx) {
                    let _ = tx.send(Err(e));
                }
                d.store(true, Ordering::Release);
            })?;
        let m = Monitor {
            stop,
            done,
            thread: Some(thread),
        };
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(m),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                m.stop.store(true, Ordering::Release);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the audio device did not start",
                ))
            }
        }
    }

    /// `false` bila monitor berhenti sendiri (mis. perangkat dicabut).
    pub fn running(&self) -> bool {
        !self.done.load(Ordering::Acquire)
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Format mix float32 interleaved (format shared mode yang umum).
///
/// # Safety
/// `f` menunjuk WAVEFORMATEX yang valid.
unsafe fn is_float32(f: *const WAVEFORMATEX) -> bool {
    // SAFETY: dijamin pemanggil.
    let f = unsafe { &*f };
    let ch = u32::from(f.nChannels);
    (f.wFormatTag == WAVE_FORMAT_IEEE_FLOAT || f.wFormatTag == WAVE_FORMAT_EXTENSIBLE)
        && f.wBitsPerSample == 32
        && ch > 0
        && u32::from(f.nBlockAlign) == ch * 4
}

/// Salin sampel ke buffer render: dibatasi -1..1, NaN/Inf menjadi 0.
pub fn copy_clamped(src: &[f32], dst: &mut [f32]) {
    for (d, s) in dst.iter_mut().zip(src) {
        *d = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
}

fn run(id: &str, stop: &AtomicBool, started: &Sender<io::Result<()>>) -> io::Result<()> {
    com_init().map_err(com_err)?;
    // SAFETY: pemanggilan COM standar; objek dilepas oleh Drop, format mix
    // dibebaskan dengan CoTaskMemFree, pointer buffer hanya dipakai di antara
    // GetBuffer dan ReleaseBuffer dengan ukuran yang dilaporkan.
    unsafe {
        let en: windows::Win32::Media::Audio::IMMDeviceEnumerator = CoCreateInstance(
            &windows::Win32::Media::Audio::MMDeviceEnumerator,
            None,
            CLSCTX_ALL,
        )
        .map_err(com_err)?;
        let mic = device(&en, id)?;
        let out = en
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(com_err)?;
        let render: IAudioClient = out.Activate(CLSCTX_ALL, None).map_err(com_err)?;
        let capture: IAudioClient = mic.Activate(CLSCTX_ALL, None).map_err(com_err)?;
        let fmt = render.GetMixFormat().map_err(com_err)?;
        let ok = is_float32(fmt);
        let channels = usize::from((*fmt).nChannels).max(1);
        let rate = (*fmt).nSamplesPerSec;
        let init = if ok {
            render
                .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, fmt, None)
                .and_then(|()| {
                    capture.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUTOCONVERTPCM | SRC_DEFAULT_QUALITY,
                        BUFFER_HNS,
                        0,
                        fmt,
                        None,
                    )
                })
        } else {
            Ok(())
        };
        CoTaskMemFree(Some(fmt as *const _));
        if !ok {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the output device format is not supported",
            ));
        }
        init.map_err(com_err)?;
        let cap: IAudioCaptureClient = capture.GetService().map_err(com_err)?;
        let ren: IAudioRenderClient = render.GetService().map_err(com_err)?;
        let buf_frames = render.GetBufferSize().map_err(com_err)?;
        let max_queue = (rate.saturating_mul(MAX_LATENCY_MS) / 1000).min(buf_frames);
        capture.Start().map_err(com_err)?;
        if let Err(e) = render.Start() {
            let _ = capture.Stop();
            return Err(com_err(e));
        }
        let _ = started.send(Ok(()));
        let result = (|| -> windows::core::Result<()> {
            while !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
                while cap.GetNextPacketSize()? > 0 {
                    let mut data = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    let queued = render.GetCurrentPadding()?;
                    let room = buf_frames.saturating_sub(queued);
                    // Antrean terlalu panjang: buang agar latensi tetap kecil.
                    let n = if queued >= max_queue {
                        0
                    } else {
                        frames.min(room).min(max_queue - queued)
                    };
                    if n > 0 {
                        let dst = ren.GetBuffer(n)?;
                        if flags & BUFFERFLAGS_SILENT != 0 || data.is_null() || dst.is_null() {
                            ren.ReleaseBuffer(n, BUFFERFLAGS_SILENT)?;
                        } else {
                            let len = n as usize * channels;
                            let src = std::slice::from_raw_parts(data.cast::<f32>(), len);
                            let out = std::slice::from_raw_parts_mut(dst.cast::<f32>(), len);
                            copy_clamped(src, out);
                            ren.ReleaseBuffer(n, 0)?;
                        }
                    }
                    cap.ReleaseBuffer(frames)?;
                }
            }
            Ok(())
        })();
        let _ = render.Stop();
        let _ = capture.Stop();
        result.map_err(com_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_clamped_and_finite() {
        let src = [0.5, 2.0, -3.0, f32::NAN, f32::INFINITY, -0.25];
        let mut dst = [9.0; 6];
        copy_clamped(&src, &mut dst);
        assert_eq!(dst, [0.5, 1.0, -1.0, 0.0, 0.0, -0.25]);
    }
}
