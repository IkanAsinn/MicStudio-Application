//! Meter level mic masuk dan keluar (PLAN: layar Noise dan Gate). **BELUM
//! DIUJI DI WINDOWS** kecuali dicatat di PROGRESS.md.
//!
//! - **Keluar**: stream capture biasa (mode default), jadi sudah diproses
//!   efek MicStudio (EFX hanya terdaftar untuk mode default).
//! - **Masuk**: stream capture mode RAW (`AUDCLNT_STREAMOPTIONS_RAW`), yang
//!   melewati pemrosesan sinyal termasuk EFX. Hanya dibuka bila endpoint
//!   menyatakan mendukung RAW (`PKEY_Devices_AudioDevice_RawProcessingSupported`);
//!   tanpa itu Windows bisa tetap memproses stream, sehingga "masuk" palsu.
//!
//! Hanya level puncak yang disimpan (atomik, diambil dan dinolkan UI); sampel
//! tidak disimpan, tidak ditulis ke disk atau jaringan. Dibuka hanya selama
//! halaman meter terlihat; Windows menampilkan ikon mic sedang dipakai.
//!
//! https://learn.microsoft.com/windows/win32/api/audioclient/ne-audioclient-audclnt_streamoptions

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use windows::core::{Interface, GUID};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    AudioCategory_Other, AudioClientProperties, IAudioCaptureClient, IAudioClient, IAudioClient2,
    IMMDevice, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMOPTIONS_RAW, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToBoolean};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

use super::com_init;
use super::platform::device;

/// `PKEY_Devices_AudioDevice_RawProcessingSupported` (devpkey.h).
const PKEY_RAW_SUPPORTED: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8943b373_388c_4395_b557_bc6dbcffafdb),
    pid: 2,
};
const BUFFER_HNS: i64 = 200_000;
const BUFFERFLAGS_SILENT: u32 = 0x2;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

fn com_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// Puncak absolut (linear 0..) dari sampel; NaN/Inf diabaikan.
pub fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .filter(|s| s.is_finite())
        .fold(0.0f32, |m, s| m.max(s.abs()))
}

/// Puncak bersama antar-thread: bit f32 non-negatif berurutan sama dengan
/// nilainya, jadi `fetch_max` pada bit memberi maksimum.
#[derive(Default)]
struct Peak(AtomicU32);

impl Peak {
    fn add(&self, v: f32) {
        if v.is_finite() && v > 0.0 {
            self.0.fetch_max(v.to_bits(), Ordering::Relaxed);
        }
    }
    fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    done: AtomicBool,
    input: Peak,
    output: Peak,
}

/// Meter yang berjalan. Berhenti saat di-drop.
pub struct LevelMeter {
    shared: Arc<Shared>,
    raw: bool,
    thread: Option<JoinHandle<()>>,
}

impl LevelMeter {
    /// Buka stream meter pada mic `capture_id`. Kembali setelah stream
    /// berjalan.
    pub fn start(capture_id: &str) -> io::Result<LevelMeter> {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = channel();
        let id = capture_id.to_owned();
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("micstudio-meter".into())
            .spawn(move || {
                if let Err(e) = run(&id, &sh, &tx) {
                    let _ = tx.send(Err(e));
                }
                sh.done.store(true, Ordering::Release);
            })?;
        let mut m = LevelMeter {
            shared,
            raw: false,
            thread: Some(thread),
        };
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(raw)) => {
                m.raw = raw;
                Ok(m)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the mic did not start",
            )),
        }
    }

    /// Meter masuk (sebelum efek) tersedia.
    pub fn has_input(&self) -> bool {
        self.raw
    }

    /// Puncak linear masuk (bila tersedia) dan keluar sejak panggilan
    /// sebelumnya.
    pub fn take_peaks(&self) -> (Option<f32>, f32) {
        let i = self.shared.input.take();
        (self.raw.then_some(i), self.shared.output.take())
    }

    /// `false` bila meter berhenti sendiri (mis. mic dicabut).
    pub fn running(&self) -> bool {
        !self.shared.done.load(Ordering::Acquire)
    }
}

impl Drop for LevelMeter {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Endpoint menyatakan mendukung mode RAW. Gagal membaca berarti tidak.
///
/// # Safety
/// Panggilan COM pada thread yang sudah diinisialisasi.
unsafe fn raw_supported(dev: &IMMDevice) -> bool {
    // SAFETY: dijamin pemanggil; PROPVARIANT dibersihkan.
    unsafe {
        let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
            return false;
        };
        let Ok(mut pv) = store.GetValue(&PKEY_RAW_SUPPORTED) else {
            return false;
        };
        let r = PropVariantToBoolean(&pv)
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let _ = PropVariantClear(&mut pv);
        r
    }
}

/// Stream capture float32 pada format mix mic; `raw` meminta mode RAW.
///
/// # Safety
/// Panggilan COM pada thread yang sudah diinisialisasi.
unsafe fn open(
    dev: &IMMDevice,
    raw: bool,
) -> windows::core::Result<(IAudioClient, IAudioCaptureClient, usize)> {
    // SAFETY: dijamin pemanggil; format mix dibebaskan setelah dipakai.
    unsafe {
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        if raw {
            let c2: IAudioClient2 = client.cast()?;
            let props = AudioClientProperties {
                cbSize: std::mem::size_of::<AudioClientProperties>() as u32,
                bIsOffload: false.into(),
                eCategory: AudioCategory_Other,
                Options: AUDCLNT_STREAMOPTIONS_RAW,
            };
            c2.SetClientProperties(&props)?;
        }
        let fmt = client.GetMixFormat()?;
        let f: &WAVEFORMATEX = &*fmt;
        let ch = usize::from(f.nChannels).max(1);
        let float32 = (f.wFormatTag == WAVE_FORMAT_IEEE_FLOAT
            || f.wFormatTag == WAVE_FORMAT_EXTENSIBLE)
            && f.wBitsPerSample == 32
            && usize::from(f.nBlockAlign) == ch * 4;
        let init = if float32 {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, fmt, None)
        } else {
            Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x8889_0008_u32 as i32, // AUDCLNT_E_UNSUPPORTED_FORMAT
            )))
        };
        CoTaskMemFree(Some(fmt as *const _));
        init?;
        let cap: IAudioCaptureClient = client.GetService()?;
        Ok((client, cap, ch))
    }
}

/// Kuras paket yang menunggu dan catat puncaknya.
///
/// # Safety
/// `cap` dari stream float32 dengan `ch` kanal.
unsafe fn drain(cap: &IAudioCaptureClient, ch: usize, out: &Peak) -> windows::core::Result<()> {
    // SAFETY: buffer hanya dibaca di antara GetBuffer dan ReleaseBuffer
    // dengan ukuran yang dilaporkan.
    unsafe {
        while cap.GetNextPacketSize()? > 0 {
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            if flags & BUFFERFLAGS_SILENT == 0 && !data.is_null() && frames > 0 {
                let s = std::slice::from_raw_parts(data.cast::<f32>(), frames as usize * ch);
                out.add(peak(s));
            }
            cap.ReleaseBuffer(frames)?;
        }
        Ok(())
    }
}

fn run(id: &str, sh: &Shared, started: &Sender<io::Result<bool>>) -> io::Result<()> {
    com_init().map_err(com_err)?;
    // SAFETY: pemanggilan COM standar pada thread ini; objek dilepas oleh Drop.
    unsafe {
        let en: windows::Win32::Media::Audio::IMMDeviceEnumerator = CoCreateInstance(
            &windows::Win32::Media::Audio::MMDeviceEnumerator,
            None,
            CLSCTX_ALL,
        )
        .map_err(com_err)?;
        let mic = device(&en, id)?;
        let (out_client, out_cap, out_ch) = open(&mic, false).map_err(com_err)?;
        // RAW gagal dibuka tidak menggagalkan meter keluar.
        let input = if raw_supported(&mic) {
            open(&mic, true).ok()
        } else {
            None
        };
        out_client.Start().map_err(com_err)?;
        let input = input.filter(|(c, _, _)| c.Start().is_ok());
        let _ = started.send(Ok(input.is_some()));
        let result = (|| -> windows::core::Result<()> {
            while !sh.stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(10));
                drain(&out_cap, out_ch, &sh.output)?;
                if let Some((_, cap, ch)) = &input {
                    drain(cap, *ch, &sh.input)?;
                }
            }
            Ok(())
        })();
        let _ = out_client.Stop();
        if let Some((c, _, _)) = &input {
            let _ = c.Stop();
        }
        result.map_err(com_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_ignores_non_finite_and_takes_absolute() {
        assert_eq!(peak(&[0.1, -0.5, f32::NAN, f32::INFINITY, 0.3]), 0.5);
        assert_eq!(peak(&[]), 0.0);
    }

    #[test]
    fn shared_peak_keeps_maximum_until_taken() {
        let p = Peak::default();
        p.add(0.2);
        p.add(0.7);
        p.add(0.4);
        p.add(f32::NAN);
        p.add(-1.0);
        assert_eq!(p.take(), 0.7);
        assert_eq!(p.take(), 0.0);
    }
}
