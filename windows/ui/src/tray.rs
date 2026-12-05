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
//! - Ikon berwarna saat efek aktif, abu-abu (salinan luminans dari ikon yang
//!   sama, dibuat sekali saat pasang) saat efek mati atau tidak berjalan.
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
use windows::Win32::Graphics::Gdi::{
    CreateDIBSection, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, FindWindowW, GetCursorPos,
    GetIconInfo, GetSystemMetrics, LoadImageW, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenuEx, ASFW_ANY,
    HICON, HMENU, ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR, MENU_ITEM_FLAGS, MFT_RADIOCHECK,
    MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SM_CXSMICON, SM_CYSMICON, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_NULL, WNDCLASSW,
    WS_OVERLAPPED,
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
    static ICON: RefCell<Option<Icons>> = const { RefCell::new(None) };
}

/// Ikon tray: berwarna (efek aktif) dan abu-abu (efek mati), plus yang
/// sedang tampil (dipakai lagi saat Explorer dimulai ulang).
#[derive(Clone, Copy)]
struct Icons {
    hwnd: HWND,
    color: HICON,
    gray: HICON,
    active: bool,
}

impl Icons {
    fn current(&self) -> HICON {
        if self.active || self.gray.is_invalid() {
            self.color
        } else {
            self.gray
        }
    }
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
    /// Pasang ikon. `tip`: teks saat kursor di atas ikon; `active`: efek
    /// sedang berjalan (ikon berwarna) atau tidak (abu-abu).
    pub fn install(handler: Handler, tip: &str, active: bool) -> windows::core::Result<Tray> {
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
                w!("MicStudio"),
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
        let color = load_icon(hinstance);
        let gray = gray_icon(color);
        let icons = Icons {
            hwnd,
            color,
            gray,
            active,
        };
        ICON.with(|i| *i.borrow_mut() = Some(icons));
        add_icon(hwnd, icons.current(), tip);
        Ok(Tray { hwnd })
    }

    /// Ganti tooltip dan ikon (berwarna bila efek berjalan, abu-abu bila mati).
    pub fn set_state(&self, tip: &str, active: bool) {
        let icon = ICON.with(|i| {
            let mut i = i.borrow_mut();
            i.as_mut().map(|ic| {
                ic.active = active;
                ic.current()
            })
        });
        let mut d = data(self.hwnd);
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        if let Some(icon) = icon {
            d.uFlags |= NIF_ICON;
            d.hIcon = icon;
        }
        copy_tip(&mut d, tip);
        // SAFETY: struktur valid selama panggilan.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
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
        if let Some(ic) = ICON.with(|i| i.borrow_mut().take()) {
            for icon in [ic.color, ic.gray] {
                if !icon.is_invalid() {
                    // SAFETY: ikon dari LoadImageW (tanpa LR_SHARED) atau
                    // CreateIconIndirect; masing-masing dilepas sekali.
                    unsafe {
                        let _ = DestroyIcon(icon);
                    }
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

/// Ubah piksel BGRA menjadi abu-abu (luminans Rec. 601), sedikit diterangkan
/// agar terbaca sebagai "mati" di taskbar gelap maupun terang. Alfa tetap.
pub fn gray_bgra(px: &mut [u8]) {
    for p in px.as_chunks_mut::<4>().0 {
        let l = 0.114 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.299 * f32::from(p[2]);
        let g = (l * 0.75 + 48.0).round().clamp(0.0, 255.0) as u8;
        p[0] = g;
        p[1] = g;
        p[2] = g;
    }
}

/// Salinan abu-abu dari `src` (bitmap warna 32 bit, mask sama). Ikon tidak
/// valid bila gagal; pemanggil lalu tetap memakai ikon berwarna.
pub fn gray_icon(src: HICON) -> HICON {
    if src.is_invalid() {
        return HICON::default();
    }
    let mut ii = ICONINFO::default();
    // SAFETY: `src` ikon valid; bitmap di `ii` milik kita dan dilepas di bawah.
    if unsafe { GetIconInfo(src, &mut ii) }.is_err() {
        return HICON::default();
    }
    let free = |b: HBITMAP| {
        if !b.is_invalid() {
            // SAFETY: bitmap milik kita, dilepas sekali.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
        }
    };
    let out = gray_from_info(&ii).unwrap_or_default();
    free(ii.hbmColor);
    free(ii.hbmMask);
    out
}

fn gray_from_info(ii: &ICONINFO) -> Option<HICON> {
    if ii.hbmColor.is_invalid() {
        return None;
    }
    let mut bm = BITMAP::default();
    // SAFETY: ukuran struktur benar; bitmap valid.
    let n = unsafe {
        GetObjectW(
            HGDIOBJ(ii.hbmColor.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut _),
        )
    };
    let (w, h) = (bm.bmWidth, bm.bmHeight);
    if n == 0 || !(1..=256).contains(&w) || !(1..=256).contains(&h) {
        return None;
    }
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // atas ke bawah
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut px = vec![0u8; (w * h * 4) as usize];
    // SAFETY: DC layar dilepas di bawah; buffer cukup untuk w*h piksel 32 bit.
    let hdc = unsafe { GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            hdc,
            ii.hbmColor,
            0,
            h as u32,
            Some(px.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    let result = (|| {
        if lines != h {
            return None;
        }
        gray_bgra(&mut px);
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: header 32 bit atas-ke-bawah di atas; `bits` diisi sistem.
        let dib =
            unsafe { CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
        if bits.is_null() {
            // SAFETY: bitmap milik kita.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(dib.0));
            }
            return None;
        }
        // SAFETY: DIB section berukuran w*h*4 byte, tidak tumpang tindih.
        unsafe { std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u8>(), px.len()) };
        let info = ICONINFO {
            fIcon: true.into(),
            hbmMask: ii.hbmMask,
            hbmColor: dib,
            ..Default::default()
        };
        // SAFETY: kedua bitmap valid; sistem menyalinnya ke ikon baru.
        let icon = unsafe { CreateIconIndirect(&info) }.ok();
        // SAFETY: bitmap milik kita, dilepas sekali (ikon punya salinan).
        unsafe {
            let _ = DeleteObject(HGDIOBJ(dib.0));
        }
        icon
    })();
    // SAFETY: DC dari GetDC di atas.
    unsafe {
        ReleaseDC(None, hdc);
    }
    result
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
        &format!("MicStudio: {}", m.status),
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
        "Effects on",
    );
    append(
        menu,
        MF_STRING | checked(m.autostart_on),
        CMD_AUTOSTART,
        "Start with Windows",
    );
    append(menu, MF_STRING, CMD_OPEN, "Open MicStudio");
    append(menu, MF_STRING, CMD_QUIT, "Exit (effects keep running)");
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
            if let Some(ic) = ICON.with(|i| *i.borrow()) {
                add_icon(ic.hwnd, ic.current(), "MicStudio");
            }
            LRESULT(0)
        }
        // SAFETY: penanganan bawaan untuk pesan lain.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::LR_LOADFROMFILE;

    #[test]
    fn gray_pixels_keep_alpha_and_equal_channels() {
        // BGRA: teal ikon, putih, hitam transparan.
        let mut px = [0xc8, 0xb4, 0x2a, 0xff, 255, 255, 255, 0x80, 0, 0, 0, 0];
        gray_bgra(&mut px);
        for p in px.as_chunks::<4>().0 {
            assert!(p[0] == p[1] && p[1] == p[2]);
        }
        assert_eq!([px[3], px[7], px[11]], [0xff, 0x80, 0]);
        // Putih tetap paling terang, hitam paling gelap (tetap terbaca).
        assert!(px[4] > px[0] && px[0] > px[8]);
    }

    /// Ikon asli dari berkas: salinan abu-abu punya ukuran dan mask yang sama,
    /// semua piksel R = G = B, dan alfa tidak berubah.
    #[test]
    fn gray_icon_from_app_icon() {
        let path = wide(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/micstudio.ico"));
        // SAFETY: path berakhiran nol; ikon dilepas di akhir tes.
        let src = unsafe {
            LoadImageW(
                None,
                PCWSTR(path.as_ptr()),
                IMAGE_ICON,
                32,
                32,
                LR_LOADFROMFILE,
            )
        }
        .map(|h| HICON(h.0))
        .expect("muat ikon");
        let gray = gray_icon(src);
        assert!(!gray.is_invalid(), "ikon abu-abu tidak dibuat");
        let read = |icon: HICON| -> Vec<u8> {
            let mut ii = ICONINFO::default();
            unsafe { GetIconInfo(icon, &mut ii) }.unwrap();
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 32,
                    biHeight: -32,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut px = vec![0u8; 32 * 32 * 4];
            unsafe {
                let hdc = GetDC(None);
                let n = GetDIBits(
                    hdc,
                    ii.hbmColor,
                    0,
                    32,
                    Some(px.as_mut_ptr().cast()),
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(None, hdc);
                let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
                let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
                assert_eq!(n, 32);
            }
            px
        };
        let (a, b) = (read(src), read(gray));
        assert!(
            a.as_chunks::<4>().0.iter().any(|p| p[0] != p[2]),
            "ikon asli berwarna"
        );
        for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
            assert!(q[0] == q[1] && q[1] == q[2]);
            assert_eq!(p[3], q[3], "alfa berubah");
        }
        unsafe {
            let _ = DestroyIcon(gray);
            let _ = DestroyIcon(src);
        }
    }
}
