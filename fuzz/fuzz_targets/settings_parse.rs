//! Pengaturan dan active.json: tidak panic; keputusan aktif selalu aman.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = preset::settings::parse_settings(data);
    if let preset::ActiveDecision::Apply { params, .. } = preset::decide_active(Some(data)) {
        assert_eq!(params, params.sanitized());
    }
});
