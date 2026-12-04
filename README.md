# Mic Studio

Aplikasi Windows untuk mic apa pun (diuji terutama dengan HyperX Cloud III USB, juga Apple EarPods USB-C): noise suppression, gate dan gain, EQ dengan preset, dan cadangan otomatis, lewat APO di `audiodg.exe` (tanpa driver kernel, tanpa virtual cable).

**Status: kerangka awal, belum bisa dipakai.** Inti DSP, preset, cadangan, dan logika pemasangan sudah ditulis dan diuji di Linux/CI. Bagian Windows (APO COM, registry, perangkat audio) baru ditulis dan dicek kompilasinya, **belum diuji di Windows**. UI belum dibuat. Rincian jujur ada di [`PROGRESS.md`](PROGRESS.md); langkah di laptop di [`NEXT_STEPS_WINDOWS.md`](NEXT_STEPS_WINDOWS.md).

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
