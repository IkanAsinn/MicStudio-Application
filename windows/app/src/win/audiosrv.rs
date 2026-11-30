//! Restart layanan audio Windows (`Audiosrv`). BELUM DIUJI DI WINDOWS.
//!
//! Windows hanya memasang efek APO saat stream dibangun ulang. Tanpa restart,
//! APO baru (atau pelepasannya) baru berlaku saat aplikasi membuka ulang mic.
//! Restart `Audiosrv` juga menghentikan `audiodg.exe`, sehingga DLL lama
//! dilepas. Suara semua aplikasi terputus beberapa detik, jadi hanya
//! dijalankan atas permintaan (`--restart-audio`).
//!
//! Setara `Restart-Service Audiosrv -Force`: layanan yang bergantung pada
//! Audiosrv dan sedang berjalan dihentikan dulu, lalu dijalankan kembali.
//! Memakai API Service Control Manager langsung, tanpa menjalankan proses
//! lain (tidak bergantung PATH).

use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, EnumDependentServicesW, OpenSCManagerW, OpenServiceW,
    QueryServiceStatusEx, StartServiceW, ENUM_SERVICE_STATUSW, SC_HANDLE, SC_MANAGER_CONNECT,
    SC_STATUS_PROCESS_INFO, SERVICE_ACTIVE, SERVICE_CONTROL_STOP, SERVICE_ENUMERATE_DEPENDENTS,
    SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS,
    SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOPPED,
};

use super::wide;

const SERVICE_NAME: &str = "Audiosrv";
/// Batas tunggu per layanan untuk berhenti atau berjalan.
const TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(200);
/// Batas jumlah layanan dependen yang ditangani (Windows normal: sedikit).
const MAX_DEPENDENTS: usize = 32;

struct Svc(SC_HANDLE);
impl Drop for Svc {
    fn drop(&mut self) {
        // SAFETY: handle SCM valid milik kita, ditutup sekali.
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn open(scm: &Svc, name: &str, access: u32) -> Result<Svc, String> {
    let n = wide(name);
    // SAFETY: nama berakhiran nol; handle dibungkus `Svc`.
    unsafe { OpenServiceW(scm.0, PCWSTR(n.as_ptr()), access) }
        .map(Svc)
        .map_err(|e| format!("tidak bisa membuka layanan {name}: {e}"))
}

fn state(s: &Svc) -> Result<SERVICE_STATUS_CURRENT_STATE, String> {
    let mut st = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0u32;
    // SAFETY: buffer sebesar SERVICE_STATUS_PROCESS, ditulis oleh Win32.
    let buf = unsafe {
        std::slice::from_raw_parts_mut(
            (&mut st as *mut SERVICE_STATUS_PROCESS).cast::<u8>(),
            std::mem::size_of::<SERVICE_STATUS_PROCESS>(),
        )
    };
    // SAFETY: handle valid dengan SERVICE_QUERY_STATUS.
    unsafe { QueryServiceStatusEx(s.0, SC_STATUS_PROCESS_INFO, Some(buf), &mut needed) }
        .map_err(|e| format!("status layanan: {e}"))?;
    Ok(st.dwCurrentState)
}

fn wait_for(s: &Svc, name: &str, want: SERVICE_STATUS_CURRENT_STATE) -> Result<(), String> {
    let start = Instant::now();
    loop {
        if state(s)? == want {
            return Ok(());
        }
        if start.elapsed() > TIMEOUT {
            return Err(format!(
                "layanan {name} tidak berganti status dalam {TIMEOUT:?}"
            ));
        }
        std::thread::sleep(POLL);
    }
}

fn stop(s: &Svc, name: &str) -> Result<(), String> {
    if state(s)? == SERVICE_STOPPED {
        return Ok(());
    }
    let mut st = SERVICE_STATUS::default();
    // SAFETY: handle valid dengan SERVICE_STOP. Galat (mis. sudah berhenti
    // atau sedang berhenti) tidak fatal; hasilnya dipastikan lewat wait_for.
    let _ = unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) };
    wait_for(s, name, SERVICE_STOPPED)
}

fn start(s: &Svc, name: &str) -> Result<(), String> {
    if state(s)? == SERVICE_RUNNING {
        return Ok(());
    }
    // SAFETY: handle valid dengan SERVICE_START; tanpa argumen.
    // Galat "sudah berjalan" tidak fatal; hasilnya dipastikan lewat wait_for.
    let _ = unsafe { StartServiceW(s.0, None) };
    wait_for(s, name, SERVICE_RUNNING)
}

/// Nama layanan yang bergantung pada `s` dan sedang aktif, dalam urutan
/// berhenti yang benar (urutan dari Windows).
fn active_dependents(s: &Svc) -> Result<Vec<String>, String> {
    let mut needed = 0u32;
    let mut count = 0u32;
    // SAFETY: panggilan pertama tanpa buffer hanya mengisi ukuran.
    let first =
        unsafe { EnumDependentServicesW(s.0, SERVICE_ACTIVE, None, 0, &mut needed, &mut count) };
    if first.is_ok() || needed == 0 {
        return Ok(Vec::new());
    }
    if needed as usize > 64 * 1024 {
        return Err("daftar layanan dependen terlalu besar".into());
    }
    // u64 menjamin alignment untuk ENUM_SERVICE_STATUSW.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let ptr = buf.as_mut_ptr().cast::<ENUM_SERVICE_STATUSW>();
    // SAFETY: buffer berukuran >= `needed` byte dan ter-align.
    unsafe {
        EnumDependentServicesW(
            s.0,
            SERVICE_ACTIVE,
            Some(ptr),
            (buf.len() * 8) as u32,
            &mut needed,
            &mut count,
        )
    }
    .map_err(|e| format!("daftar layanan dependen: {e}"))?;
    let count = count as usize;
    if count > MAX_DEPENDENTS {
        return Err("layanan dependen terlalu banyak".into());
    }
    let mut names = Vec::with_capacity(count);
    for i in 0..count {
        // SAFETY: `count` entri valid di awal buffer; string menunjuk ke dalam buffer.
        let name: PWSTR = unsafe { (*ptr.add(i)).lpServiceName };
        let name = unsafe { name.to_string() }.map_err(|e| e.to_string())?;
        names.push(name);
    }
    Ok(names)
}

/// Hentikan lalu jalankan ulang `Audiosrv` (dan dependennya yang berjalan).
/// Butuh hak admin.
pub fn restart() -> Result<(), String> {
    // SAFETY: mesin lokal, database default; handle dibungkus `Svc`.
    let scm = Svc(
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
            .map_err(|e| format!("Service Control Manager: {e}"))?,
    );
    let ctl = SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS;
    let audio = open(&scm, SERVICE_NAME, ctl | SERVICE_ENUMERATE_DEPENDENTS)?;
    let deps = active_dependents(&audio)?;
    let dep_handles = deps
        .iter()
        .map(|d| open(&scm, d, ctl).map(|h| (d.as_str(), h)))
        .collect::<Result<Vec<_>, _>>()?;

    let mut stopped = Ok(());
    for (name, h) in &dep_handles {
        if let Err(e) = stop(h, name) {
            stopped = Err(e);
            break;
        }
    }
    if stopped.is_ok() {
        stopped = stop(&audio, SERVICE_NAME);
    }
    // Selalu coba jalankan kembali semuanya, juga bila berhenti gagal, agar
    // audio tidak tertinggal mati.
    let started = start(&audio, SERVICE_NAME);
    let mut dep_err = None;
    for (name, h) in dep_handles.iter().rev() {
        if let Err(e) = start(h, name) {
            dep_err.get_or_insert(e);
        }
    }
    started.map_err(|e| {
        format!("{e}. Audio mungkin mati: jalankan Start-Service Audiosrv sebagai admin")
    })?;
    stopped?;
    if let Some(e) = dep_err {
        return Err(e);
    }
    Ok(())
}
