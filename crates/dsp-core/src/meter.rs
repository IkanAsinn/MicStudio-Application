//! Meter level dan status yang dibaca UI tanpa lock.
//!
//! Thread audio menulis dengan store atomik `Relaxed` (tanpa alokasi, tanpa
//! menunggu). UI membaca kapan saja; nilai yang sedikit basi tidak masalah.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct Meters {
    in_peak: AtomicU32,
    out_peak: AtomicU32,
    gate_open: AtomicU32,
    comp_reduction_db: AtomicU32,
    voice_prob: AtomicU32,
    frames: AtomicU64,
    faults: AtomicU64,
}

/// Salinan meter pada satu saat.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MeterSnapshot {
    /// Puncak masukan frame terakhir (linear).
    pub in_peak: f32,
    /// Puncak keluaran frame terakhir (linear).
    pub out_peak: f32,
    pub gate_open: bool,
    pub comp_reduction_db: f32,
    pub voice_prob: f32,
    /// Jumlah frame yang sudah diproses.
    pub frames: u64,
    /// Jumlah frame yang jatuh ke suara asli karena kesalahan numerik.
    pub faults: u64,
}

impl Meters {
    #[inline]
    pub(crate) fn store_frame(
        &self,
        in_peak: f32,
        out_peak: f32,
        gate_open: bool,
        comp_db: f32,
        vad: f32,
    ) {
        self.in_peak.store(in_peak.to_bits(), Ordering::Relaxed);
        self.out_peak.store(out_peak.to_bits(), Ordering::Relaxed);
        self.gate_open.store(gate_open as u32, Ordering::Relaxed);
        self.comp_reduction_db
            .store(comp_db.to_bits(), Ordering::Relaxed);
        self.voice_prob.store(vad.to_bits(), Ordering::Relaxed);
        self.frames.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn add_fault(&self) {
        self.faults.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> MeterSnapshot {
        MeterSnapshot {
            in_peak: f32::from_bits(self.in_peak.load(Ordering::Relaxed)),
            out_peak: f32::from_bits(self.out_peak.load(Ordering::Relaxed)),
            gate_open: self.gate_open.load(Ordering::Relaxed) != 0,
            comp_reduction_db: f32::from_bits(self.comp_reduction_db.load(Ordering::Relaxed)),
            voice_prob: f32::from_bits(self.voice_prob.load(Ordering::Relaxed)),
            frames: self.frames.load(Ordering::Relaxed),
            faults: self.faults.load(Ordering::Relaxed),
        }
    }
}
