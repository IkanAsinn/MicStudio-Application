# Tugas: bangun Mic Studio (bagian yang bisa dikerjakan di Claude Code cloud)

## Konteks

Aku ingin membuat aplikasi Windows bernama **Mic Studio** untuk headset USB HyperX Cloud 3 (tanpa software bawaan). Fiturnya: noise suppression, gate dan gain (sensitivitas mic), EQ dengan preset seperti G Hub, serta cadangan otomatis. Hasilnya harus langsung terpakai di Discord, Teams, Zoom, dan browser, ringan di CPU/RAM/daya, dan sangat aman (tanpa driver kernel, tanpa risiko BSOD). Waktu pengembangan bukan kendala.

Semua keputusan desain sudah ada di dua artifact:

- **Rencana lengkap** (tujuan, arsitektur, tahapan, testing, cadangan, risiko, poin penting): https://claude.ai/artifact/63CgGEaE7F7dLxt6mmKBqR
- **Mockup UI** (4 layar: Equalizer, Noise dan Gate, Cadangan, Tray dan Status): https://claude.ai/artifact/HtWoJQpRv1SjxjoY9v1nTk

Link itu privat, jadi kemungkinan kamu tidak bisa membukanya. Salinannya ada di repo: `docs/PLAN.md` (rencana) dan `docs/mockup/*.dc.html` (mockup, baca sebagai HTML). **Baca keduanya sepenuhnya sebelum menulis kode.** Jika `docs/PLAN.md` tidak ada, hentikan dan laporkan, jangan menebak isinya.

Ringkasan keputusan inti (rinciannya di PLAN.md):

- Jalur pengiriman: **APO (Audio Processing Object)** di level endpoint effect pada mic Cloud 3, berjalan di `audiodg.exe` mode user. Tanpa virtual cable dan tanpa driver kernel. Equalizer APO hanya jalur sementara/cadangan.
- Inti pengolah suara ditulis sekali di **Rust (`dsp-core`)**, dipakai oleh app uji, harness, dan APO. Shim C++ tipis untuk COM akan menyusul di Windows.
- Rantai: gain, high-pass, noise suppression, gate, EQ, kompresor, limiter. Noise suppression modular: RNNoise (profil Hemat) dan model lebih kuat (profil Kualitas) yang di-benchmark.
- Fail-open: konfigurasi hilang atau rusak berarti audio dilewatkan apa adanya. Tanpa alokasi memori dan tanpa lock di jalur proses audio. `catch_unwind` di batas FFI.
- Format mic: mono, 24-bit, 48 kHz. Frame 10 ms.

## Batas lingkungan (penting, jujur soal ini)

Lingkunganmu Linux. Kamu **bisa**: logika DSP, parser, preset, logika cadangan, unit test, golden test, fuzz, benchmark relatif, dokumentasi, CI, dan kode Windows yang hanya perlu dikompilasi. Kamu **tidak bisa**: menjalankan atau menguji COM/APO, registry, audio device, installer, atau UI Windows. Benchmark CPU di sini hanya relatif, bukan angka final.

Aturan untuk itu:

- Kode khusus Windows boleh ditulis (di balik `#[cfg(windows)]` atau crate terpisah), tapi **jangan pernah menyatakan bahwa itu sudah teruji**. Beri label "belum diuji di Windows" di kode dan laporan.
- Cek akses jaringan lebih dulu (`cargo fetch` untuk satu crate). Jika crates.io tidak terjangkau, jangan berhenti: kerjakan bagian yang hanya butuh `std`, tulis dependensi yang dibutuhkan di `DEPENDENCIES.md`, dan laporkan.
- Jangan mengarang hasil. Angka benchmark harus dari run nyata dan diberi label "relatif, Linux".
- Dilarang: driver kernel, test-signing, menurunkan Secure Boot, telemetri, menulis audio ke disk atau jaringan.

## Yang dikerjakan, berurutan (kerjakan sebanyak mungkin, tanpa menunggu aku)

Gunakan cabang dan commit kecil yang bermakna. Tiap tahap harus lolos `cargo test`, `cargo clippy -- -D warnings`, dan `cargo fmt --check` sebelum lanjut.

**1. Scaffold repo**
Cargo workspace dengan crate: `dsp-core`, `preset`, `backup`, `dsp-cli` (baca WAV, proses, tulis WAV), `harness-stub` (kerangka untuk L1, hanya kompilasi), dan folder `windows/` (kerangka `apo` dan `app`, hanya kompilasi, belum diuji). Tambahkan `README.md`, `ARCHITECTURE.md` (ringkas, rujuk PLAN.md), `PROGRESS.md` (status tiap gerbang dari bagian Testing di PLAN.md: selesai, belum, atau tidak bisa di cloud), dan CI GitHub Actions: job Ubuntu (test, clippy, fmt, miri untuk dsp-core) dan job `windows-latest` (hanya `cargo check`/`build` crate Windows).

**2. `dsp-core` (prioritas tertinggi)**
- Blok: gain, high-pass, EQ biquad (peak, low/high shelf, HP/LP; koefisien dihitung di luar jalur audio), gate (ambang, attack, release, hysteresis), kompresor, limiter, dan noise suppression di balik trait (`NoiseSuppressor`) sehingga RNNoise dan model lain bisa ditukar. Untuk RNNoise pakai crate Rust murni seperti `nnnoiseless` jika bisa diunduh.
- Jalur proses: tanpa alokasi, tanpa lock, tanpa panic; semua buffer dialokasikan saat init. Tangani NaN/Inf, denormal, dan nilai di luar batas (clamp). Pergantian parameter harus mulus (tanpa klik), pakai smoothing.
- Mode bypass/fail-open sebagai bagian API, dan saklar Efek Aktif/Mati yang kontrolnya diredupkan di UI tapi tetap bisa diubah (lihat mockup).
- Tes: unit test per blok; golden WAV (sinyal sintetis: sweep, noise, impuls) dengan toleransi; uji batas (NaN, nilai ekstrem, buffer ukuran aneh, sample rate lain); fuzz/property test (`proptest` atau `cargo-fuzz`); cek tanpa alokasi di jalur proses (misalnya allocator penghitung atau `assert_no_alloc`); `miri` untuk bagian unsafe; benchmark tenggat 10 ms per frame (laporkan sebagai relatif).

**3. `preset`**
Skema preset berversi (JSON atau TOML), parser ketat dengan semua nilai dibatasi rentangnya, ekspor dan impor satu file per preset, dan 9 preset bawaan sesuai tabel di PLAN.md (Flat, Voice Boost, Siaran, Podcast, Gaming/Discord, Ruangan Berisik, Warm, Jernih, Radio/Telepon). Preset bawaan tidak bisa diubah, bisa diduplikasi. File preset tidak pernah mengeksekusi apa pun. Fuzz parser dengan masukan rusak dan berukuran besar.

**4. `backup`**
Logika cadangan sesuai bagian "Cadangan otomatis" di PLAN.md: snapshot berisi preset, pengaturan aplikasi, salinan DLL APO terakhir yang stabil, nilai gain terakhir, dan data registrasi APO (lewat trait penyimpanan agar registry Windows bisa disuntikkan; di Linux pakai implementasi palsu berbasis folder). Penulisan atomik (file sementara lalu rename), checksum SHA-256, nomor versi format, retensi sekitar 10 snapshot ditambah terakhir-baik dan sebelum-pemasangan (dua yang terakhir tidak dihapus otomatis), penandaan terakhir-baik, pemulihan, ekspor. Uji: file rusak, snapshot terpotong, checksum tidak cocok, folder penuh, pemulihan berulang, fuzz.

**5. Penyetelan kualitas suara (sejauh bisa di sini)**
Bangun `dsp-cli` agar aku bisa memproses rekaman WAV milikku di laptop dan mendengarkan hasilnya. Siapkan skrip evaluasi objektif (misalnya pengurangan noise di segmen non-bicara, distorsi, level) memakai sinyal sintetis. Jangan menyimpulkan kualitas "enak didengar" tanpa sampel asli: itu butuh rekamanku (lihat bagian keputusan).

**6. Kerangka Windows (hanya kompilasi, belum diuji)**
Di `windows/`: antarmuka COM APO (`IAudioProcessingObject` dan turunannya) sebagai shim tipis yang memanggil `dsp-core` lewat FFI dengan `catch_unwind`; pembacaan preset dari file di ProgramData; penanda inisialisasi yang menonaktifkan APO setelah kegagalan berulang; `IAudioEndpointVolume` untuk gain; `IMMNotificationClient` untuk device muncul dan resume; autostart tertunda; kerangka installer dan uninstaller (uninstaller dikerjakan lebih dulu dan memulihkan registry dari snapshot). CLSID berbeda untuk debug dan rilis; registrasi hanya ke satu endpoint; pemasangan pertama dalam mode bypass. Tandai semuanya "belum diuji di Windows". Jika sebuah API Windows tidak yakin, tulis TODO dengan referensi dokumentasi, jangan menebak.

**7. Penutup**
Perbarui `PROGRESS.md` dengan tabel jujur: tiap gerbang di PLAN.md, statusnya, dan bukti (nama tes atau perintah). Buat `NEXT_STEPS_WINDOWS.md`: langkah berurutan yang harus kulakukan sendiri di laptop Windows (instal Rust x64 dan Visual Studio C++ Build Tools, build, tahap uji L1 sampai L3, titik pemulihan sistem, urutan pengaktifan blok satu per satu).

## Aturan kerja

- Bekerja otonom: jangan bertanya di tengah jalan. Jika ada keputusan yang butuh aku, pilih default yang paling aman dan reversibel, catat di `DECISIONS.md`, lalu lanjut.
- Prioritas, berurutan: aman, hasil suara bagus, hemat daya. Jangan menambah fitur di luar PLAN.md.
- Jangan membuat aplikasi tampak lebih jadi daripada kenyataannya. Laporan akhir harus memisahkan: sudah diverifikasi (dengan bukti), sudah ditulis tapi belum diuji, dan belum dikerjakan.

## Hasil akhir yang kuminta

Satu laporan singkat di akhir, dengan urutan ini:

1. Ringkasan apa yang selesai dan teruji di cloud, apa yang ditulis tapi belum teruji, apa yang belum dikerjakan.
2. Angka benchmark (berlabel relatif) dan hasil uji utama.
3. **Keputusan yang butuh inputku** (di paling akhir): daftar bernomor, tiap butir berisi pilihan, rekomendasimu, dan dampaknya. Jangan memasukkan hal yang sudah kamu putuskan sendiri dengan aman. Kandidat yang kuperkirakan: kerangka UI (WinUI 3 lewat `windows-rs`, atau Slint/egui yang lebih ringan), pilihan model profil Kualitas dan kebutuhan rekaman mic asliku untuk menyetel, lisensi repo, nama dan visibilitas repo, tombol pintas global, metode autostart (HKCU Run atau Task Scheduler), dan apakah registri endpoint bisa dipulihkan tanpa admin.
