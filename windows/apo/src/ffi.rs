//! C ABI yang dipanggil shim COM C++ (`shim/MicStudioApo.cpp`).
//!
//! Kode di berkas ini portabel dan diuji di Linux (lewat `harness-stub` dan
//! tes di bawah). Pemanggilan dari `audiodg.exe` lewat shim C++ **belum diuji
//! di Windows**.
//!
//! Aturan batas FFI:
//! - setiap fungsi dibungkus `catch_unwind`; panic tidak pernah melewati FFI;
//! - setelah panic, objek ditandai "poisoned" dan selanjutnya hanya menyalin
//!   masukan ke keluaran (fail-open);
//! - pointer null, ukuran aneh, dan format tak didukung -> salin apa adanya;
//! - `msapo_process` bebas alokasi dan lock (thread audio). Fungsi lain
//!   dipanggil dari thread non-real-time (LockForProcess, IPC).

use std::cell::UnsafeCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use dsp_core::exchange::{self, ParamReceiver, ParamSender};
use dsp_core::handoff::SuppressorSlot;
use dsp_core::ns::deepfilter::{DfnSuppressor, Model};
use dsp_core::ns::rnnoise::RnnoiseSuppressor;
use dsp_core::{
    format_supported, ChainParams, CompiledParams, FormatAdapter, NsProfile, Processor,
};
use preset::{decide_active, ActiveDecision};
use std::sync::Arc;

use crate::init_guard::{FileMarker, GuardDecision, InitGuard, ProcessState};
use crate::install_state::{InstallState, INSTALL_STATE_FILE};

/// Versi ABI; shim C++ menolak DLL dengan versi berbeda.
/// Versi 2: `msapo_open` menerima id endpoint.
pub const MSAPO_ABI_VERSION: u32 = 3;
/// Batas frame per panggilan (pengaman terhadap nilai liar dari host).
pub const MAX_FRAMES_PER_CALL: u32 = 1 << 16;

pub const MSAPO_OK: i32 = 0;
/// Audio disalin apa adanya (bypass/fail-open). Bukan kesalahan fatal.
pub const MSAPO_PASSTHROUGH: i32 = 1;
pub const MSAPO_E_INVALID: i32 = -1;
pub const MSAPO_E_PANIC: i32 = -2;

pub const ACTIVE_FILE: &str = "active.json";
/// Subfolder yang bisa ditulis satu akun pengguna (aplikasi tray tanpa
/// admin), berisi [`ACTIVE_FILE`] (D42). Isinya tidak tepercaya: dibaca
/// dengan batas ukuran dan tanpa mengikuti tautan.
pub const USER_DIR: &str = "user";
pub const GUARD_FILE: &str = "apo-guard.json";
/// Subfolder penanda inisialisasi. Hanya folder ini yang boleh ditulisi
/// `audiodg.exe` (LOCAL SERVICE); sisanya hanya-baca baginya. Dibuat oleh
/// pemasang; APO tidak pernah membuat folder. Bila tidak ada, penanda tidak
/// bisa ditulis dan APO bypass (fail-open).
pub const GUARD_DIR: &str = "guard";

/// Lokasi penanda inisialisasi di folder data.
/// Status penanda inisialisasi milik proses ini (satu `audiodg.exe`), dipakai
/// bersama semua instance APO. Lock hanya diambil di `msapo_open` dan
/// `msapo_close` (LockForProcess/UnlockForProcess), tidak di `msapo_process`.
static PROCESS_GUARD: std::sync::Mutex<ProcessState> = std::sync::Mutex::new(ProcessState::new());

fn with_process_guard<R>(f: impl FnOnce(&mut ProcessState) -> R) -> R {
    // Mutex teracuni (panic di tengah) tetap dipakai: isinya hanya penghitung.
    let mut g = PROCESS_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut g)
}

pub fn guard_path(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join(GUARD_DIR).join(GUARD_FILE)
}

/// Lokasi konfigurasi aktif: `<data>\user\active.json` (D42).
pub fn active_path(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join(USER_DIR).join(ACTIVE_FILE)
}

/// Baca konfigurasi aktif dari folder pengguna: batas ukuran, dan tautan,
/// hardlink, atau bukan-berkas dianggap tidak ada (efek mati, fail-open).
pub(crate) fn read_active(path: &Path) -> Option<Vec<u8>> {
    preset::fsio::read_limited_nofollow(path, preset::settings::MAX_ACTIVE_BYTES).ok()
}

/// **Hanya build debug** (CLSID debug), untuk uji penanda inisialisasi di VM
/// (NEXT_STEPS_WINDOWS.md, Lapisan 2 nomor 5): bila berkas ini ada di folder
/// `guard`, `msapo_open` menghentikan `audiodg.exe` tepat setelah penanda
/// dinaikkan, meniru crash. Setelah [`crate::init_guard::MAX_PENDING`] crash,
/// penanda memberi bypass sebelum titik ini, jadi crash berhenti sendiri.
/// Hanya admin (dan LOCAL SERVICE) yang bisa menulis di `guard`. Tidak ada di
/// build rilis.
#[cfg(debug_assertions)]
pub const DEBUG_CRASH_FILE: &str = "debug-crash-on-open";

/// Pemicu crash uji ada (berkas biasa, bukan tautan). Hanya build debug.
#[cfg(debug_assertions)]
fn debug_crash_requested(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir.join(GUARD_DIR).join(DEBUG_CRASH_FILE)).is_ok_and(|m| m.is_file())
}

/// State milik thread audio.
struct RtState {
    processor: Processor,
    rx: ParamReceiver<CompiledParams>,
    /// Mic selain mono 48 kHz (D49): penggabungan kanal dan resampling ke
    /// rantai mono 48 kHz. `None` = jalur langsung mono 48 kHz.
    adapter: Option<FormatAdapter>,
}

/// Keadaan pergantian profil noise suppression (sisi kontrol).
struct NsCtl {
    /// Profil yang diminta `active.json`.
    want: NsProfile,
    /// Model yang sedang dipakai thread audio (Hemat = RNNoise).
    have: NsProfile,
    /// Model yang sedang ditawarkan lewat `ns_slot`.
    offered: Option<NsProfile>,
    /// Rantai punya NS yang bisa ditukar (RNNoise 48 kHz, efek diizinkan).
    swappable: bool,
}

/// Objek APO yang dipegang shim C++ (pointer opak).
pub struct MsApo {
    rt: UnsafeCell<Option<RtState>>,
    tx: Mutex<ParamSender<CompiledParams>>,
    channels: u32,
    /// Rate rantai: 48 kHz bila format disesuaikan, selain itu rate perangkat.
    chain_rate: u32,
    /// Format perangkat tidak bisa diproses: selalu disalin apa adanya.
    unsupported: bool,
    latency_frames: u32,
    /// Saklar Efek Aktif/Mati yang diminta (dibaca thread audio tiap blok).
    effects_wanted: AtomicBool,
    /// Bila false (penanda inisialisasi memberi bypass), efek tidak pernah
    /// aktif dan audio disalin tanpa tunda. Konfigurasi hilang/rusak tidak
    /// mengubah ini: efek mati, tapi instance tetap dipantau agar perbaikan
    /// `active.json` berlaku tanpa membuka ulang stream.
    effects_allowed: bool,
    poisoned: AtomicBool,
    /// Serah-terima model NS ke thread audio (pergantian profil, D58).
    ns_slot: SuppressorSlot,
    /// Sisi kontrol pergantian profil; hanya thread pemantau dan tes.
    ns_ctl: Mutex<NsCtl>,
    guard_path: Option<PathBuf>,
    /// Terdaftar di pemantau `active.json` (`reload`), hanya dari `msapo_open`.
    reloading: bool,
}

// SAFETY: `rt` hanya diakses dari thread audio (msapo_process/msapo_reset,
// yang menurut kontrak APO tidak berjalan bersamaan). Semua field lain
// atomik atau dilindungi Mutex (hanya di sisi kontrol).
unsafe impl Sync for MsApo {}
unsafe impl Send for MsApo {}

impl MsApo {
    /// Buat objek. `config` = isi `active.json` (None = tidak ada).
    pub fn new(
        sample_rate: u32,
        channels: u32,
        config: Option<&[u8]>,
        guard: GuardDecision,
    ) -> Option<Self> {
        let decision = decide_active(config);
        let (params, effects, profile, allowed) = match (&decision, &guard) {
            (_, GuardDecision::Bypass(_)) => {
                (ChainParams::default(), false, NsProfile::Hemat, false)
            }
            // Konfigurasi hilang/rusak: efek mati (fail-open), tapi perubahan
            // `active.json` berikutnya tetap diterapkan.
            (ActiveDecision::Bypass(_), GuardDecision::Proceed) => {
                (ChainParams::default(), false, NsProfile::Hemat, true)
            }
            (
                ActiveDecision::Apply {
                    params,
                    effects_enabled,
                    profile,
                },
                GuardDecision::Proceed,
            ) => (*params, *effects_enabled, *profile, true),
        };
        // Mono 48 kHz memakai jalur langsung. Format lain yang didukung
        // disesuaikan ke rantai mono 48 kHz (D49); sisanya disalin apa adanya.
        let native = channels == 1 && sample_rate == dsp_core::SAMPLE_RATE;
        let adapter = if native {
            None
        } else {
            FormatAdapter::new(sample_rate, channels)
        };
        let unsupported = !native && adapter.is_none();
        let chain_rate = if adapter.is_some() {
            dsp_core::SAMPLE_RATE
        } else {
            sample_rate
        };
        let mut processor = Processor::new(chain_rate, profile).ok()?;
        let compiled = CompiledParams::compile(&params, chain_rate);
        processor.apply_compiled(&compiled);
        let effects = effects && allowed && !unsupported;
        processor.set_effects_enabled(effects);
        processor.reset();
        // Fail-open dan format tak didukung disalin langsung (tanpa tunda).
        let latency_frames = match (&adapter, allowed && !unsupported) {
            (_, false) => 0,
            (Some(a), true) => a.latency(sample_rate, processor.latency()) as u32,
            (None, true) => processor.latency() as u32,
        };
        let (tx, rx) = exchange::channel(compiled);
        let swappable = allowed && !unsupported && processor.suppressor_name() == Some("rnnoise");
        Some(Self {
            rt: UnsafeCell::new(Some(RtState {
                processor,
                rx,
                adapter,
            })),
            tx: Mutex::new(tx),
            channels,
            chain_rate,
            unsupported,
            latency_frames,
            effects_wanted: AtomicBool::new(effects),
            effects_allowed: allowed,
            poisoned: AtomicBool::new(false),
            ns_slot: SuppressorSlot::new(),
            ns_ctl: Mutex::new(NsCtl {
                want: profile,
                have: NsProfile::Hemat,
                offered: None,
                swappable,
            }),
            guard_path: None,
            reloading: false,
        })
    }

    /// Thread audio. `input` dan `output` boleh sama (in-place).
    ///
    /// # Safety
    /// `input`/`output` valid untuk `frames * channels` float.
    unsafe fn process_raw(&self, input: *const f32, output: *mut f32, frames: u32) -> i32 {
        let n = frames as usize * self.channels as usize;
        // Fail-open (konfigurasi hilang/rusak atau penanda inisialisasi):
        // salin apa adanya, tanpa tunda dan tanpa melewati rantai.
        if !self.effects_allowed || self.poisoned.load(Ordering::Relaxed) || self.unsupported {
            // SAFETY: kontrak fungsi; `copy` aman untuk wilayah yang tumpang tindih.
            unsafe { std::ptr::copy(input, output, n) };
            return MSAPO_PASSTHROUGH;
        }
        // SAFETY: hanya thread audio yang menyentuh `rt`.
        let rt = unsafe { &mut *self.rt.get() };
        let Some(rt) = rt.as_mut() else {
            unsafe { std::ptr::copy(input, output, n) };
            return MSAPO_PASSTHROUGH;
        };
        if let Some(c) = rt.rx.latest() {
            rt.processor.apply_compiled(c);
        }
        // Model NS baru dari thread pemantau (tanpa alokasi/lock).
        self.ns_slot.poll(&mut rt.processor);
        let want = self.effects_wanted.load(Ordering::Relaxed) && self.effects_allowed;
        if rt.processor.effects_enabled() != want {
            rt.processor.set_effects_enabled(want);
        }
        if !std::ptr::eq(input, output) {
            unsafe { std::ptr::copy(input, output, n) };
        }
        // SAFETY: `output` valid untuk `n` float dan tidak dipakai bersamaan.
        let buf = unsafe { std::slice::from_raw_parts_mut(output, n) };
        match rt.adapter.as_mut() {
            Some(a) => a.process(buf, &mut rt.processor),
            None => rt.processor.process(buf),
        }
        MSAPO_OK
    }

    /// Perlu model DFN (profil Kualitas diminta, belum terpasang).
    pub(crate) fn wants_quality_model(&self) -> bool {
        self.ns_ctl.lock().is_ok_and(|n| {
            n.swappable && n.want == NsProfile::Kualitas && n.have != NsProfile::Kualitas
        })
    }

    /// Thread pemantau: kumpulkan hasil pertukaran dan tawarkan model yang
    /// sesuai profil. `model` = bobot DFN bila sudah dimuat. Tanpa model,
    /// profil Kualitas tetap memakai RNNoise (fail-safe, bukan fail-closed).
    pub(crate) fn service_ns(&self, model: Option<&Arc<Model>>) {
        let Ok(mut n) = self.ns_ctl.lock() else {
            return;
        };
        if let Some(r) = self.ns_slot.take_retired() {
            if r.accepted {
                if let Some(p) = n.offered {
                    n.have = p;
                }
            }
            n.offered = None;
            // Model lama (atau yang ditolak) dibebaskan di sini, bukan di
            // thread audio.
            drop(r.model);
        }
        if !n.swappable || n.offered.is_some() || self.ns_slot.busy() || n.want == n.have {
            return;
        }
        let next: Box<dyn dsp_core::NoiseSuppressor> = match n.want {
            NsProfile::Kualitas => match model {
                Some(m) => Box::new(DfnSuppressor::new(Arc::clone(m))),
                None => return,
            },
            NsProfile::Hemat => Box::new(RnnoiseSuppressor::new()),
        };
        if self.ns_slot.offer(next).is_ok() {
            n.offered = Some(n.want);
        }
    }

    /// Profil yang sedang dipakai thread audio (tes).
    #[doc(hidden)]
    pub fn active_ns_profile(&self) -> NsProfile {
        self.ns_ctl
            .lock()
            .map(|n| n.have)
            .unwrap_or(NsProfile::Hemat)
    }

    /// Berkas konfigurasi hilang saat stream berjalan: efek dimatikan.
    pub(crate) fn disable_effects(&self) {
        self.effects_wanted.store(false, Ordering::Relaxed);
    }

    pub(crate) fn apply_config(&self, bytes: &[u8]) -> i32 {
        match decide_active(Some(bytes)) {
            ActiveDecision::Apply {
                params,
                effects_enabled,
                profile,
            } => {
                if let Ok(mut n) = self.ns_ctl.lock() {
                    n.want = profile;
                }
                // Kompilasi (trigonometri) di thread kontrol, bukan audio.
                let c = CompiledParams::compile(&params, self.chain_rate);
                match self.tx.lock() {
                    Ok(mut tx) => tx.publish(c),
                    Err(_) => return MSAPO_E_INVALID,
                }
                self.effects_wanted
                    .store(effects_enabled, Ordering::Relaxed);
                MSAPO_OK
            }
            ActiveDecision::Bypass(_) => {
                // Konfigurasi baru rusak: matikan efek (suara asli).
                self.effects_wanted.store(false, Ordering::Relaxed);
                MSAPO_PASSTHROUGH
            }
        }
    }
}

fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// Salin masukan ke keluaran tanpa memeriksa objek (jalur darurat).
///
/// # Safety
/// Pointer valid untuk `n` float atau null.
unsafe fn passthrough(input: *const f32, output: *mut f32, n: usize) {
    if !input.is_null() && !output.is_null() && !std::ptr::eq(input, output) {
        unsafe { std::ptr::copy(input, output, n) };
    }
}

fn read_opt(path: &Path, max: usize) -> Option<Vec<u8>> {
    preset::fsio::read_limited(path, max).ok()
}

#[no_mangle]
pub extern "C" fn msapo_abi_version() -> u32 {
    MSAPO_ABI_VERSION
}

/// 1 bila pustaka ini dibangun dengan profil debug (CLSID debug), 0 untuk
/// rilis. Shim membandingkannya dengan CLSID yang dikompilasi ke DLL dan
/// menolak dibuat bila berbeda (lihat `shim/dllmain.cpp`).
#[no_mangle]
pub extern "C" fn msapo_is_debug_clsid() -> i32 {
    i32::from(crate::clsid::current() == crate::clsid::CLSID_DEBUG)
}

/// Buka APO: baca `install.json`, `active.json`, dan penanda inisialisasi di
/// `dir` (UTF-8, biasanya `C:\ProgramData\MicStudio`). Dipanggil dari
/// LockForProcess. Mengembalikan null (shim lalu menyalin audio apa adanya)
/// bila format tidak didukung, atau bila `endpoint` (UTF-8, dari
/// `IMMDevice::GetId`) bukan salah satu mic yang tercatat di `install.json`:
/// FxProperties bisa ditulis pengguna biasa, jadi CLSID kita bisa muncul di
/// endpoint lain, dan di sana APO tidak boleh berbuat apa pun.
///
/// # Safety
/// `dir_utf8` menunjuk `dir_len` byte yang valid, atau null; begitu juga
/// `endpoint_utf8` dan `endpoint_len`.
#[no_mangle]
pub unsafe extern "C" fn msapo_open(
    sample_rate: u32,
    channels: u32,
    dir_utf8: *const u8,
    dir_len: usize,
    endpoint_utf8: *const u8,
    endpoint_len: usize,
) -> *mut MsApo {
    guarded(std::ptr::null_mut(), || {
        if channels == 0
            || channels > 16
            || dir_len > 4096
            || endpoint_len > 1024
            || dir_utf8.is_null()
            || endpoint_utf8.is_null()
        {
            return std::ptr::null_mut();
        }
        // SAFETY: kontrak fungsi.
        let b = unsafe { std::slice::from_raw_parts(dir_utf8, dir_len) };
        let Ok(dir) = std::str::from_utf8(b).map(PathBuf::from) else {
            return std::ptr::null_mut();
        };
        // SAFETY: kontrak fungsi.
        let e = unsafe { std::slice::from_raw_parts(endpoint_utf8, endpoint_len) };
        let Ok(endpoint) = std::str::from_utf8(e) else {
            return std::ptr::null_mut();
        };
        let allowed = read_opt(
            &dir.join(INSTALL_STATE_FILE),
            crate::install_state::MAX_INSTALL_STATE_BYTES,
        )
        .and_then(|b| InstallState::parse(&b))
        .is_some_and(|s| s.allows(endpoint));
        if !allowed {
            // Bukan endpoint kita (atau catatan hilang/rusak): tanpa penanda,
            // tanpa konfigurasi; audio disalin apa adanya.
            return std::ptr::null_mut();
        }
        let gp = guard_path(&dir);
        let marker = InitGuard::new(FileMarker { path: gp.clone() });
        let guard = with_process_guard(|p| marker.begin(p));
        let counted = guard == GuardDecision::Proceed;
        #[cfg(debug_assertions)]
        if counted && debug_crash_requested(&dir) {
            // Uji: proses berhenti setelah penanda dinaikkan, tanpa penutupan bersih.
            std::process::abort();
        }
        let active = active_path(&dir);
        // Cap diambil sebelum isi dibaca: perubahan sesudahnya tetap diterapkan.
        let st = crate::reload::stamp(&active);
        let config = read_active(&active);
        match MsApo::new(sample_rate, channels, config.as_deref(), guard) {
            Some(mut a) => {
                // Hanya instance yang dihitung `begin` yang wajib memanggil `end`.
                a.guard_path = counted.then_some(gp);
                // Instance bypass karena penanda tidak dipantau: fail-open
                // sampai stream dibuka ulang. Konfigurasi rusak tetap dipantau.
                a.reloading = a.effects_allowed;
                let h = Box::into_raw(Box::new(a));
                // SAFETY: baru dibuat; tidak ada thread lain yang menulisnya.
                if unsafe { (*h).reloading } {
                    // SAFETY: `h` hidup sampai msapo_close, yang melepasnya
                    // dari daftar lebih dulu.
                    unsafe { crate::reload::register(h, active, st) };
                }
                h
            }
            None => {
                if counted {
                    let _ = with_process_guard(|p| marker.end(p, false));
                }
                std::ptr::null_mut()
            }
        }
    })
}

/// Buat APO dari isi konfigurasi langsung (harness dan tes). Init guard
/// dianggap lolos.
///
/// # Safety
/// `config` menunjuk `len` byte yang valid, atau null.
#[no_mangle]
pub unsafe extern "C" fn msapo_create(
    sample_rate: u32,
    channels: u32,
    config: *const u8,
    len: usize,
) -> *mut MsApo {
    guarded(std::ptr::null_mut(), || {
        if channels == 0 || channels > 16 {
            return std::ptr::null_mut();
        }
        let cfg = if config.is_null() {
            None
        } else {
            // SAFETY: kontrak fungsi.
            Some(unsafe { std::slice::from_raw_parts(config, len) })
        };
        MsApo::new(sample_rate, channels, cfg, GuardDecision::Proceed)
            .map_or(std::ptr::null_mut(), |a| Box::into_raw(Box::new(a)))
    })
}

/// Tutup APO. `clean != 0` berarti berhenti normal (UnlockForProcess), dan
/// penanda inisialisasi dikembalikan ke 0.
///
/// # Safety
/// `h` dari `msapo_open`/`msapo_create` dan belum ditutup, atau null.
#[no_mangle]
pub unsafe extern "C" fn msapo_close(h: *mut MsApo, clean: i32) {
    if h.is_null() {
        return;
    }
    guarded((), || {
        // Lepas dari pemantau `active.json` sebelum objek dibebaskan.
        // SAFETY: kontrak fungsi; `h` masih hidup.
        if unsafe { (*h).reloading } {
            crate::reload::unregister(h);
        }
        // SAFETY: kontrak fungsi; kepemilikan dikembalikan ke Rust.
        let a = unsafe { Box::from_raw(h) };
        if let Some(p) = &a.guard_path {
            let clean = clean != 0 && !a.poisoned.load(Ordering::Relaxed);
            let marker = InitGuard::new(FileMarker { path: p.clone() });
            let _ = with_process_guard(|s| marker.end(s, clean));
        }
        drop(a);
    });
}

/// Proses `frames` frame interleaved float32. `input == output` diizinkan.
/// Selalu mengisi `output` (diproses atau disalin apa adanya).
///
/// # Safety
/// `input`/`output` valid untuk `frames * channels` float; `h` valid atau null.
#[no_mangle]
pub unsafe extern "C" fn msapo_process(
    h: *const MsApo,
    input: *const f32,
    output: *mut f32,
    frames: u32,
) -> i32 {
    if input.is_null() || output.is_null() || frames > MAX_FRAMES_PER_CALL {
        return MSAPO_E_INVALID;
    }
    if h.is_null() {
        // Tanpa objek, tidak diketahui jumlah kanal; shim yang menyalin.
        return MSAPO_E_INVALID;
    }
    // SAFETY: kontrak fungsi.
    let a = unsafe { &*h };
    let n = frames as usize * a.channels as usize;
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        a.process_raw(input, output, frames)
    })) {
        Ok(r) => r,
        Err(_) => {
            a.poisoned.store(true, Ordering::Relaxed);
            // SAFETY: kontrak fungsi.
            unsafe { passthrough(input, output, n) };
            MSAPO_E_PANIC
        }
    }
}

/// Terapkan konfigurasi baru (isi `active.json`) dari thread kontrol.
///
/// # Safety
/// `bytes` menunjuk `len` byte yang valid; `h` valid atau null.
#[no_mangle]
pub unsafe extern "C" fn msapo_apply_config(h: *const MsApo, bytes: *const u8, len: usize) -> i32 {
    if h.is_null() || bytes.is_null() {
        return MSAPO_E_INVALID;
    }
    // SAFETY: kontrak fungsi.
    let a = unsafe { &*h };
    let b = unsafe { std::slice::from_raw_parts(bytes, len) };
    guarded(MSAPO_E_PANIC, || a.apply_config(b))
}

/// Saklar Efek Aktif/Mati (aman dari thread mana pun).
///
/// # Safety
/// `h` valid atau null.
#[no_mangle]
pub unsafe extern "C" fn msapo_set_effects_enabled(h: *const MsApo, enabled: i32) {
    if let Some(a) = unsafe { h.as_ref() } {
        a.effects_wanted.store(enabled != 0, Ordering::Relaxed);
    }
}

/// Kosongkan state audio (APO Reset). Dipanggil saat tidak memproses.
///
/// # Safety
/// `h` valid atau null; tidak bersamaan dengan `msapo_process`.
#[no_mangle]
pub unsafe extern "C" fn msapo_reset(h: *const MsApo) {
    if let Some(a) = unsafe { h.as_ref() } {
        guarded((), || {
            // SAFETY: kontrak fungsi (tidak bersamaan dengan proses).
            if let Some(rt) = unsafe { &mut *a.rt.get() } {
                rt.processor.reset();
                if let Some(ad) = rt.adapter.as_mut() {
                    ad.reset();
                }
            }
        });
    }
}

/// Latensi dalam frame.
///
/// # Safety
/// `h` valid atau null.
#[no_mangle]
pub unsafe extern "C" fn msapo_latency_frames(h: *const MsApo) -> u32 {
    unsafe { h.as_ref() }.map_or(0, |a| a.latency_frames)
}

/// 1 bila format perangkat bisa diproses (D49), 0 bila efek tidak bisa
/// dimuat untuk format itu. Dipakai shim di `IsInputFormatSupported`.
#[no_mangle]
pub extern "C" fn msapo_format_supported(sample_rate: u32, channels: u32) -> i32 {
    i32::from(format_supported(sample_rate, channels))
}

/// 1 bila objek sudah "poisoned" (pernah panic) dan hanya menyalin.
///
/// # Safety
/// `h` valid atau null.
#[no_mangle]
pub unsafe extern "C" fn msapo_is_poisoned(h: *const MsApo) -> i32 {
    unsafe { h.as_ref() }.map_or(1, |a| a.poisoned.load(Ordering::Relaxed) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tes yang memanggil `msapo_open` berbagi `PROCESS_GUARD`; jalankan
    /// berurutan dan mulai dari proses "baru".
    static OPEN_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn new_process() {
        with_process_guard(|p| *p = ProcessState::new());
    }

    fn open_test_lock() -> std::sync::MutexGuard<'static, ()> {
        let g = OPEN_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        new_process();
        g
    }

    fn active(effects: bool) -> Vec<u8> {
        let p = preset::builtin("voice-boost").unwrap().preset;
        preset::ActiveConfig::new(p, effects, preset::Profile::Hemat)
            .to_json()
            .unwrap()
    }

    #[test]
    fn missing_or_bad_config_is_effects_off_but_recoverable() {
        for cfg in [None, Some(b"{rusak".to_vec()), Some(Vec::new())] {
            let a = MsApo::new(48_000, 1, cfg.as_deref(), GuardDecision::Proceed).unwrap();
            // Masih boleh dipulihkan oleh `active.json` yang diperbaiki.
            assert!(a.effects_allowed);
            assert!(!a.effects_wanted.load(Ordering::Relaxed));
            let input: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
            let mut out = vec![0.0f32; 4800];
            unsafe { a.process_raw(input.as_ptr(), out.as_mut_ptr(), 4800) };
            // Efek mati = suara asli, identik bit-per-bit setelah tunda tetap.
            let d = a.latency_frames as usize;
            assert_eq!(out[d..], input[..4800 - d]);
            // Konfigurasi yang benar lalu menyalakan efek.
            assert_eq!(a.apply_config(&active(true)), MSAPO_OK);
            assert!(a.effects_wanted.load(Ordering::Relaxed));
        }
    }

    #[test]
    fn guard_bypass_overrides_valid_config() {
        let a = MsApo::new(48_000, 1, Some(&active(true)), GuardDecision::Bypass("uji")).unwrap();
        assert!(!a.effects_allowed);
        unsafe { msapo_set_effects_enabled(&a, 1) };
        let input = vec![0.9f32; 4800];
        let mut out = vec![0.0f32; 4800];
        unsafe { a.process_raw(input.as_ptr(), out.as_mut_ptr(), 4800) };
        let d = a.latency_frames as usize;
        assert!(out[d..].iter().all(|&v| v == 0.9), "efek tidak boleh aktif");
    }

    /// D49: stereo 44,1 kHz diproses (kanal digabung, rate disesuaikan);
    /// format yang tidak didukung tetap disalin apa adanya.
    #[test]
    fn other_formats_are_processed_or_copied() {
        let a = MsApo::new(44_100, 2, Some(&active(true)), GuardDecision::Proceed).unwrap();
        assert!(!a.unsupported);
        assert!(a.latency_frames > 0);
        let input: Vec<f32> = (0..8_820)
            .map(|i| 0.1 * ((i / 2) as f32 * 0.07).sin())
            .collect();
        let mut out = vec![0.0f32; 8_820];
        let r = unsafe { a.process_raw(input.as_ptr(), out.as_mut_ptr(), 4_410) };
        assert_eq!(r, MSAPO_OK);
        assert!(out.chunks(2).all(|f| f[0] == f[1] && f[0].is_finite()));
        assert!(out.iter().any(|&v| v != 0.0));

        let b = MsApo::new(47_000, 2, Some(&active(true)), GuardDecision::Proceed).unwrap();
        assert!(b.unsupported);
        assert_eq!(b.latency_frames, 0);
        let mut out = vec![0.0f32; 8_820];
        let r = unsafe { b.process_raw(input.as_ptr(), out.as_mut_ptr(), 4_410) };
        assert_eq!(r, MSAPO_PASSTHROUGH);
        assert_eq!(out, input);
        assert_eq!(msapo_format_supported(44_100, 2), 1);
        assert_eq!(msapo_format_supported(47_000, 2), 0);
    }

    #[test]
    fn c_abi_lifecycle_and_null_safety() {
        unsafe {
            assert_eq!(msapo_abi_version(), MSAPO_ABI_VERSION);
            let cfg = active(true);
            let h = msapo_create(48_000, 1, cfg.as_ptr(), cfg.len());
            assert!(!h.is_null());
            let mut buf = vec![0.1f32; 480];
            assert_eq!(
                msapo_process(h, buf.as_ptr(), buf.as_mut_ptr(), 480),
                MSAPO_OK
            );
            assert_eq!(
                msapo_process(h, std::ptr::null(), buf.as_mut_ptr(), 480),
                MSAPO_E_INVALID
            );
            assert_eq!(
                msapo_process(h, buf.as_ptr(), buf.as_mut_ptr(), MAX_FRAMES_PER_CALL + 1),
                MSAPO_E_INVALID
            );
            assert_eq!(
                msapo_apply_config(h, b"rusak".as_ptr(), 5),
                MSAPO_PASSTHROUGH
            );
            assert_eq!(msapo_apply_config(h, cfg.as_ptr(), cfg.len()), MSAPO_OK);
            msapo_reset(h);
            assert!(msapo_latency_frames(h) > 0);
            assert_eq!(msapo_is_poisoned(h), 0);
            msapo_close(h, 1);
            msapo_close(std::ptr::null_mut(), 1);
            assert!(msapo_create(0, 1, std::ptr::null(), 0).is_null());
            assert!(msapo_create(48_000, 0, std::ptr::null(), 0).is_null());
            assert_eq!(
                msapo_process(std::ptr::null(), buf.as_ptr(), buf.as_mut_ptr(), 1),
                MSAPO_E_INVALID
            );
        }
    }

    /// Tulis `user\active.json` (membuat folder `user` bila belum ada).
    fn write_active(d: &Path, bytes: impl AsRef<[u8]>) {
        std::fs::create_dir_all(d.join(USER_DIR)).unwrap();
        std::fs::write(active_path(d), bytes).unwrap();
    }

    /// D42: hanya `user\active.json` yang dibaca. Berkas di lokasi lama
    /// (folder data) diabaikan, dan hardlink di folder pengguna = efek mati.
    #[test]
    fn active_only_from_user_dir_and_never_hardlink() {
        let _lock = open_test_lock();
        let d = std::env::temp_dir().join(format!("micstudio-apo-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(GUARD_DIR)).unwrap();
        let ep = "{0.0.1.00000000}.{cloud3}";
        write_install_state(&d, ep);
        let ds = d.to_str().unwrap();
        let allowed = || unsafe {
            let h = msapo_open(48_000, 1, ds.as_ptr(), ds.len(), ep.as_ptr(), ep.len());
            assert!(!h.is_null());
            let a = (*h).effects_wanted.load(Ordering::Relaxed);
            msapo_close(h, 1);
            a
        };
        std::fs::write(d.join(ACTIVE_FILE), active(true)).unwrap();
        assert!(!allowed(), "lokasi lama tidak dibaca");
        write_active(&d, active(true));
        assert!(allowed());
        // Pengguna mengganti active.json dengan hardlink ke berkas lain.
        std::fs::remove_file(active_path(&d)).unwrap();
        std::fs::hard_link(d.join(ACTIVE_FILE), active_path(&d)).unwrap();
        assert!(!allowed(), "hardlink ditolak");
        // Terlalu besar.
        std::fs::remove_file(active_path(&d)).unwrap();
        write_active(&d, vec![b' '; preset::settings::MAX_ACTIVE_BYTES + 1]);
        assert!(!allowed());
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn write_install_state(d: &Path, endpoint: &str) {
        write_install_states(d, &[endpoint]);
    }

    fn write_install_states(d: &Path, endpoints: &[&str]) {
        let st = InstallState {
            clsid: crate::clsid::current().into(),
            endpoints: endpoints
                .iter()
                .map(|id| crate::install_state::InstalledEndpoint {
                    id: (*id).into(),
                    created_modes: true,
                })
                .collect(),
        };
        std::fs::write(d.join(INSTALL_STATE_FILE), st.to_json().unwrap()).unwrap();
    }

    /// Pemicu crash uji hanya berkas biasa di `guard`; folder atau berkas di
    /// tempat lain tidak memicu. (`abort` sendiri tidak dites di sini.)
    #[cfg(debug_assertions)]
    #[test]
    fn debug_crash_trigger_only_regular_file_in_guard() {
        let d = std::env::temp_dir().join(format!("micstudio-apo-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(GUARD_DIR)).unwrap();
        assert!(!debug_crash_requested(&d));
        std::fs::write(d.join(DEBUG_CRASH_FILE), b"").unwrap();
        assert!(!debug_crash_requested(&d), "di luar guard tidak memicu");
        std::fs::create_dir(d.join(GUARD_DIR).join(DEBUG_CRASH_FILE)).unwrap();
        assert!(!debug_crash_requested(&d), "folder tidak memicu");
        std::fs::remove_dir(d.join(GUARD_DIR).join(DEBUG_CRASH_FILE)).unwrap();
        std::fs::write(d.join(GUARD_DIR).join(DEBUG_CRASH_FILE), b"").unwrap();
        assert!(debug_crash_requested(&d));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn c_header_matches_abi() {
        let h = include_str!("../shim/micstudio_apo.h");
        assert!(h.contains(&format!("#define MSAPO_ABI_VERSION {MSAPO_ABI_VERSION}u")));
        assert!(h.contains("const uint8_t* endpoint_utf8, size_t endpoint_len);"));
        assert!(
            h.contains("int32_t msapo_format_supported(uint32_t sample_rate, uint32_t channels);")
        );
    }

    #[test]
    fn open_refuses_other_endpoints() {
        let _lock = open_test_lock();
        let d = std::env::temp_dir().join(format!("micstudio-apo-ep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(GUARD_DIR)).unwrap();
        write_active(&d, active(true));
        let ds = d.to_str().unwrap();
        let open = |endpoint: &str| unsafe {
            msapo_open(
                48_000,
                1,
                ds.as_ptr(),
                ds.len(),
                endpoint.as_ptr(),
                endpoint.len(),
            )
        };
        let ours = "{0.0.1.00000000}.{cloud3}";
        // Tanpa install.json: tidak ada endpoint yang diizinkan.
        assert!(open(ours).is_null());
        write_install_state(&d, ours);
        // Endpoint lain (mis. headphone, CLSID ditulis pengguna biasa): null,
        // dan penanda inisialisasi tidak disentuh.
        assert!(open("{0.0.0.00000000}.{cloud3}").is_null());
        assert!(open("").is_null());
        assert!(!guard_path(&d).exists());
        let h = open(ours);
        assert!(!h.is_null());
        // Dua mic pilihan pengguna (D62) terbuka bersamaan; mic ketiga tidak.
        let second = "{0.0.1.00000000}.{earpods}";
        assert!(open(second).is_null());
        write_install_states(&d, &[ours, second]);
        let h2 = open(second);
        assert!(!h2.is_null());
        assert!(open("{0.0.1.00000000}.{webcam}").is_null());
        unsafe {
            msapo_close(h, 1);
            msapo_close(h2, 1);
        }
        // install.json rusak: null.
        std::fs::write(d.join(INSTALL_STATE_FILE), b"{rusak").unwrap();
        assert!(open(ours).is_null());
        unsafe {
            assert!(
                msapo_open(48_000, 1, std::ptr::null(), 0, ours.as_ptr(), ours.len()).is_null()
            );
            assert!(msapo_open(48_000, 1, ds.as_ptr(), ds.len(), std::ptr::null(), 0).is_null());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn open_uses_dir_and_guard() {
        let _lock = open_test_lock();
        let d = std::env::temp_dir().join(format!("micstudio-apo-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        write_active(&d, active(true));
        let ep = "{0.0.1.00000000}.{cloud3}";
        write_install_state(&d, ep);
        let ds = d.to_str().unwrap();
        let open = |endpoint: &str| unsafe {
            msapo_open(
                48_000,
                1,
                ds.as_ptr(),
                ds.len(),
                endpoint.as_ptr(),
                endpoint.len(),
            )
        };
        unsafe {
            // Folder penanda belum ada (pemasang belum membuatnya): penanda tidak
            // bisa ditulis, jadi bypass. APO tidak membuat folder sendiri.
            let h = open(ep);
            assert!(!(*h).effects_allowed);
            msapo_close(h, 1);
            assert!(!d.join(GUARD_DIR).exists());
            std::fs::create_dir_all(d.join(GUARD_DIR)).unwrap();
            // Banyak stream bersamaan di satu proses: tidak dianggap crash.
            let hs: Vec<_> = (0..crate::init_guard::MAX_PENDING * 2)
                .map(|_| open(ep))
                .collect();
            assert!(hs.iter().all(|&h| (*h).effects_allowed));
            for h in hs {
                msapo_close(h, 1);
            }
            // Tiga proses crash berturut-turut (tanpa close bersih) lalu bypass.
            for _ in 0..crate::init_guard::MAX_PENDING {
                new_process();
                let h = open(ep);
                assert!((*h).effects_allowed);
                msapo_close(h, 0);
            }
            new_process();
            let h = open(ep);
            assert!(!(*h).effects_allowed, "harus bypass setelah gagal berulang");
            msapo_close(h, 1);
            // Pengguna menekan Perbaiki.
            InitGuard::new(FileMarker {
                path: guard_path(&d),
            })
            .reset_by_user()
            .unwrap();
            new_process();
            let h = open(ep);
            assert!((*h).effects_allowed);
            msapo_close(h, 1);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn active_json_changes_apply_while_open() {
        let _lock = open_test_lock();
        let d = std::env::temp_dir().join(format!("micstudio-apo-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(GUARD_DIR)).unwrap();
        write_active(&d, active(false));
        let ep = "{0.0.1.00000000}.{cloud3}";
        write_install_state(&d, ep);
        let ds = d.to_str().unwrap();
        let wait_for = |h: *mut MsApo, want: bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while unsafe { (*h).effects_wanted.load(Ordering::Relaxed) } != want {
                assert!(
                    std::time::Instant::now() < deadline,
                    "perubahan tidak diterapkan"
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        unsafe {
            let h = msapo_open(48_000, 1, ds.as_ptr(), ds.len(), ep.as_ptr(), ep.len());
            assert!((*h).effects_allowed && (*h).reloading);
            assert!(!(*h).effects_wanted.load(Ordering::Relaxed));
            assert_eq!(crate::reload::status(), (1, true));
            // Pengguna menyalakan efek tanpa membuka ulang aplikasi.
            write_active(&d, active(true));
            wait_for(h, true);
            // Berkas rusak: fail-open, efek mati.
            write_active(&d, b"{rusak");
            wait_for(h, false);
            write_active(&d, active(true));
            wait_for(h, true);
            // Berkas dihapus: efek mati.
            std::fs::remove_file(active_path(&d)).unwrap();
            wait_for(h, false);
            msapo_close(h, 1);
            // Instance terakhir ditutup: thread pemantau berhenti.
            assert_eq!(crate::reload::status(), (0, false));
            // Dibuka lagi: thread baru dibuat.
            write_active(&d, active(false));
            let h = msapo_open(48_000, 1, ds.as_ptr(), ds.len(), ep.as_ptr(), ep.len());
            assert_eq!(crate::reload::status(), (1, true));
            msapo_close(h, 1);
            assert_eq!(crate::reload::status(), (0, false));
            // Dibuka saat berkas rusak lalu hilang (efek mati): tetap dipantau,
            // jadi perbaikan dari jendela UI berlaku tanpa membuka ulang stream.
            write_active(&d, b"{rusak");
            let h = msapo_open(48_000, 1, ds.as_ptr(), ds.len(), ep.as_ptr(), ep.len());
            assert!((*h).effects_allowed && (*h).reloading);
            assert!(!(*h).effects_wanted.load(Ordering::Relaxed));
            std::fs::remove_file(active_path(&d)).unwrap();
            write_active(&d, active(true));
            wait_for(h, true);
            msapo_close(h, 1);
            assert_eq!(crate::reload::status(), (0, false));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn active_profile(profile: preset::Profile) -> Vec<u8> {
        let p = preset::builtin("voice-boost").unwrap().preset;
        preset::ActiveConfig::new(p, true, profile)
            .to_json()
            .unwrap()
    }

    /// D58: profil Kualitas memuat model DFN di thread pemantau lalu menukar
    /// Berkas model hilang atau salah: kegagalan diingat, tetapi dicoba lagi
    /// begitu berkasnya berubah (mis. dipasang ulang tanpa restart audio).
    #[test]
    fn model_failure_retries_only_after_file_changes() {
        use crate::model::{get_or_load, last_error, set_source_for_tests, ModelError};
        let _lock = open_test_lock();
        let d = std::env::temp_dir().join(format!("micstudio-apo-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let weights = dfn::synthetic_weights(13);
        let p = d.join(crate::model::MODEL_FILE);
        set_source_for_tests(Some(p.clone()), &crate::model::sha256_hex(&weights), true);

        assert_eq!(get_or_load().err(), Some(ModelError::Read));
        assert_eq!(get_or_load().err(), Some(ModelError::Read));
        std::fs::write(&p, b"berkas lain").unwrap();
        assert_eq!(get_or_load().err(), Some(ModelError::Hash));
        assert_eq!(last_error(), Some(ModelError::Hash));
        std::fs::write(&p, &weights).unwrap();
        let m = get_or_load().expect("berkas benar dimuat setelah berubah");
        assert_eq!(last_error(), None);
        drop(m);

        set_source_for_tests(None, "", false);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// RNNoise -> DFN saat stream berjalan, dan kembali ke RNNoise saat profil
    /// diganti. Berkas model yang hash-nya salah: tetap RNNoise.
    #[test]
    fn quality_profile_swaps_to_dfn_and_back_while_open() {
        let _lock = open_test_lock();
        let d = std::env::temp_dir().join(format!("micstudio-apo-dfn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(GUARD_DIR)).unwrap();
        let weights = dfn::synthetic_weights(11);
        let model_path = d.join(crate::model::MODEL_FILE);
        std::fs::write(&model_path, &weights).unwrap();
        let hash = crate::model::sha256_hex(&weights);
        crate::model::set_source_for_tests(Some(model_path.clone()), &hash, true);
        write_active(&d, active_profile(preset::Profile::Kualitas));
        let ep = "{0.0.1.00000000}.{cloud3}";
        write_install_state(&d, ep);
        let ds = d.to_str().unwrap();
        let input: Vec<f32> = (0..480).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let mut out = vec![0.0f32; 480];
        let run_until = |h: *mut MsApo, want: NsProfile, out: &mut [f32]| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while unsafe { (*h).active_ns_profile() } != want {
                assert!(
                    std::time::Instant::now() < deadline,
                    "profil tidak berganti"
                );
                // Thread audio: pertukaran terjadi di awal panggilan proses.
                unsafe { (*h).process_raw(input.as_ptr(), out.as_mut_ptr(), 480) };
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        unsafe {
            let h = msapo_open(48_000, 1, ds.as_ptr(), ds.len(), ep.as_ptr(), ep.len());
            assert!(!h.is_null());
            // Mulai dengan RNNoise, lalu DFN setelah model dimuat.
            run_until(h, NsProfile::Kualitas, &mut out);
            let latency = (*h).latency_frames;
            for _ in 0..20 {
                (*h).process_raw(input.as_ptr(), out.as_mut_ptr(), 480);
            }
            assert!(out.iter().all(|v| v.is_finite()));
            assert_eq!((*h).latency_frames, latency);
            assert_eq!(crate::model::last_error(), None);
            // Kembali ke Hemat tanpa membuka ulang stream.
            write_active(&d, active_profile(preset::Profile::Hemat));
            run_until(h, NsProfile::Hemat, &mut out);
            msapo_close(h, 1);

            // Hash tidak cocok: model ditolak, profil Kualitas tetap RNNoise.
            crate::model::set_source_for_tests(Some(model_path.clone()), &"0".repeat(64), true);
            write_active(&d, active_profile(preset::Profile::Kualitas));
            let h = msapo_open(48_000, 1, ds.as_ptr(), ds.len(), ep.as_ptr(), ep.len());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while crate::model::last_error().is_none() {
                assert!(std::time::Instant::now() < deadline, "model tidak dicoba");
                (*h).process_raw(input.as_ptr(), out.as_mut_ptr(), 480);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(
                crate::model::last_error(),
                Some(crate::model::ModelError::Hash)
            );
            for _ in 0..20 {
                (*h).process_raw(input.as_ptr(), out.as_mut_ptr(), 480);
            }
            assert_eq!((*h).active_ns_profile(), NsProfile::Hemat);
            msapo_close(h, 1);
        }
        crate::model::set_source_for_tests(None, "", false);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
