# nnnoiseless (salinan Mic Studio)

Salinan dari [`nnnoiseless`](https://github.com/jneem/nnnoiseless) 0.5.2 (crates.io), lisensi BSD-3-Clause (`COPYING`, `AUTHORS`). Model RNNoise (`src/weights.rnn`) dan algoritmanya tidak diubah.

## Kenapa disalin

`nnnoiseless` 0.5.2 memakai `easyfft`. `easyfft` menyimpan rencana FFT dan buffer scratch di thread-local, lalu membuatnya saat pertama kali dipakai di setiap thread. Akibatnya frame pertama pada thread audio baru mengalokasikan memori. Ini melanggar aturan "jalur audio tanpa alokasi": di dalam `audiodg.exe`, gagal alokasi berarti proses abort (DECISIONS.md D8).

## Yang diubah

- `src/features.rs`: rencana `realfft` (maju dan balik), buffer scratch, dan salinan masukan IFFT dibuat sekali di `DenoiseFeatures::new`. Spektrum `x` dan `p` menjadi `Box<[Complex32]>`. Operasi `DynRealDft` diganti loop biasa dengan rentang bin yang sama persis (termasuk `get_frequency_bins`, bin 1..479).
- `src/features.rs` dan `src/lib.rs`: tabel window dan DCT bersama (`common()`, `OnceCell`) diisi di `DenoiseFeatures::new`, bukan pada frame pertama. Thread audio hanya membaca `OnceCell::get` (tanpa lock), tidak pernah menunggu thread audio lain yang sedang mengisinya.
- `src/lib.rs` dan `src/denoise.rs`: modul bin, capi, train, dan dasp dibuang beserta tesnya (data tes upstream tidak ikut dalam crate).

Keluaran dibandingkan dengan crate upstream oleh tes `crates/dsp-core/tests/rnnoise_vendored.rs`, dan tes `no_alloc` mencakup frame pertama.
