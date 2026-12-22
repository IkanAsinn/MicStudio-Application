# Arsitektur

Ringkasan teknis. Rencana lengkap, alasan, dan risiko ada di [`docs/PLAN.md`](docs/PLAN.md); keputusan rinci di [`DECISIONS.md`](DECISIONS.md).

## Jalur suara

```
mic Cloud III -> audiodg.exe
                 └─ SFX (capture, mode Default) : MicStudioApo.dll
                      shim COM C++  ──C ABI──>  micstudio-apo (Rust, staticlib)
                                                  └─ dsp-core::Processor
                 -> Discord / Teams / Zoom / browser
```

APO dipasang sebagai SFX (`{d04e05a6-…},5`) di endpoint mic Cloud III, bukan EFX; alasannya hasil riset Fase 4 (DECISIONS D26). APO hanya memproses audio di endpoint yang tercatat di `install.json`; di endpoint lain audio disalin apa adanya (D27). APO berjalan di `audiodg.exe` mode user (tanpa driver kernel, tanpa virtual cable). APO membaca konfigurasi sendiri dari `%ProgramData%\MicStudio\active.json` saat `LockForProcess`, jadi tidak bergantung pada aplikasi pengendali saat boot.

## Rantai DSP (`crates/dsp-core`)

Mono, 48 kHz, frame 10 ms (480 sampel):

`gain -> high-pass -> noise suppression -> gate -> EQ 10 band -> kompresor -> limiter (lookahead 1 ms)`

- Buffer berukuran apa pun masuk FIFO frame; latensi konstan 1007 sampel (21,0 ms) = frame 480 + RNNoise 480 + limiter 47.
- Parameter dikompilasi (koefisien biquad RBJ) di thread kontrol, dikirim lewat triple buffer tanpa lock (`exchange.rs`, satu-satunya `unsafe`, dicek `miri`), lalu dihaluskan per 16 sampel di thread audio.
- Tanpa alokasi dan lock di `process` (dicek tes penghitung alokasi; pengecualian frame pertama RNNoise, DECISIONS D8). NaN/Inf dibersihkan, denormal di-flush, semua nilai di-clamp. Keluaran non-finite memicu fallback ke suara asli dan reset.
- Saklar Efek Aktif/Mati crossfade satu frame; saat mati, keluaran = masukan tertunda, identik bit-per-bit.
- Noise suppression lewat trait `NoiseSuppressor` (RNNoise via `nnnoiseless` untuk profil Hemat).

## Crate

| Crate | Isi | Status |
| --- | --- | --- |
| `crates/dsp-core` | Rantai DSP, meter atomik, triple buffer | Diuji (Linux + Windows CI) |
| `crates/preset` | Skema preset/pengaturan/active.json, 9 preset bawaan, pustaka preset, parser ketat | Diuji, di-fuzz |
| `crates/backup` | Kontainer `.mss` ber-SHA-256, snapshot otomatis/manual/pre-install/terakhir-baik, pemulihan | Diuji, di-fuzz |
| `crates/dsp-cli` | Alat pengembang: proses WAV, sinyal sintetis, evaluasi objektif | Diuji |
| `crates/harness-stub` | Harness L1 tiruan yang menggerakkan C ABI APO | Diuji (Linux) |
| `windows/apo` | C ABI fail-open (`ffi.rs`), penanda inisialisasi, CLSID; shim COM C++ (`shim/`) | Rust diuji; shim **belum diuji di Windows** |
| `windows/app` | Pemasang/pelepas, health check, autostart; modul `win` (registry, COM, MMDevice, volume, notifikasi) | Logika portabel diuji; `win` **belum diuji di Windows** |
| `fuzz/` | Target cargo-fuzz untuk parser | Dijalankan |

## Batas FFI (`windows/apo/src/ffi.rs`)

- Semua fungsi `extern "C"` dibungkus `catch_unwind`. Setelah panic, objek "poisoned" dan hanya menyalin audio.
- Pointer null, jumlah frame liar, format multikanal: audio disalin apa adanya.
- `active.json` hilang/rusak, atau penanda inisialisasi mencatat crash berulang: efek tidak pernah aktif (fail-open).

## Data di disk

`%ProgramData%\MicStudio\`: `active.json` (dibaca APO), `guard\apo-guard.json` (penanda inisialisasi; satu-satunya folder yang ditulisi APO), `install.json` (catatan pemasang), `settings.json`, `backups\*.mss`. Tidak ada audio yang ditulis ke disk atau dikirim ke jaringan; tanpa telemetri.

## Pemasangan

Pelepas ditulis dan diuji lebih dulu. Pemasang: pilih mic (pertama: satu; mic berikutnya ditambah satu per satu, D62), tolak bila ada APO lain, buat snapshot `pre-install`, tulis `active.json` dengan efek mati (bypass), daftarkan COM dengan CLSID sesuai profil build (debug/rilis berbeda), tulis FxProperties, verifikasi, dan rollback otomatis bila satu langkah gagal.
