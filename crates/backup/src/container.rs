//! Format berkas snapshot (`.mss`), biner dan ketat.
//!
//! ```text
//! magic        8 byte  "MICSNAP1"
//! versi        u32 LE  = 1
//! jumlah       u32 LE  (1..=MAX_ENTRIES)
//! entri x N:
//!   jenis      u8      (ItemKind; tiap jenis paling banyak sekali)
//!   cadangan   [u8; 3] = 0
//!   panjang    u64 LE  (<= batas per jenis)
//!   sha256     [u8; 32] dari data entri
//!   data       panjang byte
//! sha256       [u8; 32] dari semua byte sebelumnya
//! ```
//!
//! Parser memeriksa checksum keseluruhan lebih dulu, lalu tiap entri,
//! panjang, dan sisa byte. Tidak ada yang dieksekusi dari isi snapshot.

use sha2::{Digest, Sha256};

pub const MAGIC: &[u8; 8] = b"MICSNAP1";
pub const FORMAT_VERSION: u32 = 1;
pub const MAX_ENTRIES: usize = 8;
const HEADER: usize = 8 + 4 + 4;
const ENTRY_HEADER: usize = 1 + 3 + 8 + 32;
const TRAILER: usize = 32;

/// Jenis isi snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ItemKind {
    /// Metadata (waktu, alasan, jenis snapshot). Wajib ada.
    Meta = 0,
    /// Konfigurasi aktif APO (`active.json`).
    ActiveConfig = 1,
    /// Kumpulan preset pengguna.
    PresetLibrary = 2,
    /// Pengaturan aplikasi.
    AppSettings = 3,
    /// Salinan DLL APO terakhir yang stabil.
    ApoDll = 4,
    /// Nilai gain mic terakhir.
    MicGain = 5,
    /// Data registrasi APO di endpoint mic.
    ApoRegistration = 6,
}

impl ItemKind {
    pub const ALL: [ItemKind; 7] = [
        ItemKind::Meta,
        ItemKind::ActiveConfig,
        ItemKind::PresetLibrary,
        ItemKind::AppSettings,
        ItemKind::ApoDll,
        ItemKind::MicGain,
        ItemKind::ApoRegistration,
    ];

    pub fn from_u8(v: u8) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| *k as u8 == v)
    }

    /// Batas ukuran data per jenis.
    pub fn max_len(self) -> u64 {
        match self {
            ItemKind::Meta => 4 * 1024,
            ItemKind::ActiveConfig => preset::settings::MAX_ACTIVE_BYTES as u64,
            ItemKind::PresetLibrary => 16 * 1024 * 1024,
            ItemKind::AppSettings => preset::settings::MAX_SETTINGS_BYTES as u64,
            ItemKind::ApoDll => 32 * 1024 * 1024,
            ItemKind::MicGain => 1024,
            ItemKind::ApoRegistration => 1024 * 1024,
        }
    }
}

/// Batas ukuran seluruh berkas snapshot.
pub fn max_file_len() -> usize {
    let data: u64 = ItemKind::ALL.iter().map(|k| k.max_len()).sum();
    HEADER + MAX_ENTRIES * ENTRY_HEADER + data as usize + TRAILER
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerError {
    TooShort,
    TooLarge,
    BadMagic,
    UnsupportedVersion(u32),
    ChecksumMismatch,
    BadEntryCount(u32),
    UnknownKind(u8),
    DuplicateKind(ItemKind),
    EntryTooLarge(ItemKind),
    EntryChecksumMismatch(ItemKind),
    Truncated,
    TrailingBytes,
    ReservedNotZero,
    MissingMeta,
}

impl std::fmt::Display for ContainerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "damaged snapshot: {self:?}")
    }
}

impl std::error::Error for ContainerError {}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let d = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    out
}

/// Susun berkas snapshot dari entri (diurutkan menurut jenis).
pub fn encode(entries: &[(ItemKind, Vec<u8>)]) -> Result<Vec<u8>, ContainerError> {
    let mut sorted: Vec<&(ItemKind, Vec<u8>)> = entries.iter().collect();
    sorted.sort_by_key(|e| e.0);
    if sorted.is_empty() || sorted.len() > MAX_ENTRIES {
        return Err(ContainerError::BadEntryCount(sorted.len() as u32));
    }
    if sorted[0].0 != ItemKind::Meta {
        return Err(ContainerError::MissingMeta);
    }
    for w in sorted.windows(2) {
        if w[0].0 == w[1].0 {
            return Err(ContainerError::DuplicateKind(w[0].0));
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(sorted.len() as u32).to_le_bytes());
    for (kind, data) in sorted {
        if data.len() as u64 > kind.max_len() {
            return Err(ContainerError::EntryTooLarge(*kind));
        }
        out.push(*kind as u8);
        out.extend_from_slice(&[0, 0, 0]);
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(&sha256(data));
        out.extend_from_slice(data);
    }
    let sum = sha256(&out);
    out.extend_from_slice(&sum);
    Ok(out)
}

/// Urai dan verifikasi berkas snapshot. Mengembalikan entri (urut jenis).
pub fn decode(bytes: &[u8]) -> Result<Vec<(ItemKind, Vec<u8>)>, ContainerError> {
    if bytes.len() > max_file_len() {
        return Err(ContainerError::TooLarge);
    }
    if bytes.len() < HEADER + TRAILER {
        return Err(ContainerError::TooShort);
    }
    if &bytes[..8] != MAGIC {
        return Err(ContainerError::BadMagic);
    }
    let (body, trailer) = bytes.split_at(bytes.len() - TRAILER);
    if sha256(body) != trailer {
        return Err(ContainerError::ChecksumMismatch);
    }
    let version = u32::from_le_bytes(body[8..12].try_into().expect("4 byte"));
    if version != FORMAT_VERSION {
        return Err(ContainerError::UnsupportedVersion(version));
    }
    let count = u32::from_le_bytes(body[12..16].try_into().expect("4 byte"));
    if count == 0 || count as usize > MAX_ENTRIES {
        return Err(ContainerError::BadEntryCount(count));
    }
    let mut pos = HEADER;
    let mut out: Vec<(ItemKind, Vec<u8>)> = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let h = body
            .get(pos..pos + ENTRY_HEADER)
            .ok_or(ContainerError::Truncated)?;
        let kind = ItemKind::from_u8(h[0]).ok_or(ContainerError::UnknownKind(h[0]))?;
        if h[1..4] != [0, 0, 0] {
            return Err(ContainerError::ReservedNotZero);
        }
        let len = u64::from_le_bytes(h[4..12].try_into().expect("8 byte"));
        if len > kind.max_len() {
            return Err(ContainerError::EntryTooLarge(kind));
        }
        if out.iter().any(|(k, _)| *k == kind) {
            return Err(ContainerError::DuplicateKind(kind));
        }
        let sum: [u8; 32] = h[12..44].try_into().expect("32 byte");
        pos += ENTRY_HEADER;
        let len = len as usize;
        let data = body.get(pos..pos + len).ok_or(ContainerError::Truncated)?;
        if sha256(data) != sum {
            return Err(ContainerError::EntryChecksumMismatch(kind));
        }
        out.push((kind, data.to_vec()));
        pos += len;
    }
    if pos != body.len() {
        return Err(ContainerError::TrailingBytes);
    }
    if !out.iter().any(|(k, _)| *k == ItemKind::Meta) {
        return Err(ContainerError::MissingMeta);
    }
    out.sort_by_key(|e| e.0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<(ItemKind, Vec<u8>)> {
        vec![
            (ItemKind::ApoDll, b"MZ\x90\x00fake".to_vec()),
            (ItemKind::Meta, b"{}".to_vec()),
            (ItemKind::MicGain, b"{\"g\":1}".to_vec()),
        ]
    }

    #[test]
    fn roundtrip() {
        let b = encode(&sample()).unwrap();
        let d = decode(&b).unwrap();
        assert_eq!(d.len(), 3);
        assert_eq!(d[0].0, ItemKind::Meta);
        assert_eq!(d[1].1, b"MZ\x90\x00fake");
    }

    #[test]
    fn every_single_byte_flip_is_detected() {
        let b = encode(&sample()).unwrap();
        for i in 0..b.len() {
            let mut c = b.clone();
            c[i] ^= 0x01;
            assert!(decode(&c).is_err(), "flip di byte {i} lolos");
        }
    }

    #[test]
    fn every_truncation_is_detected() {
        let b = encode(&sample()).unwrap();
        for n in 0..b.len() {
            assert!(decode(&b[..n]).is_err(), "potong {n} lolos");
        }
    }

    #[test]
    fn rejects_structural_problems() {
        assert_eq!(encode(&[]), Err(ContainerError::BadEntryCount(0)));
        assert_eq!(
            encode(&[(ItemKind::MicGain, vec![])]),
            Err(ContainerError::MissingMeta)
        );
        assert_eq!(
            encode(&[(ItemKind::Meta, vec![]), (ItemKind::Meta, vec![])]),
            Err(ContainerError::DuplicateKind(ItemKind::Meta))
        );
        assert_eq!(
            encode(&[(ItemKind::Meta, vec![0; 5000])]),
            Err(ContainerError::EntryTooLarge(ItemKind::Meta))
        );
    }

    /// Bangun berkas dengan checksum akhir yang benar tetapi isi salah,
    /// untuk memastikan pemeriksaan struktur tetap jalan.
    fn reseal(mut body: Vec<u8>) -> Vec<u8> {
        let s = sha256(&body);
        body.extend_from_slice(&s);
        body
    }

    #[test]
    fn resealed_tampering_is_detected() {
        let b = encode(&sample()).unwrap();
        let body = b[..b.len() - 32].to_vec();
        // Versi lain.
        let mut v = body.clone();
        v[8] = 2;
        assert_eq!(
            decode(&reseal(v)),
            Err(ContainerError::UnsupportedVersion(2))
        );
        // Jumlah entri berlebih.
        let mut v = body.clone();
        v[12] = 9;
        assert_eq!(decode(&reseal(v)), Err(ContainerError::BadEntryCount(9)));
        // Byte sisa di akhir.
        let mut v = body.clone();
        v.push(0);
        assert_eq!(decode(&reseal(v)), Err(ContainerError::TrailingBytes));
        // Data entri diubah: checksum entri gagal.
        let mut v = body.clone();
        let last = v.len() - 1;
        v[last] ^= 1;
        assert!(matches!(
            decode(&reseal(v)),
            Err(ContainerError::EntryChecksumMismatch(_))
        ));
        // Jenis tak dikenal.
        let mut v = body;
        v[HEADER] = 99;
        assert_eq!(decode(&reseal(v)), Err(ContainerError::UnknownKind(99)));
    }
}
