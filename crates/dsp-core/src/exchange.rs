//! Pertukaran parameter bebas lock antara thread kontrol dan thread audio.
//!
//! Triple buffer klasik: penulis selalu menulis ke slotnya sendiri lalu
//! menukar slot itu dengan slot "tengah" lewat satu operasi atomik; pembaca
//! mengambil slot tengah hanya bila ada data baru. Tidak ada lock, tidak ada
//! alokasi setelah [`channel`], dan tidak ada yang menunggu.
//!
//! Ini satu-satunya bagian `unsafe` di `dsp-core`; diuji dengan `miri`.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

const INDEX_MASK: u8 = 0b011;
const DIRTY: u8 = 0b100;

struct Shared<T> {
    slots: [UnsafeCell<T>; 3],
    /// Bit 0-1: indeks slot tengah. Bit 2: ada data baru.
    middle: AtomicU8,
}

// SAFETY: setiap slot pada satu waktu hanya dimiliki oleh satu pihak
// (penulis, pembaca, atau "tengah"). Kepemilikan dipindahkan lewat
// `swap` AcqRel pada `middle`, yang juga menyinkronkan isi slot.
unsafe impl<T: Send> Sync for Shared<T> {}
unsafe impl<T: Send> Send for Shared<T> {}

/// Ujung penulis (thread kontrol / UI).
pub struct ParamSender<T> {
    shared: Arc<Shared<T>>,
    write_idx: u8,
}

/// Ujung pembaca (thread audio).
pub struct ParamReceiver<T> {
    shared: Arc<Shared<T>>,
    read_idx: u8,
}

/// Buat pasangan pengirim/penerima dengan nilai awal `initial`.
/// Alokasi hanya terjadi di sini.
pub fn channel<T: Copy + Send>(initial: T) -> (ParamSender<T>, ParamReceiver<T>) {
    let shared = Arc::new(Shared {
        slots: [
            UnsafeCell::new(initial),
            UnsafeCell::new(initial),
            UnsafeCell::new(initial),
        ],
        middle: AtomicU8::new(1),
    });
    (
        ParamSender {
            shared: Arc::clone(&shared),
            write_idx: 0,
        },
        ParamReceiver {
            shared,
            read_idx: 2,
        },
    )
}

impl<T: Copy + Send> ParamSender<T> {
    /// Terbitkan nilai baru. Tidak pernah menunggu.
    pub fn publish(&mut self, value: T) {
        // SAFETY: `write_idx` hanya dimiliki penulis ini (lihat invarian).
        unsafe {
            *self.shared.slots[self.write_idx as usize].get() = value;
        }
        let prev = self
            .shared
            .middle
            .swap(self.write_idx | DIRTY, Ordering::AcqRel);
        self.write_idx = prev & INDEX_MASK;
    }
}

impl<T: Copy + Send> ParamReceiver<T> {
    /// Ambil nilai terbaru bila ada yang baru sejak pemanggilan terakhir.
    /// Bebas alokasi dan lock; aman dipanggil dari thread audio.
    pub fn latest(&mut self) -> Option<&T> {
        if self.shared.middle.load(Ordering::Relaxed) & DIRTY == 0 {
            return None;
        }
        let prev = self.shared.middle.swap(self.read_idx, Ordering::AcqRel);
        self.read_idx = prev & INDEX_MASK;
        // SAFETY: `read_idx` sekarang dimiliki pembaca ini saja.
        Some(unsafe { &*self.shared.slots[self.read_idx as usize].get() })
    }

    /// Nilai terakhir yang sudah diambil (tanpa memeriksa data baru).
    pub fn current(&self) -> &T {
        // SAFETY: `read_idx` dimiliki pembaca ini saja.
        unsafe { &*self.shared.slots[self.read_idx as usize].get() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_thread_semantics() {
        let (mut tx, mut rx) = channel(0u64);
        assert!(rx.latest().is_none());
        assert_eq!(*rx.current(), 0);
        tx.publish(1);
        tx.publish(2);
        assert_eq!(rx.latest().copied(), Some(2));
        assert!(rx.latest().is_none());
        assert_eq!(*rx.current(), 2);
        tx.publish(3);
        assert_eq!(rx.latest().copied(), Some(3));
    }

    #[test]
    fn concurrent_values_are_never_torn() {
        // Nilai berpasangan (a, !a) harus selalu konsisten di pembaca.
        let (mut tx, mut rx) = channel((0u64, !0u64));
        let n: u64 = if cfg!(miri) { 200 } else { 100_000 };
        let writer = std::thread::spawn(move || {
            for i in 1..=n {
                tx.publish((i, !i));
            }
        });
        let mut last = 0u64;
        loop {
            if let Some(&(a, b)) = rx.latest() {
                assert_eq!(b, !a, "nilai robek");
                assert!(a >= last, "nilai mundur");
                last = a;
                if a == n {
                    break;
                }
            }
            if writer.is_finished() && rx.latest().is_none() {
                let (a, b) = *rx.current();
                assert_eq!(b, !a);
                if a == n {
                    break;
                }
            }
            std::hint::spin_loop();
        }
        writer.join().unwrap();
    }
}
