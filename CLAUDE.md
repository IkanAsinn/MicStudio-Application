# CLAUDE.md

Panduan untuk agent yang mengerjakan repo ini. Baca sebelum menulis kode.

## Proyek

**Mic Studio**: aplikasi Windows untuk mic apa pun (generik, D48; HyperX Cloud 3 USB adalah perangkat uji utama). Fitur: noise suppression, gate dan gain (sensitivitas mic), EQ dengan preset seperti G Hub, dan cadangan otomatis. Harus langsung terpakai di Discord, Teams, Zoom, dan browser, ringan di CPU/RAM/daya, dan sangat aman.

Prioritas, berurutan: **aman, hasil suara bagus, hemat daya**. Waktu pengembangan bukan kendala. Jangan menambah fitur di luar rencana.

## Sumber kebenaran

- `docs/PLAN.md`: rencana lengkap (tujuan, arsitektur, tahapan, testing, cadangan, risiko, poin penting). **Jika file ini tidak ada, hentikan dan laporkan; jangan menebak isinya.**
- `docs/mockup/*.dc.html`: mockup UI 4 layar (Equalizer, Noise dan Gate, Cadangan, Tray dan Status). Baca sebagai HTML. Angka di dalamnya hanya contoh.
- `docs/PROMPT_CLOUD.md`: tugas awal untuk Claude Code cloud (apa yang dikerjakan, urutan, format laporan).

## Arsitektur singkat

- Pengiriman suara: **APO (Audio Processing Object)** sebagai endpoint effect (EFX, `,7`, beserta daftar mode EFX) pada mic yang dipilih pengguna, satu atau lebih (hasil riset Fase 4, DECISIONS D35; generik sejak D48; beberapa mic sejak D62), berjalan di `audiodg.exe` mode user. Tanpa virtual cable, tanpa driver kernel. Equalizer APO hanya jalur sementara/cadangan.
- Inti DSP di Rust (`dsp-core`), dipakai app uji, harness, dan APO. Shim C++ tipis untuk COM.
- Rantai: gain, high-pass, noise suppression, gate, EQ, kompresor, limiter. Noise suppression modular (RNNoise untuk profil Hemat, model lebih kuat untuk Kualitas).
- Rantai: mono, 48 kHz, frame 10 ms. Mic stereo/array dan rate lain (8–192 kHz) disesuaikan lewat penggabungan kanal dan resampling (D49).

## Aturan keras

- **Fail-open:** konfigurasi hilang atau rusak berarti audio dilewatkan apa adanya.
- Jalur proses audio: tanpa alokasi memori, tanpa lock, tanpa panic. `catch_unwind` di batas FFI. Tangani NaN/Inf dan denormal, clamp semua nilai.
- Parser (preset, impor, cadangan) ketat, nilai dibatasi rentangnya, dan di-fuzz. File preset tidak pernah mengeksekusi apa pun.
- Dilarang: driver kernel, test-signing, menurunkan Secure Boot, telemetri, menulis audio ke disk atau jaringan, memuat plugin VST ke dalam APO.
- Uninstaller ditulis dan diuji sebelum installer. CLSID berbeda untuk debug dan rilis. Registrasi hanya ke mic yang dipilih pengguna (mic default saat pemasangan pertama, lalu ditambah satu per satu; D62), tidak pernah ke semua mic secara otomatis. Pemasangan pertama dalam mode bypass.

## Batas lingkungan

Lingkungan cloud adalah Linux. Bisa dikerjakan di sana: logika DSP, preset, cadangan, tes, fuzz, benchmark relatif, CI, dokumentasi. **Tidak bisa** diuji di sana: COM/APO, registry, perangkat audio, installer, UI Windows.

- Kode khusus Windows boleh ditulis (`#[cfg(windows)]` atau crate terpisah), tapi diberi label **"belum diuji di Windows"**. Jangan pernah menyatakannya teruji.
- Benchmark CPU di Linux hanya relatif; beri label itu. Jangan mengarang angka.
- Jika jaringan ke crates.io tidak terjangkau, kerjakan bagian yang hanya butuh `std` dan catat dependensi yang kurang di `DEPENDENCIES.md`.

## Perintah

```
cargo test --workspace
cargo clippy --workspace -- -D warnings
cargo fmt --check
```

Ketiganya harus lolos sebelum commit. (Struktur workspace dibuat pada tahap 1 di `docs/PROMPT_CLOUD.md`.)

## Cara bekerja

- Commit kecil dengan pesan bermakna, di cabang terpisah untuk perubahan besar.
- Keputusan yang butuh pemilik repo: pilih default paling aman dan reversibel, catat di `DECISIONS.md`, lanjut. Kumpulkan yang benar-benar butuh input di akhir laporan.
- `PROGRESS.md` memuat status tiap gerbang pengujian dari PLAN.md dengan bukti (nama tes atau perintah). Pisahkan: terverifikasi, ditulis tapi belum diuji, belum dikerjakan.
- Bahasa dokumentasi dan komentar tingkat tinggi: Indonesia. Identifier kode: Inggris.
