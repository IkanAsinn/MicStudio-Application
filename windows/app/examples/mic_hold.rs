//! Alat uji (bukan bagian produk): buka mic lewat WASAPI capture (shared)
//! selama N detik, lalu tutup normal. Dipakai di VM untuk uji penanda
//! inisialisasi (NEXT_STEPS_WINDOWS.md, Lapisan 2 nomor 5): membuka mic
//! memicu LockForProcess pada APO, menutupnya memicu UnlockForProcess.
//! Data audio dibuang; tidak ada yang ditulis ke disk atau jaringan. Yang
//! dicetak hanya level RMS per detik (dBFS) bila format mix float32, untuk
//! membuktikan efek APO bekerja (mis. saklar efek dan gain), beserta jumlah
//! paket bertanda `AUDCLNT_BUFFERFLAGS_SILENT` (Windows mengirim paket diam
//! bila izin mic aplikasi desktop belum diberikan).
//!
//! Pemakaian: `mic_hold <detik> [id-endpoint]` (tanpa id: mic default).
//! Keluar 0 bila stream berhasil dibuka dan ditutup.

#[cfg(windows)]
fn main() {
    let mut args = std::env::args().skip(1);
    let secs: u64 = args
        .next()
        .and_then(|s| s.parse().ok())
        .filter(|&s| s <= 86_400)
        .unwrap_or(10);
    let endpoint = args.next();
    match win::hold(secs, endpoint.as_deref()) {
        Ok(frames) => println!("mic_hold: selesai, {frames} frame dibaca"),
        Err(e) => {
            eprintln!("mic_hold: gagal: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("mic_hold hanya untuk Windows");
    std::process::exit(1);
}

#[cfg(windows)]
mod win {
    use std::time::{Duration, Instant};

    use windows::core::{Result, HSTRING};
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    pub fn hold(secs: u64, endpoint: Option<&str>) -> Result<u64> {
        // SAFETY: pemanggilan COM standar; objek dilepas oleh Drop, format
        // mix dibebaskan dengan CoTaskMemFree setelah dipakai.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = match endpoint {
                Some(id) => en.GetDevice(&HSTRING::from(id))?,
                None => en.GetDefaultAudioEndpoint(eCapture, eConsole)?,
            };
            println!(
                "mic_hold: endpoint {}",
                dev.GetId()?.to_string().unwrap_or_default()
            );
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let fmt = client.GetMixFormat()?;
            let channels = usize::from((*fmt).nChannels).max(1);
            // Mode shared: format mix float32. Selain itu level tidak diukur.
            let float32 =
                (*fmt).wBitsPerSample == 32 && usize::from((*fmt).nBlockAlign) == channels * 4;
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, fmt, None);
            CoTaskMemFree(Some(fmt as *const _));
            init?;
            let cap: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            println!("mic_hold: stream dibuka, menahan {secs} detik");
            let start = Instant::now();
            let end = start + Duration::from_secs(secs);
            let mut total = 0u64;
            let (mut sum_sq, mut count, mut sec) = (0f64, 0u64, 0u64);
            // Paket bertanda AUDCLNT_BUFFERFLAGS_SILENT (0x2) dalam detik berjalan.
            let mut silent = 0u64;
            while Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
                while cap.GetNextPacketSize()? > 0 {
                    let mut data = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    if flags & 0x2 != 0 {
                        silent += 1;
                    }
                    // Hanya level yang dihitung; sampel tidak disimpan.
                    if float32 && !data.is_null() && frames > 0 {
                        let n = frames as usize * channels;
                        // SAFETY: GetBuffer memberi `frames` frame float32 interleaved.
                        let s = std::slice::from_raw_parts(data.cast::<f32>(), n);
                        sum_sq += s.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>();
                        count += n as u64;
                    }
                    cap.ReleaseBuffer(frames)?;
                    total += u64::from(frames);
                }
                let now_sec = start.elapsed().as_secs();
                if now_sec > sec {
                    if float32 && count > 0 {
                        let rms = (sum_sq / count as f64).sqrt();
                        let db = if rms > 0.0 {
                            20.0 * rms.log10()
                        } else {
                            f64::NEG_INFINITY
                        };
                        println!("mic_hold: t={now_sec}s rms={db:.1} dBFS silent={silent}");
                    }
                    (sum_sq, count, sec, silent) = (0.0, 0, now_sec, 0);
                }
            }
            client.Stop()?;
            Ok(total)
        }
    }
}
