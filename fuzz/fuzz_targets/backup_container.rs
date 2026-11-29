//! Kontainer cadangan: decode tidak panic; yang diterima lolos round-trip.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(items) = backup::container::decode(data) {
        let enc = backup::container::encode(&items).expect("encode isi sah");
        assert_eq!(backup::container::decode(&enc).expect("round-trip"), items);
        for (k, d) in &items {
            let _ = backup::items::validate_item(*k, d);
        }
    }
});
