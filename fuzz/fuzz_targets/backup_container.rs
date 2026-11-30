//! Kontainer cadangan.
//!
//! Masukan fuzz hampir tidak pernah lolos checksum SHA-256, sehingga parser
//! entri dan `validate_item` tidak akan tersentuh. Karena itu setiap masukan
//! diuji dua kali:
//! 1. apa adanya (checksum, magic, panjang: tidak boleh panic);
//! 2. setelah "disegel ulang": magic dipasang, checksum tiap entri dan
//!    checksum akhir dihitung ulang, sehingga pemeriksaan struktur sesudahnya
//!    (versi, jumlah, jenis, cadangan, panjang, duplikat, sisa byte) dan
//!    validasi isi ikut di-fuzz.
//!
//! Isi yang diterima harus lolos round-trip.
#![no_main]
use backup::container::{decode, encode, sha256, MAGIC};
use libfuzzer_sys::fuzz_target;

const HEADER: usize = 16;
const ENTRY_HEADER: usize = 44;

/// Salinan `data` dengan magic dan semua checksum dibenarkan. Tata letak
/// mengikuti dokumentasi `backup::container`.
fn reseal(data: &[u8]) -> Vec<u8> {
    let mut b = data.to_vec();
    if b.len() < HEADER {
        b.resize(HEADER, 0);
    }
    b[..8].copy_from_slice(MAGIC);
    let count = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
    let mut pos = HEADER;
    for _ in 0..count.min(16) {
        if pos + ENTRY_HEADER > b.len() {
            break;
        }
        let len = u64::from_le_bytes(b[pos + 4..pos + 12].try_into().unwrap());
        let start = pos + ENTRY_HEADER;
        let Some(end) = usize::try_from(len).ok().and_then(|l| start.checked_add(l)) else {
            break;
        };
        if end > b.len() {
            break;
        }
        let sum = sha256(&b[start..end]);
        b[pos + 12..pos + 44].copy_from_slice(&sum);
        pos = end;
    }
    let sum = sha256(&b);
    b.extend_from_slice(&sum);
    b
}

fn check(bytes: &[u8]) {
    if let Ok(items) = decode(bytes) {
        let enc = encode(&items).expect("encode isi sah");
        assert_eq!(decode(&enc).expect("round-trip"), items);
        for (k, d) in &items {
            let _ = backup::items::validate_item(*k, d);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
    // Masukan yang sudah sah (mis. dari korpus) dipotong checksum akhirnya
    // sebelum disegel ulang, agar mutasinya tetap bermakna.
    let body = if decode(data).is_ok() {
        &data[..data.len() - 32]
    } else {
        data
    };
    check(&reseal(body));
});
