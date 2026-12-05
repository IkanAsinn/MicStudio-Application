//! Pembaca bobot MSDFN (lihat `tools/dfn-export`). Ketat: bentuk tiap tensor
//! harus sama persis dengan model DFN3-LL, semua nilai hingga, tidak ada byte
//! sisa. Tidak ada yang dieksekusi dari berkas.

use std::fmt;

const MAGIC: &[u8; 8] = b"MSDFN01\0";
/// Batas ukuran berkas (bobot f32 DFN3-LL sekitar 39 MB).
pub const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WeightsError {
    TooLarge,
    BadMagic,
    Truncated,
    TrailingBytes,
    BadName,
    Duplicate(String),
    Unknown(String),
    Missing(&'static str),
    Shape(&'static str),
    NonFinite(&'static str),
}

impl fmt::Display for WeightsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "weights file too large"),
            Self::BadMagic => write!(f, "not an MSDFN weights file"),
            Self::Truncated => write!(f, "weights file truncated"),
            Self::TrailingBytes => write!(f, "unexpected data after the last tensor"),
            Self::BadName => write!(f, "invalid tensor name"),
            Self::Duplicate(n) => write!(f, "duplicate tensor {n}"),
            Self::Unknown(n) => write!(f, "unknown tensor {n}"),
            Self::Missing(n) => write!(f, "missing tensor {n}"),
            Self::Shape(n) => write!(f, "wrong shape for tensor {n}"),
            Self::NonFinite(n) => write!(f, "non-finite value in tensor {n}"),
        }
    }
}

impl std::error::Error for WeightsError {}

/// Bentuk yang diharapkan tiap tensor (urutan = indeks di [`Weights`]).
pub(crate) const SPEC: &[(&str, &[u32])] = &[
    ("enc.erb_conv0.w", &[64, 1, 3, 3]),
    ("enc.erb_conv0.b", &[64]),
    ("enc.erb_conv1.dw", &[64, 1, 2, 3]),
    ("enc.erb_conv1.pw", &[64, 64, 1, 1]),
    ("enc.erb_conv1.pb", &[64]),
    ("enc.erb_conv2.dw", &[64, 1, 2, 3]),
    ("enc.erb_conv2.pw", &[64, 64, 1, 1]),
    ("enc.erb_conv2.pb", &[64]),
    ("enc.erb_conv3.dw", &[64, 1, 2, 3]),
    ("enc.erb_conv3.pw", &[64, 64, 1, 1]),
    ("enc.erb_conv3.pb", &[64]),
    ("enc.df_conv0.dw", &[64, 1, 3, 3]),
    ("enc.df_conv0.pw", &[64, 64, 1, 1]),
    ("enc.df_conv0.pb", &[64]),
    ("enc.df_conv1.dw", &[64, 1, 2, 3]),
    ("enc.df_conv1.pw", &[64, 64, 1, 1]),
    ("enc.df_conv1.pb", &[64]),
    ("enc.df_fc_emb", &[16, 192, 32]),
    ("enc.lin_in", &[16, 32, 32]),
    ("enc.lin_out", &[16, 32, 32]),
    ("enc.gru0.w", &[1, 1536, 512]),
    ("enc.gru0.r", &[1, 1536, 512]),
    ("enc.gru0.b", &[1, 3072]),
    ("enc.lsnr.w", &[512, 1]),
    ("enc.lsnr.b", &[1]),
    ("erb.lin_in", &[16, 32, 32]),
    ("erb.lin_out", &[16, 32, 32]),
    ("erb.gru0.w", &[1, 1536, 512]),
    ("erb.gru0.r", &[1, 1536, 512]),
    ("erb.gru0.b", &[1, 3072]),
    ("erb.gru1.w", &[1, 1536, 512]),
    ("erb.gru1.r", &[1, 1536, 512]),
    ("erb.gru1.b", &[1, 3072]),
    ("erb.conv3p.w", &[64, 1, 1, 1]),
    ("erb.conv3p.b", &[64]),
    ("erb.convt3.dw", &[64, 1, 2, 3]),
    ("erb.convt3.pw", &[64, 64, 1, 1]),
    ("erb.convt3.pb", &[64]),
    ("erb.conv2p.w", &[64, 1, 1, 1]),
    ("erb.conv2p.b", &[64]),
    ("erb.convt2.dw", &[64, 1, 1, 3]),
    ("erb.convt2.pw", &[64, 64, 1, 1]),
    ("erb.convt2.pb", &[64]),
    ("erb.conv1p.w", &[64, 1, 1, 1]),
    ("erb.conv1p.b", &[64]),
    ("erb.convt1.dw", &[64, 1, 1, 3]),
    ("erb.convt1.pw", &[64, 64, 1, 1]),
    ("erb.convt1.pb", &[64]),
    ("erb.conv0p.w", &[64, 1, 1, 1]),
    ("erb.conv0p.b", &[64]),
    ("erb.conv0_out.w", &[1, 64, 2, 3]),
    ("erb.conv0_out.b", &[1]),
    ("df.convp.dw", &[10, 32, 5, 1]),
    ("df.convp.pw", &[10, 10, 1, 1]),
    ("df.convp.pb", &[10]),
    ("df.lin_in", &[8, 64, 64]),
    ("df.gru0.w", &[1, 1536, 512]),
    ("df.gru0.r", &[1, 1536, 512]),
    ("df.gru0.b", &[1, 3072]),
    ("df.gru1.w", &[1, 1536, 512]),
    ("df.gru1.r", &[1, 1536, 512]),
    ("df.gru1.b", &[1, 3072]),
    ("df.gru2.w", &[1, 1536, 512]),
    ("df.gru2.r", &[1, 1536, 512]),
    ("df.gru2.b", &[1, 3072]),
    ("df.skip", &[16, 32, 32]),
    ("df.out", &[16, 32, 60]),
];

/// Semua tensor model, berurutan seperti [`SPEC`].
pub struct Weights {
    pub(crate) t: Vec<Vec<f32>>,
}

impl Weights {
    pub(crate) fn get(&self, name: &str) -> &[f32] {
        let i = SPEC
            .iter()
            .position(|(n, _)| *n == name)
            .expect("nama tensor tetap di kode");
        &self.t[i]
    }

    /// Ambil isi tensor (meninggalkan tensor kosong), untuk melepas salinan
    /// f32 setelah dikonversi.
    pub(crate) fn take(&mut self, name: &str) -> Vec<f32> {
        let i = SPEC
            .iter()
            .position(|(n, _)| *n == name)
            .expect("nama tensor tetap di kode");
        std::mem::take(&mut self.t[i])
    }

    /// Baca berkas MSDFN. Gagal pada penyimpangan apa pun.
    pub fn parse(b: &[u8]) -> Result<Weights, WeightsError> {
        if b.len() > MAX_BYTES {
            return Err(WeightsError::TooLarge);
        }
        let mut r = Reader { b, pos: 0 };
        if r.take(8)? != MAGIC {
            return Err(WeightsError::BadMagic);
        }
        let count = r.u32()? as usize;
        if count != SPEC.len() {
            return Err(WeightsError::Truncated);
        }
        let mut t: Vec<Option<Vec<f32>>> = (0..SPEC.len()).map(|_| None).collect();
        for _ in 0..count {
            let nlen = usize::from(r.u8()?);
            let name = std::str::from_utf8(r.take(nlen)?).map_err(|_| WeightsError::BadName)?;
            let idx = SPEC
                .iter()
                .position(|(n, _)| *n == name)
                .ok_or_else(|| WeightsError::Unknown(name.chars().take(64).collect()))?;
            let (sname, shape) = SPEC[idx];
            if t[idx].is_some() {
                return Err(WeightsError::Duplicate(name.to_owned()));
            }
            let nd = usize::from(r.u8()?);
            if nd != shape.len() {
                return Err(WeightsError::Shape(sname));
            }
            for &want in shape {
                if r.u32()? != want {
                    return Err(WeightsError::Shape(sname));
                }
            }
            let n: usize = shape.iter().map(|&d| d as usize).product();
            let raw = r.take(n.checked_mul(4).ok_or(WeightsError::TooLarge)?)?;
            let v: Vec<f32> = raw
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            if !v.iter().all(|x| x.is_finite()) {
                return Err(WeightsError::NonFinite(sname));
            }
            t[idx] = Some(v);
        }
        if r.pos != b.len() {
            return Err(WeightsError::TrailingBytes);
        }
        let t = t
            .into_iter()
            .zip(SPEC)
            .map(|(v, (n, _))| v.ok_or(WeightsError::Missing(n)))
            .collect::<Result<_, _>>()?;
        Ok(Weights { t })
    }

    /// Jumlah parameter.
    pub fn len(&self) -> usize {
        self.t.iter().map(Vec::len).sum()
    }

    /// Selalu `false` untuk bobot yang lolos [`Weights::parse`].
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WeightsError> {
        let end = self.pos.checked_add(n).ok_or(WeightsError::Truncated)?;
        let s = self.b.get(self.pos..end).ok_or(WeightsError::Truncated)?;
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, WeightsError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, WeightsError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
}

/// Berkas MSDFN berisi bobot acak kecil dengan bentuk benar, untuk tes tanpa
/// berkas model.
#[doc(hidden)]
pub fn synthetic(seed: u32) -> Vec<u8> {
    let mut s = seed.wrapping_mul(2_654_435_761).max(1);
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(SPEC.len() as u32).to_le_bytes());
    for (name, shape) in SPEC {
        out.push(name.len() as u8);
        out.extend_from_slice(name.as_bytes());
        out.push(shape.len() as u8);
        for d in *shape {
            out.extend_from_slice(&d.to_le_bytes());
        }
        let n: u32 = shape.iter().product();
        for _ in 0..n {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let v = (s as f32 / u32::MAX as f32 - 0.5) * 0.1;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_and_rejects_damage() {
        let b = synthetic(1);
        let w = Weights::parse(&b).unwrap();
        assert_eq!(w.len(), 9_739_248);
        assert_eq!(
            Weights::parse(&b[..b.len() - 1]).err(),
            Some(WeightsError::Truncated)
        );
        let mut extra = b.clone();
        extra.push(0);
        assert_eq!(
            Weights::parse(&extra).err(),
            Some(WeightsError::TrailingBytes)
        );
        let mut magic = b.clone();
        magic[0] = b'X';
        assert_eq!(Weights::parse(&magic).err(), Some(WeightsError::BadMagic));
        // Dimensi pertama tensor pertama diubah.
        let mut shape = b.clone();
        let off = 8 + 4 + 1 + SPEC[0].0.len() + 1;
        shape[off] = 63;
        assert_eq!(
            Weights::parse(&shape).err(),
            Some(WeightsError::Shape(SPEC[0].0))
        );
        // NaN di nilai pertama.
        let mut nan = b;
        let off = 8 + 4 + 1 + SPEC[0].0.len() + 1 + 4 * SPEC[0].1.len();
        nan[off..off + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(
            Weights::parse(&nan).err(),
            Some(WeightsError::NonFinite(SPEC[0].0))
        );
    }

    #[test]
    fn arbitrary_prefixes_never_panic() {
        let b = synthetic(2);
        for n in [0, 3, 8, 12, 13, 40, 1000] {
            assert!(Weights::parse(&b[..n]).is_err());
        }
    }
}
