<p align="center">
  <img src="windows/ui/assets/micstudio-256.png" alt="Logo MicStudio" width="128">
</p>

<h1 align="center">Mic Studio</h1>

Aplikasi Windows untuk mic apa pun (diuji terutama dengan HyperX Cloud III USB, juga Apple EarPods USB-C): noise suppression, gate dan gain, EQ dengan preset, dan cadangan otomatis, lewat APO di `audiodg.exe` (tanpa driver kernel, tanpa virtual cable).

**Status: build uji (pre-release).** APO, UI, tray, dan pemasang sudah berjalan di Windows 11 (diuji di VM dan PC pemilik repo). Uji di laptop (Lapisan 3) dan soak 8 jam belum. Rincian jujur ada di [`PROGRESS.md`](PROGRESS.md).

## Unduh

**[MicStudioSetup-0.1.0.exe](https://github.com/IkanAsinn/MicStudio-Application/releases/download/v0.1.0/MicStudioSetup-0.1.0.exe)** (Windows 11 x64, 42,5 MB; Windows 10 belum diuji). Catatan rilis, cara pasang, dan hash SHA-256 ada di halaman [rilis v0.1.0](https://github.com/IkanAsinn/MicStudio-Application/releases/tag/v0.1.0); semua rilis di [Releases](https://github.com/IkanAsinn/MicStudio-Application/releases).

- Pemasang ditandatangani sertifikat uji sendiri, jadi Windows SmartScreen bisa menampilkan "Unknown publisher".
- Pemasangan pertama memasang MicStudio ke **mic default Windows**; efek awalnya mati, nyalakan dari jendela MicStudio atau tray.
- Profil Quality butuh CPU dengan AVX2/FMA/F16C; tanpa itu dipakai Eco.
- Lisensi komponen pihak ketiga: [`THIRD-PARTY-NOTICES.txt`](THIRD-PARTY-NOTICES.txt).

## Dokumen

- [`docs/PLAN.md`](docs/PLAN.md): rencana lengkap (sumber kebenaran)
- [`ARCHITECTURE.md`](ARCHITECTURE.md): ringkasan arsitektur
- [`DECISIONS.md`](DECISIONS.md): keputusan yang diambil dan yang butuh pemilik repo
- [`PROGRESS.md`](PROGRESS.md): status tiap gerbang pengujian dengan bukti
- [`CLAUDE.md`](CLAUDE.md): aturan pengembangan

## Perintah

```
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo run -p harness-stub --release                # harness L1 tiruan
cargo bench -p dsp-core --bench deadline           # benchmark tenggat (relatif)
cargo +nightly miri test -p dsp-core --no-default-features --lib exchange
cd fuzz && cargo +nightly fuzz run preset_parse corpus/preset_parse seeds/preset_parse
cargo run -p dsp-cli -- eval --preset voice-boost  # evaluasi objektif sinyal sintetis
cargo run -p dsp-cli -- process in.wav out.wav --preset podcast
```
