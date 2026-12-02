//! Ikon tray dan menunya (D46), Win32 langsung. **BELUM DIUJI DI WINDOWS.**
//!
//! - Ikon di area notifikasi (`Shell_NotifyIconW`, versi 4) dengan jendela
//!   tersembunyi milik thread UI. Pesannya diproses oleh loop pesan Slint
//!   (winit memanggil `DispatchMessageW` untuk semua jendela thread ini).
//! - Klik kiri: buka jendela. Klik kanan atau tombol menu: menu native
//!   (`TrackPopupMenuEx`), yang bisa dipakai keyboard dan pembaca layar.
//! - Satu instance per sesi login: mutex bernama di namespace `Local\`.
//!   Instance kedua meminta instance pertama memunculkan jendelanya lalu
//!   keluar. Pesan yang diterima jendela tersembunyi hanya membuka jendela
//!   atau menampilkan menu; pilihan menu selalu butuh klik pengguna.
//! - Ikon dipasang ulang saat Explorer dimulai ulang (`TaskbarCreated`).
//!
//! Modul ini tidak tahu tentang Slint: aksi diteruskan lewat [`Handler`].
//!
//! https://learn.microsoft.com/windows/win32/shell/notification-area
//! https://learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, FindWindowW, GetCursorPos, GetSystemMetrics,
    LoadImageW, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    SetMenuDefaultItem, TrackPopupMenuEx, ASFW_ANY, HICON, HMENU, IMAGE_ICON, LR_DEFAULTCOLOR,
    MENU_ITEM_FLAGS, MFT_RADIOCHECK, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SM_CXSMICON,
    SM_CYSMICON, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP,
    WM_CONTEXTMENU, WM_NULL, WNDCLASSW, WS_OVERLAPPED,
};

const CLASS: PCWSTR = w!("MicStudioUi.Tray");
const MUTEX: PCWSTR = w!("Local\\MicStudioUi.SingleInstance");
/// Pesan dari ikon tray.
const WM_TRAY: u32 = WM_APP + 1;
/// Instance kedua meminta jendela dimunculkan.
const WM_OPEN: u32 = WM_APP + 2;
/// `NIN_SELECT | NINF_KEY`: ikon dipilih dengan keyboard (Enter/Spasi).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const ICON_ID: u32 = 1;
/// Ikon aplikasi di resource exe (`winresource::set_icon` memakai ID 1).
const APP_ICON_RESOURCE: u16 = 1;

/// Perintah menu. Nomor 0 berarti menu ditutup tanpa pilihan.
const CMD_OPEN: usize = 1;
const CMD_EFFECTS: usize = 2;
const CMD_AUTOSTART: usize = 3;
const CMD_QUIT: usize = 4;
const CMD_PRESET0: usize = 100;

/// Aksi dari tray untuk aplikasi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    SelectPreset(usize),
    ToggleEffects,
    ToggleAutostart,
    Quit,
}

/// Isi menu saat dibuka.
pub struct Menu {
    pub status: String,
    pub presets: Vec<(String, bool)>,
    pub effects_on: bool,
    pub autostart_on: bool,
}

/// Penyedia isi menu dan penerima aksi (dipanggil di thread UI).
pub struct Handler {
    pub menu: Box<dyn Fn() -> Menu>,
    pub action: Box<dyn Fn(Action)>,
}

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
    static ICON: RefCell<Option<(HWND, HICON)>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Kunci satu instance. `None` bila instance lain sudah berjalan.
pub struct Instance(HANDLE);

impl Instance {
    pub fn acquire() -> Option<Instance> {
        // SAFETY: nama konstan berakhiran nol; handle ditutup di Drop.
        let h = unsafe { CreateMutexW(None, false, MUTEX) }.ok()?;
        // SAFETY: dibaca segera setelah CreateMutexW pada thread yang sama.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: handle milik kita, ditutup sekali.
            unsafe {
                let _ = CloseHandle(h);
            }
            return None;
        }
        Some(Instance(h))
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: handle milik kita, ditutup sekali.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Minta instance yang sudah berjalan memunculkan jendelanya.
pub fn signal_open() -> bool {
    // SAFETY: nama kelas konstan; pesan tanpa data.
    unsafe {
        let Ok(hwnd) = FindWindowW(CLASS, PCWSTR::null()) else {
            return false;
        };
        // Izinkan instance itu membawa jendelanya ke depan.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        PostMessageW(Some(hwnd), WM_OPEN, WPARAM(0), LPARAM(0)).is_ok()
    }
}

/// Ikon tray yang terpasang. Dilepas saat drop.
pub struct Tray {
    hwnd: HWND,
}

impl Tray {
    /// Pasang ikon. `tip`: teks saat kursor di atas ikon.
    pub fn install(handler: Handler, tip: &str) -> windows::core::Result<Tray> {
        HANDLER.with(|h| *h.borrow_mut() = Some(handler));
        // SAFETY: modul exe ini; kelas didaftarkan sekali per proses
        // (gagal "sudah ada" diabaikan karena kelasnya sama).
        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(PCWSTR::null())? }.into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: struktur valid selama panggilan.
        unsafe { RegisterClassW(&wc) };
        // Jendela tingkat atas yang tidak pernah ditampilkan (bukan
        // message-only), agar menerima siaran `TaskbarCreated`.
        // SAFETY: kelas terdaftar di atas; tanpa parameter tambahan.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                w!("Mic Studio"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )?
        };
        let icon = load_icon(hinstance);
        ICON.with(|i| *i.borrow_mut() = Some((hwnd, icon)));
        add_icon(hwnd, icon, tip);
        Ok(Tray { hwnd })
    }

    /// Ganti teks tooltip (mis. setelah efek dinyalakan).
    pub fn set_tip(&self, tip: &str) {
        let mut d = data(self.hwnd);
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_tip(&mut d, tip);
        // SAFETY: struktur valid selama panggilan.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let d = data(self.hwnd);
        // SAFETY: ikon dan jendela milik kita, dilepas sekali.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            let _ = DestroyWindow(self.hwnd);
        }
        if let Some((_, icon)) = ICON.with(|i| i.borrow_mut().take()) {
            if !icon.is_invalid() {
                // SAFETY: ikon dari LoadImageW (tanpa LR_SHARED).
                unsafe {
                    let _ = DestroyIcon(icon);
                }
            }
        }
        HANDLER.with(|h| *h.borrow_mut() = None);
    }
}

fn load_icon(hinstance: HINSTANCE) -> HICON {
    // SAFETY: ID resource numerik (MAKEINTRESOURCE); ukuran ikon kecil sistem.
    unsafe {
        LoadImageW(
            Some(hinstance),
            PCWSTR(APP_ICON_RESOURCE as usize as *const u16),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
    }
    .map(|h| HICON(h.0))
    .unwrap_or_default()
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn copy_tip(d: &mut NOTIFYICONDATAW, tip: &str) {
    let w: Vec<u16> = tip.encode_utf16().take(d.szTip.len() - 1).collect();
    d.szTip[..w.len()].copy_from_slice(&w);
    d.szTip[w.len()] = 0;
}

fn add_icon(hwnd: HWND, icon: HICON, tip: &str) {
    let mut d = data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = icon;
    copy_tip(&mut d, tip);
    // SAFETY: struktur valid selama panggilan.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

fn dispatch(a: Action) {
    HANDLER.with(|h| {
        if let Ok(h) = h.try_borrow() {
            if let Some(h) = h.as_ref() {
                (h.action)(a);
            }
        }
    });
}

fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
    let t = wide(text);
    // SAFETY: menu valid; teks hidup selama panggilan (Windows menyalinnya).
    unsafe {
        let _ = AppendMenuW(menu, flags, id, PCWSTR(t.as_ptr()));
    }
}

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on {
        MF_CHECKED
    } else {
        MENU_ITEM_FLAGS(0)
    }
}

/// Tampilkan menu di posisi kursor dan kembalikan pilihan.
fn show_menu(hwnd: HWND) -> Option<Action> {
    let m = HANDLER.with(|h| {
        h.try_borrow()
            .ok()
            .and_then(|h| h.as_ref().map(|h| (h.menu)()))
    })?;
    // SAFETY: menu dibuat dan dihancurkan di fungsi ini.
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    append(
        menu,
        MF_STRING | MF_GRAYED,
        0,
        &format!("Mic Studio: {}", m.status),
    );
    append(menu, MF_SEPARATOR, 0, "");
    for (i, (name, on)) in m.presets.iter().enumerate() {
        append(
            menu,
            MF_STRING | MENU_ITEM_FLAGS(MFT_RADIOCHECK.0) | checked(*on),
            CMD_PRESET0 + i,
            name,
        );
    }
    append(menu, MF_SEPARATOR, 0, "");
    append(
        menu,
        MF_STRING | checked(m.effects_on),
        CMD_EFFECTS,
        "Efek aktif",
    );
    append(
        menu,
        MF_STRING | checked(m.autostart_on),
        CMD_AUTOSTART,
        "Mulai bersama Windows",
    );
    append(menu, MF_STRING, CMD_OPEN, "Buka Mic Studio");
    append(menu, MF_STRING, CMD_QUIT, "Keluar (efek tetap berjalan)");
    let mut pt = POINT::default();
    // SAFETY: menu dan jendela valid. SetForegroundWindow dan WM_NULL
    // diperlukan agar menu tertutup saat klik di luar (dokumentasi
    // TrackPopupMenu).
    let cmd = unsafe {
        let _ = SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let r = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        r.0 as usize
    };
    match cmd {
        CMD_OPEN => Some(Action::Open),
        CMD_EFFECTS => Some(Action::ToggleEffects),
        CMD_AUTOSTART => Some(Action::ToggleAutostart),
        CMD_QUIT => Some(Action::Quit),
        c if c >= CMD_PRESET0 && c - CMD_PRESET0 < m.presets.len() => {
            Some(Action::SelectPreset(c - CMD_PRESET0))
        }
        _ => None,
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // `TaskbarCreated` didaftarkan sistem; nilainya sama untuk semua proses.
    // SAFETY: nama konstan.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    match msg {
        WM_TRAY => {
            // Versi 4: kata rendah lParam = peristiwa.
            match (lparam.0 as u32) & 0xFFFF {
                NIN_SELECT | NIN_KEYSELECT => dispatch(Action::Open),
                WM_CONTEXTMENU => {
                    if let Some(a) = show_menu(hwnd) {
                        dispatch(a);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_OPEN => {
            dispatch(Action::Open);
            LRESULT(0)
        }
        m if m != 0 && m == taskbar_created => {
            if let Some((h, icon)) = ICON.with(|i| *i.borrow()) {
                add_icon(h, icon, "Mic Studio");
            }
            LRESULT(0)
        }
        // SAFETY: penanganan bawaan untuk pesan lain.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
