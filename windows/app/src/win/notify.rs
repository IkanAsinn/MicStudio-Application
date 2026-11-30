//! Pemantau perangkat (IMMNotificationClient): cabut/pasang headset dan
//! perubahan perangkat default. Callback COM hanya mengirim event ke kanal;
//! semua kerja dilakukan di thread aplikasi (callback tidak boleh memblok).
//! BELUM DIUJI DI WINDOWS.
//! https://learn.microsoft.com/windows/win32/api/mmdeviceapi/nn-mmdeviceapi-immnotificationclient

use std::io;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    DEVICE_STATE, DEVICE_STATE_ACTIVE,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    /// Perangkat menjadi aktif (dipasang).
    Arrived(String),
    /// Perangkat tidak aktif lagi (dicabut/dinonaktifkan).
    Departed(String),
    DefaultChanged,
}

#[implement(IMMNotificationClient)]
struct Client {
    tx: Mutex<Sender<DeviceEvent>>,
}

impl Client {
    fn send(&self, e: DeviceEvent) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(e);
        }
    }
}

fn id_of(p: &PCWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: string dari Windows, berakhiran nol.
    unsafe { p.to_string() }.unwrap_or_default()
}

impl IMMNotificationClient_Impl for Client_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> windows::core::Result<()> {
        let id = id_of(id);
        self.send(if state == DEVICE_STATE_ACTIVE {
            DeviceEvent::Arrived(id)
        } else {
            DeviceEvent::Departed(id)
        });
        Ok(())
    }
    fn OnDeviceAdded(&self, id: &PCWSTR) -> windows::core::Result<()> {
        self.send(DeviceEvent::Arrived(id_of(id)));
        Ok(())
    }
    fn OnDeviceRemoved(&self, id: &PCWSTR) -> windows::core::Result<()> {
        self.send(DeviceEvent::Departed(id_of(id)));
        Ok(())
    }
    fn OnDefaultDeviceChanged(
        &self,
        _: EDataFlow,
        _: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        self.send(DeviceEvent::DefaultChanged);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Pendaftaran aktif; dilepas saat di-drop.
pub struct DeviceWatcher {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl DeviceWatcher {
    pub fn start(enumerator: &IMMDeviceEnumerator) -> io::Result<(Self, Receiver<DeviceEvent>)> {
        let (tx, rx) = channel();
        let client: IMMNotificationClient = Client { tx: Mutex::new(tx) }.into();
        // SAFETY: panggilan COM standar.
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok((
            Self {
                enumerator: enumerator.clone(),
                client,
            },
            rx,
        ))
    }
}

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        // SAFETY: mendaftar ulang objek yang sama yang didaftarkan di start.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.client);
        }
    }
}
