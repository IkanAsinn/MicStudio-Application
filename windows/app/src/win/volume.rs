//! Gain mic lewat IAudioEndpointVolume (sensitivitas di level Windows).
//! BELUM DIUJI DI WINDOWS.
//! https://learn.microsoft.com/windows/win32/api/endpointvolume/nn-endpointvolume-iaudioendpointvolume

use std::io;

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::IMMDeviceEnumerator;
use windows::Win32::System::Com::CLSCTX_ALL;

use super::platform::device;

fn com_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

fn endpoint_volume(en: &IMMDeviceEnumerator, id: &str) -> io::Result<IAudioEndpointVolume> {
    let dev = device(en, id)?;
    // SAFETY: Activate standar untuk IAudioEndpointVolume.
    unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.map_err(com_err)
}

/// Skalar volume mic 0..1.
pub fn get_mic_gain(en: &IMMDeviceEnumerator, id: &str) -> io::Result<f32> {
    let v = endpoint_volume(en, id)?;
    // SAFETY: panggilan COM standar.
    let s = unsafe { v.GetMasterVolumeLevelScalar() }.map_err(com_err)?;
    Ok(if s.is_finite() {
        s.clamp(0.0, 1.0)
    } else {
        0.0
    })
}

/// Skalar volume mic 0..1 dan apakah mic dibisukan di Windows.
pub fn get_mic_gain_and_mute(en: &IMMDeviceEnumerator, id: &str) -> io::Result<(f32, bool)> {
    let v = endpoint_volume(en, id)?;
    // SAFETY: panggilan COM standar.
    let s = unsafe { v.GetMasterVolumeLevelScalar() }.map_err(com_err)?;
    // SAFETY: panggilan COM standar.
    let muted = unsafe { v.GetMute() }.map_err(com_err)?.as_bool();
    Ok((
        if s.is_finite() {
            s.clamp(0.0, 1.0)
        } else {
            0.0
        },
        muted,
    ))
}

/// Atur skalar volume mic. Nilai di-clamp ke 0..1; NaN ditolak.
pub fn set_mic_gain(en: &IMMDeviceEnumerator, id: &str, scalar: f32) -> io::Result<()> {
    if !scalar.is_finite() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid gain"));
    }
    let v = endpoint_volume(en, id)?;
    // SAFETY: panggilan COM standar; tanpa GUID konteks.
    unsafe { v.SetMasterVolumeLevelScalar(scalar.clamp(0.0, 1.0), std::ptr::null()) }
        .map_err(com_err)
}
