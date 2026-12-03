//! CLSID APO. Berbeda untuk build debug dan rilis agar build uji tidak
//! pernah menimpa registrasi build rilis (aturan PLAN.md).
//!
//! Salinan yang sama ada di `shim/clsid.h`; tes `clsid_matches_cpp_header`
//! memastikan keduanya tidak menyimpang.

/// CLSID build rilis.
pub const CLSID_RELEASE: &str = "{c064b6b4-c9ee-4cd9-8158-1fe81d17868a}";
/// CLSID build debug.
pub const CLSID_DEBUG: &str = "{af48a6dc-0ba6-45d0-9b8c-9fece79a99b3}";

/// CLSID untuk profil build saat ini.
pub const fn current() -> &'static str {
    if cfg!(debug_assertions) {
        CLSID_DEBUG
    } else {
        CLSID_RELEASE
    }
}

/// Nama tampilan untuk profil build saat ini (sama dengan `shim/clsid.h`).
pub const FRIENDLY_NAME: &str = if cfg!(debug_assertions) {
    "Mic Studio APO (debug)"
} else {
    "Mic Studio APO"
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_release_differ() {
        assert_ne!(CLSID_DEBUG, CLSID_RELEASE);
    }

    #[test]
    fn cpp_header_follows_rust_profile_not_cpp_config() {
        let h = include_str!("../shim/clsid.h");
        assert!(h.contains("#ifdef MICSTUDIO_DEBUG_CLSID"));
        assert!(!h.contains("#ifdef _DEBUG"));
        let cmake = include_str!("../shim/CMakeLists.txt");
        assert!(cmake.contains("MICSTUDIO_DEBUG_CLSID"));
    }

    #[test]
    fn clsid_matches_cpp_header() {
        // Harness L1 (D50) menyalin kedua CLSID dan string install.json-nya.
        let harness = include_str!("../harness/apo_harness.cpp").to_lowercase();
        let h = include_str!("../shim/clsid.h").to_lowercase();
        for c in [CLSID_RELEASE, CLSID_DEBUG] {
            assert!(harness.contains(c), "CLSID {c} tidak ada di harness");
            // Bandingkan inisialisasi numerik yang dipakai kompiler, bukan komentar.
            let hex: String = c.chars().filter(|ch| ch.is_ascii_hexdigit()).collect();
            let b = |i: usize, n: usize| format!("0x{}", &hex[i..i + n]);
            let tail: Vec<String> = (0..8).map(|k| b(16 + 2 * k, 2)).collect();
            let init = format!(
                "{{{}, {}, {}, {{{}}}}}",
                b(0, 8),
                b(8, 4),
                b(12, 4),
                tail.join(", ")
            );
            assert!(
                h.contains(&init),
                "CLSID {c} tidak cocok dengan shim/clsid.h: {init}"
            );
            assert!(
                harness.contains(&init),
                "CLSID {c} tidak cocok dengan harness: {init}"
            );
        }
    }
}
