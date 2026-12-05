//! Memastikan jalur proses tidak mengalokasikan memori.
//!
//! Allocator global penghitung hanya menghitung alokasi di thread yang
//! sedang "diawasi", sehingga thread lain dari test runner tidak mengganggu.

#![allow(clippy::field_reassign_with_default)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use dsp_core::exchange;
use dsp_core::{BandKind, BandParams, ChainParams, CompiledParams, NsProfile, Processor};

struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    static WATCH: Cell<bool> = const { Cell::new(false) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if WATCH.with(|w| w.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if WATCH.with(|w| w.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if WATCH.with(|w| w.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn watched<F: FnOnce()>(f: F) -> usize {
    ALLOCS.store(0, Ordering::Relaxed);
    WATCH.with(|w| w.set(true));
    f();
    WATCH.with(|w| w.set(false));
    ALLOCS.load(Ordering::Relaxed)
}

fn full_params() -> ChainParams {
    let mut p = ChainParams::default();
    p.gain_db = 4.0;
    p.high_pass.enabled = true;
    p.noise.enabled = true;
    p.gate.enabled = true;
    p.compressor.enabled = true;
    p.eq[0] = BandParams {
        kind: BandKind::Peak,
        freq_hz: 3000.0,
        gain_db: 3.0,
        q: 1.0,
    };
    p.eq[1] = BandParams {
        kind: BandKind::HighShelf,
        freq_hz: 9000.0,
        gain_db: -2.0,
        q: 0.7,
    };
    p
}

#[test]
fn process_path_does_not_allocate() {
    let mut proc = Processor::new(48_000, NsProfile::Hemat).unwrap();
    let full = CompiledParams::compile(&full_params(), 48_000);
    let neutral = CompiledParams::compile(&ChainParams::default(), 48_000);
    let (mut tx, mut rx) = exchange::channel(neutral);
    let mut buf = vec![0.1f32; 4096];

    // Frame pertama juga bebas alokasi: rencana FFT RNNoise dibuat saat
    // `Processor::new` (salinan nnnoiseless, D8), bukan thread-local.
    proc.apply_compiled(&full);
    proc.set_effects_enabled(true);
    let first = watched(|| proc.process(&mut buf[..960]));
    assert_eq!(first, 0, "frame pertama melakukan {first} alokasi");

    tx.publish(full);
    let n = watched(|| {
        for k in 0..400 {
            if let Some(c) = rx.latest() {
                proc.apply_compiled(c);
            }
            let len = [1usize, 480, 512, 7, 4096, 0, 333][k % 7];
            for (i, v) in buf[..len].iter_mut().enumerate() {
                *v = ((i + k) as f32 * 0.01).sin() * 0.3;
            }
            if k == 100 {
                buf[3] = f32::NAN;
            }
            if k % 50 == 25 {
                let e = proc.effects_enabled();
                proc.set_effects_enabled(!e);
            }
            proc.process(&mut buf[..len]);
            let _ = proc.meter_snapshot();
        }
    });
    assert_eq!(n, 0, "jalur proses melakukan {n} alokasi");
}

/// audiodg bisa memindahkan stream ke thread lain: frame pertama di thread
/// baru pun tidak boleh mengalokasikan (D8).
#[test]
fn new_audio_thread_does_not_allocate() {
    let mut proc = Processor::new(48_000, NsProfile::Hemat).unwrap();
    proc.apply_compiled(&CompiledParams::compile(&full_params(), 48_000));
    proc.set_effects_enabled(true);
    let mut buf = vec![0.2f32; 2048];
    proc.process(&mut buf);
    for _ in 0..2 {
        let (p, b, n) = std::thread::scope(|s| {
            s.spawn(move || {
                let mut p = proc;
                let mut b = buf;
                let n = watched(|| p.process(&mut b));
                (p, b, n)
            })
            .join()
            .unwrap()
        });
        assert_eq!(n, 0, "thread baru melakukan {n} alokasi");
        proc = p;
        buf = b;
    }
}

#[test]
fn publish_side_does_not_allocate() {
    let c = CompiledParams::compile(&ChainParams::default(), 48_000);
    let (mut tx, mut rx) = exchange::channel(c);
    let n = watched(|| {
        for _ in 0..100 {
            tx.publish(c);
            let _ = rx.latest();
        }
    });
    assert_eq!(n, 0);
}

#[test]
fn compile_does_not_allocate() {
    let p = full_params();
    let n = watched(|| {
        let _ = std::hint::black_box(CompiledParams::compile(&p, 48_000));
    });
    assert_eq!(n, 0);
}

/// Jalur penyesuaian format (D49): mic stereo/array dan rate selain 48 kHz.
#[test]
fn format_adapter_does_not_allocate() {
    for (rate, ch) in [(44_100u32, 2u32), (16_000, 1), (48_000, 4), (96_000, 2)] {
        let mut a = dsp_core::FormatAdapter::new(rate, ch).unwrap();
        let mut proc = Processor::new(48_000, NsProfile::Hemat).unwrap();
        proc.apply_compiled(&CompiledParams::compile(&full_params(), 48_000));
        proc.set_effects_enabled(true);
        proc.reset();
        let frames = rate as usize / 100;
        let mut buf = vec![0.01f32; 3_000 * ch as usize];
        let n = watched(|| {
            for i in 0..50 {
                let len = (frames + i % 7) * ch as usize;
                a.process(&mut buf[..len], &mut proc);
            }
            // Panggilan lebih panjang dari satu potongan internal.
            a.process(&mut buf, &mut proc);
            a.reset();
        });
        assert_eq!(n, 0, "{rate} Hz {ch} kanal: {n} alokasi");
    }
}

/// Penukaran ke DFN dan kembali ke RNNoise lewat `SuppressorSlot`, lalu
/// pemrosesan dengan DFN: semua tanpa alokasi/dealokasi di thread audio.
#[cfg(feature = "dfn")]
#[test]
fn suppressor_swap_and_dfn_processing_do_not_allocate() {
    use dsp_core::handoff::SuppressorSlot;
    use dsp_core::ns::deepfilter::{DfnSuppressor, Model, Weights, DFN_NAME};
    use std::sync::Arc;

    let w = Weights::parse(&dfn::synthetic_weights(9)).unwrap();
    let model = Arc::new(Model::new(w));
    let mut proc = Processor::new(48_000, NsProfile::Kualitas).unwrap();
    let lat = proc.latency();
    proc.set_params(&full_params());
    proc.set_effects_enabled(true);
    let slot = SuppressorSlot::new();
    let mut buf = vec![0.0f32; 441];
    let mut seed = 7u32;
    let mut fill = |b: &mut [f32]| {
        for v in b.iter_mut() {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *v = (seed as f32 / u32::MAX as f32 - 0.5) * 0.2;
        }
    };
    slot.offer(Box::new(DfnSuppressor::new(model)))
        .ok()
        .unwrap();
    let n = watched(|| {
        for _ in 0..50 {
            fill(&mut buf);
            slot.poll(&mut proc);
            proc.process(&mut buf);
        }
    });
    assert_eq!(n, 0, "alokasi saat tukar/proses DFN");
    assert_eq!(proc.suppressor_name(), Some(DFN_NAME));
    assert_eq!(proc.latency(), lat);
    let r = slot.take_retired().unwrap();
    assert!(r.accepted);
    assert_eq!(r.model.name(), "rnnoise");
    // Kembali ke RNNoise.
    slot.offer(r.model).ok().unwrap();
    let n = watched(|| {
        for _ in 0..10 {
            fill(&mut buf);
            slot.poll(&mut proc);
            proc.process(&mut buf);
        }
    });
    assert_eq!(n, 0);
    assert_eq!(proc.suppressor_name(), Some("rnnoise"));
    assert!(buf.iter().all(|v| v.is_finite()));
}
