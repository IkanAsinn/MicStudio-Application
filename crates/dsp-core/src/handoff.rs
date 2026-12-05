//! Serah-terima model noise suppression dari thread kontrol ke thread audio
//! tanpa lock, alokasi, atau dealokasi di thread audio (D58).
//!
//! Thread kontrol membuat model (alokasi) lalu [`SuppressorSlot::offer`].
//! Thread audio memanggil [`SuppressorSlot::poll`] di awal tiap panggilan
//! proses: bila ada tawaran, isi model ditukar di tempat dengan model di
//! [`Processor`] dan kotak yang kini berisi model lama dikembalikan ke slot
//! `retired`. Thread kontrol mengambilnya ([`SuppressorSlot::take_retired`])
//! dan membebaskannya di sana. Tawaran baru hanya diterima bila kedua slot
//! kosong, jadi tidak ada yang bocor atau dibebaskan dua kali.

use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use crate::{NoiseSuppressor, Processor};

type Boxed = Box<dyn NoiseSuppressor>;

pub struct SuppressorSlot {
    pending: AtomicPtr<Boxed>,
    retired: AtomicPtr<Boxed>,
    /// Hasil pertukaran terakhir; ditulis sebelum `retired` (Release).
    accepted: AtomicBool,
}

/// Kembalian [`SuppressorSlot::take_retired`].
pub struct Retired {
    /// `true` bila model yang ditawarkan kini dipakai (`model` = model lama);
    /// `false` bila ditolak (`model` = model yang ditawarkan).
    pub accepted: bool,
    pub model: Boxed,
}

impl Default for SuppressorSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl SuppressorSlot {
    pub const fn new() -> Self {
        Self {
            pending: AtomicPtr::new(ptr::null_mut()),
            retired: AtomicPtr::new(ptr::null_mut()),
            accepted: AtomicBool::new(false),
        }
    }

    /// Thread kontrol. Gagal (model dikembalikan) bila tawaran sebelumnya
    /// belum diambil atau hasilnya belum dikumpulkan.
    pub fn offer(&self, model: Boxed) -> Result<(), Boxed> {
        if self.busy() {
            return Err(model);
        }
        let p = Box::into_raw(Box::new(model));
        match self
            .pending
            .compare_exchange(ptr::null_mut(), p, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Ok(()),
            // SAFETY: `p` baru dibuat dan tidak dipublikasikan.
            Err(_) => Err(*unsafe { Box::from_raw(p) }),
        }
    }

    /// Ada tawaran yang belum diambil atau hasil yang belum dikumpulkan.
    pub fn busy(&self) -> bool {
        !self.pending.load(Ordering::Acquire).is_null()
            || !self.retired.load(Ordering::Acquire).is_null()
    }

    /// Thread kontrol: ambil hasil pertukaran (untuk dibebaskan di sini).
    pub fn take_retired(&self) -> Option<Retired> {
        let p = self.retired.swap(ptr::null_mut(), Ordering::AcqRel);
        if p.is_null() {
            return None;
        }
        let accepted = self.accepted.load(Ordering::Acquire);
        // SAFETY: pointer berasal dari `Box::into_raw` di `offer` dan hanya
        // satu pihak yang bisa mengambilnya dari slot (swap atomik).
        let b = unsafe { Box::from_raw(p) };
        Some(Retired {
            accepted,
            model: *b,
        })
    }

    /// Thread audio. Tanpa alokasi, dealokasi, lock, atau panic.
    pub fn poll(&self, processor: &mut Processor) {
        if self.pending.load(Ordering::Relaxed).is_null() {
            return;
        }
        // Hasil sebelumnya belum dikumpulkan: tunggu (tidak terjadi bila
        // `offer` dipakai, tapi jangan menimpa pointer).
        if !self.retired.load(Ordering::Acquire).is_null() {
            return;
        }
        // Turunkan dulu campuran NS ke suara asli (satu frame) agar
        // pergantian model tidak terdengar sebagai lompatan derau.
        if !processor.prepare_suppressor_swap() {
            return;
        }
        let p = self.pending.swap(ptr::null_mut(), Ordering::AcqRel);
        if p.is_null() {
            return;
        }
        // SAFETY: `p` dari `offer`, kini hanya dimiliki thread ini.
        let ok = processor.swap_suppressor(unsafe { &mut *p });
        self.accepted.store(ok, Ordering::Release);
        self.retired.store(p, Ordering::Release);
    }
}

impl Drop for SuppressorSlot {
    fn drop(&mut self) {
        for slot in [&self.pending, &self.retired] {
            let p = slot.swap(ptr::null_mut(), Ordering::AcqRel);
            if !p.is_null() {
                // SAFETY: lihat `take_retired`; `&mut self` = tidak ada pemakai lain.
                drop(unsafe { Box::from_raw(p) });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ns::PassthroughSuppressor;

    struct Named(&'static str, usize);
    impl NoiseSuppressor for Named {
        fn name(&self) -> &'static str {
            self.0
        }
        fn sample_rate(&self) -> u32 {
            48_000
        }
        fn frame_size(&self) -> usize {
            480
        }
        fn latency(&self) -> usize {
            self.1
        }
        fn process_frame(&mut self, input: &[f32], output: &mut [f32]) -> f32 {
            output.copy_from_slice(input);
            0.5
        }
        fn reset(&mut self) {}
    }

    #[test]
    fn swaps_and_returns_old_model() {
        let mut p = Processor::with_suppressor(48_000, Some(Box::new(Named("a", 480)))).unwrap();
        let slot = SuppressorSlot::new();
        assert!(slot.offer(Box::new(Named("b", 480))).is_ok());
        assert!(slot.busy());
        assert!(slot.offer(Box::new(Named("c", 480))).is_err());
        slot.poll(&mut p);
        assert_eq!(p.suppressor_name(), Some("b"));
        let r = slot.take_retired().unwrap();
        assert!(r.accepted);
        assert_eq!(r.model.name(), "a");
        assert!(!slot.busy());
        assert!(slot.take_retired().is_none());
    }

    #[test]
    fn rejects_model_with_other_latency_and_keeps_latency() {
        let mut p = Processor::with_suppressor(48_000, Some(Box::new(Named("a", 480)))).unwrap();
        let lat = p.latency();
        let slot = SuppressorSlot::new();
        slot.offer(Box::new(Named("b", 100))).ok().unwrap();
        slot.poll(&mut p);
        let r = slot.take_retired().unwrap();
        assert!(!r.accepted);
        assert_eq!(r.model.name(), "b");
        assert_eq!(p.suppressor_name(), Some("a"));
        assert_eq!(p.latency(), lat);
        // Tanpa NS sama sekali: ditolak (latensi akan berubah).
        let mut none = Processor::with_suppressor(48_000, None).unwrap();
        slot.offer(Box::new(PassthroughSuppressor::new(48_000, 480)))
            .ok()
            .unwrap();
        slot.poll(&mut none);
        assert!(!slot.take_retired().unwrap().accepted);
    }

    /// Model uji yang meredam semuanya (keluaran nol).
    struct Silence(&'static str);
    impl NoiseSuppressor for Silence {
        fn name(&self) -> &'static str {
            self.0
        }
        fn sample_rate(&self) -> u32 {
            48_000
        }
        fn frame_size(&self) -> usize {
            480
        }
        fn latency(&self) -> usize {
            480
        }
        fn process_frame(&mut self, _input: &[f32], output: &mut [f32]) -> f32 {
            output.fill(0.0);
            0.0
        }
        fn reset(&mut self) {}
    }

    #[test]
    fn swap_fades_to_dry_first_without_jump() {
        let mut p = Processor::with_suppressor(48_000, Some(Box::new(Silence("a")))).unwrap();
        let mut params = crate::ChainParams::default();
        params.noise.enabled = true;
        params.noise.strength = 1.0;
        p.set_params(&params);
        p.set_effects_enabled(true);
        let mut t = 0usize;
        let mut frame = |p: &mut Processor| {
            let mut b: Vec<f32> = (0..480)
                .map(|i| {
                    0.3 * (2.0 * core::f32::consts::PI * 1000.0 * (t + i) as f32 / 48_000.0).sin()
                })
                .collect();
            t += 480;
            p.process(&mut b);
            b
        };
        let mut out = Vec::new();
        for _ in 0..30 {
            out = frame(&mut p);
        }
        assert!(
            out.iter().all(|v| v.abs() < 1e-3),
            "NS penuh meredam semuanya"
        );

        let slot = SuppressorSlot::new();
        slot.offer(Box::new(Silence("b"))).ok().unwrap();
        // Poll pertama hanya meminta fade-out; model belum ditukar.
        slot.poll(&mut p);
        assert_eq!(p.suppressor_name(), Some("a"));
        let mut y = out;
        y.extend(frame(&mut p));
        slot.poll(&mut p);
        assert_eq!(p.suppressor_name(), Some("b"));
        assert!(slot.take_retired().unwrap().accepted);
        for _ in 0..10 {
            y.extend(frame(&mut p));
        }
        // Sinus 1 kHz 0,3 berubah paling banyak ~0,04 per sampel; lompatan
        // dari senyap ke suara asli penuh (sebelumnya) jauh di atas itu.
        let max_step = y
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(max_step < 0.06, "lompatan {max_step}");
        // Setelah pemanasan model baru kembali meredam.
        assert!(y[y.len() - 480..].iter().all(|v| v.abs() < 1e-3));
    }

    #[test]
    fn drop_frees_unclaimed_models() {
        let slot = SuppressorSlot::new();
        slot.offer(Box::new(Named("b", 480))).ok().unwrap();
        drop(slot); // tidak bocor (miri/ASan); di sini cukup tidak panic.
    }
}
