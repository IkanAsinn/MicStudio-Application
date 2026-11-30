//! Validasi isi snapshot langsung (tanpa kontainer): byte pertama = jenis,
//! sisanya isi. Parser ini menangani `pre-install.mss`/`last-good.mss` di
//! proses admin; tidak boleh panic dan tidak boleh menerima isi kebesaran.
#![no_main]
use backup::items::validate_item;
use backup::ItemKind;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&k, rest)) = data.split_first() else {
        return;
    };
    let Some(kind) = ItemKind::from_u8(k % 8) else {
        return;
    };
    if validate_item(kind, rest).is_ok() {
        assert!(rest.len() as u64 <= kind.max_len());
    }
});
