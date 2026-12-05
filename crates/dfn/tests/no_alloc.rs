//! `Dfn::process` tidak boleh mengalokasikan memori (aturan jalur audio).
//! Pengalokasi global penghitung; hanya alokasi di utas uji yang dihitung.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

struct Counting;

thread_local! {
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        // SAFETY: diteruskan apa adanya ke pengalokasi sistem.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: diteruskan apa adanya ke pengalokasi sistem.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        // SAFETY: diteruskan apa adanya ke pengalokasi sistem.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn process_does_not_allocate() {
    for p in [dfn::Precision::F32, dfn::Precision::F16, dfn::Precision::I8] {
        let w = dfn::Weights::parse(&dfn::synthetic_weights(5)).unwrap();
        let mut d = dfn::Dfn::new(Arc::new(dfn::Model::with_precision(w, p)));
        let mut out = [0.0f32; dfn::HOP];
        // Derau, sunyi, dan nilai rusak: semua cabang (lewat, mask, DF, sunyi).
        let mut s = 1u32;
        let mut frames: Vec<[f32; dfn::HOP]> = Vec::new();
        for i in 0..60 {
            let mut f = [0.0f32; dfn::HOP];
            if i % 10 != 9 {
                let amp = [0.001, 0.05, 0.5][i % 3];
                for v in &mut f {
                    s ^= s << 13;
                    s ^= s >> 17;
                    s ^= s << 5;
                    *v = (s as f32 / u32::MAX as f32 - 0.5) * amp;
                }
            }
            if i == 30 {
                f[5] = f32::NAN;
                f[6] = f32::INFINITY;
            }
            frames.push(f);
        }
        let before = COUNT.with(Cell::get);
        for f in &frames {
            d.process(f, &mut out);
        }
        let after = COUNT.with(Cell::get);
        assert_eq!(after - before, 0, "{p:?}: alokasi di process");
        assert!(out.iter().all(|v| v.is_finite()));
    }
}
