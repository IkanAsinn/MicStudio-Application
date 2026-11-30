//! Aplikasi Mic Studio (sisi kendali, di luar `audiodg.exe`).
//!
//! - [`install`]: pemasangan/pelepasan APO, logika portabel yang diuji di
//!   Linux dengan platform palsu;
//! - [`health`]: health check saat mulai (registrasi hilang, APO nonaktif);
//! - [`autostart`]: perintah autostart tertunda dan aturan penundaan;
//! - [`paths`]: lokasi data di ProgramData;
//! - [`dll_acl`]: aturan izin DLL APO (hanya admin/SYSTEM yang boleh menulis);
//! - `win` (hanya Windows): implementasi registry, COM, MMDevice,
//!   IAudioEndpointVolume, IMMNotificationClient. **BELUM DIUJI DI WINDOWS.**
//!
//! UI belum dibuat (menunggu keputusan kerangka UI; lihat DECISIONS.md).

pub mod autostart;
pub mod dll_acl;
pub mod health;
pub mod install;
pub mod paths;

#[cfg(windows)]
pub mod win;
