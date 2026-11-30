//! Preset: parser tidak boleh panic; preset yang diterima harus valid,
//! menghasilkan parameter rantai yang tersanitasi, dan lolos round-trip.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(p) = preset::parse_preset(data) {
        assert!(p.validate().is_ok());
        let params = p.to_chain_params();
        assert_eq!(params, params.sanitized());
        let json = p.to_json().expect("serialisasi preset sah");
        let back = preset::parse_preset(&json).expect("round-trip");
        assert_eq!(back, p);
    }
});
