# Keputusan

Keputusan yang diambil sendiri selama pengerjaan otonom (PROMPT_CLOUD.md). Tiap keputusan memakai default yang paling aman dan bisa dibalik. Yang benar-benar butuh pemilik repo ada di bagian akhir.

## Diambil (default aman, bisa dibalik)

| # | Keputusan | Alasan | Cara membalik |
| --- | --- | --- | --- |
| D1 | `docs/PLAN.md` diambil dari dokumen rencana milik pemilik repo (ekspor Markdown), karena tidak ada di repo. | CLAUDE.md mewajibkan PLAN.md; isinya tidak ditebak. | Ganti berkas dengan versi terbaru. |
| D2 | Kotak "high-pass" di preset memetakan ke blok HP rantai (bukan band EQ). | Rantai PLAN: gain, HP, NS, gate, EQ, ... | Ubah `to_chain_params`. |
| D3 | Noise suppression mati di semua preset kecuali Ruangan Berisik. | RNNoise memberi latensi 10 ms dan bisa merusak suara bersih; pengguna menyalakannya sendiri. | Ubah `builtin.rs`. |
| D4 | Limiter (-1 dBFS) tetap aktif di preset Flat. | Pengaman clipping; tidak mengubah suara di bawah ambang. | Matikan di preset. |
| D5 | De-esser tidak dibuat; Podcast memakai potongan EQ 7 kHz. | De-esser tidak ada di rantai PLAN (tanpa fitur di luar rencana). | Tambah blok bila PLAN diubah. |
| D6 | Level dinamika: gate sedang -50 dB, ketat -42 dB; kompresor ringan -18 dB/2:1, sedang -20/3:1, kuat -26/6:1. | Titik awal umum; tuning dengan rekaman asli (Fase 1). | Angka di `builtin.rs`. |
| D7 | Profil Kualitas memakai RNNoise (sama dengan Hemat) sampai model lain dipilih. | Tidak ada model kedua yang divalidasi; fail-safe ke yang teruji. | `ns::create_suppressor`. |
| D8 | Risiko terbuka: `nnnoiseless` (easyfft) mengalokasikan memori pada frame pertama **per thread** (50 alokasi), lalu 0. Bila audiodg memindahkan stream ke thread lain, alokasi terjadi lagi di thread audio baru. Gagal alokasi di Rust berarti **abort proses** (`audiodg.exe` mati), yang tidak bisa ditangkap `catch_unwind`. Diterima sementara dan dicatat. | Alokasi sekali per thread, bukan per frame; tetap melanggar aturan "tanpa alokasi" secara ketat. | **Wajib sebelum Fase 5** (memasang di PC utama): fork/vendor `nnnoiseless` dengan rencana FFT dibuat saat init, lalu tes tanpa alokasi diperluas ke frame pertama. |
| D9 | Shim COM ditulis dalam C++ (pola contoh SwapAPO), DSP di Rust lewat C ABI. Alternatif: COM penuh di Rust dengan crate `windows` (fitur `Win32_Media_Audio_Apo`). | Sesuai CLAUDE.md ("shim C++ tipis untuk COM"); contoh Microsoft tersedia untuk C++. | Ganti shim; C ABI tetap. |
| D10 | `dsp-cli` (alat pengembang) boleh menulis WAV. | Larangan "menulis audio ke disk" berlaku untuk APO/aplikasi; dsp-cli hanya alat tuning offline dan tidak pernah dimuat APO. | Hapus crate. |
| D11 | Autostart default lewat `HKCU\...\Run` dengan argumen `--autostart` dan jeda 12 detik (maks 120). | Tanpa admin, mudah dihapus; PLAN mengizinkan Run atau Task Scheduler. | `autostart_delay_s` / ganti ke Task Scheduler. |
| D12 | Penanda inisialisasi yang rusak atau tak terbaca berarti bypass (efek mati). | Tanpa penanda, crash berulang tidak terdeteksi. Fail-open. | Tombol Perbaiki (`--repair`). |
| D13 | Format multikanal (stereo dst.) dilewatkan apa adanya; hanya mono yang diproses. | PLAN: mic mono 48 kHz. Memproses kanal tak dikenal berisiko. | `ffi.rs`. |
| D14 | Sample rate selain 48 kHz ditolak oleh shim (`IsInputFormatSupported`), sehingga efek tidak dimuat. `dsp-core` sendiri mendukung 8-192 kHz (RNNoise hanya 48 kHz). | Format PLAN 48 kHz; format lain tidak diuji. | `MicStudioApo.cpp`. |
| D15 | Pemasang menolak endpoint yang sudah punya efek APO lain (termasuk efek komposit `...,15`), tidak menimpanya. | Menimpa APO vendor bisa merusak audio; aturan "satu endpoint" dan aman. | `install.rs`, bila disetujui. |
| D16 | Pemasang tidak mengambil alih kepemilikan/ACL key registry sistem. Bila Windows menolak tulis, pemasangan gagal dan dibatalkan. | Tidak menurunkan keamanan sistem. | Keputusan pemilik (lihat P6). |
| D17 | Pelepas tidak menghapus preset pengguna dan cadangan; hanya registry, COM, `install.json`, `active.json`, `guard\apo-guard.json`. | Data pengguna tidak hilang; cadangan dibutuhkan untuk pemulihan. | Tambah opsi "hapus semua". |
| D18 | Snapshot `pre-install` dibuat sekali dan tidak pernah ditimpa; pemasangan ulang memakai yang lama. | Yang tertua adalah kondisi asli sistem. | Hapus manual. |
| D19 | `DllRegisterServer` sengaja tidak disediakan; registrasi COM dilakukan oleh aplikasi (dengan snapshot dan rollback). | `regsvr32` melewati snapshot dan aturan satu endpoint. | Tambah fungsi bila dibutuhkan audiodg. |
| D20 | Titik "terakhir baik" ditandai setelah 7 hari tanpa kegagalan sejak konfigurasi berubah. | Cukup lama untuk melihat crash berulang. | `LastGoodPolicy`. |
| D21 | MSRV workspace 1.85; lisensi sementara `UNLICENSED` (tidak ada izin pakai bagi pihak lain). | Default paling tertutup. | Lihat P3. |
| D22 | Semua kode khusus Windows hanya dicek kompilasi (`cargo check/clippy --target x86_64-pc-windows-msvc` di Linux, dan CI windows-latest). Dilabeli BELUM DIUJI DI WINDOWS. | Batas lingkungan cloud. | - |
| D23 | Folder `ProgramData\MicStudio` diamankan oleh setiap perintah admin (`--install`, `--uninstall`, `--restore-last-good`, `--repair`) lewat handle, bukan path: dibuat atomik dengan `CreateDirectoryW` + DACL terlindung; bila sudah ada, dibuka tanpa mengikuti link dan ditolak bila junction atau pemiliknya bukan Administrators/SYSTEM; berkas di dalamnya juga diperiksa; handle ditahan selama perintah berjalan. Izin: SYSTEM/Administrators penuh, Users dan LOCAL SERVICE baca. Penanda inisialisasi dipindah ke subfolder `guard`, satu-satunya tempat LOCAL SERVICE boleh menulis (tanpa membuat subfolder). Pemilik yang diterima hanya Administrators atau SYSTEM; akun admin yang sama tidak diterima, karena proses akun itu tanpa elevasi bisa membuat folder lebih dulu. Folder yang baru dibuat diberi pemilik Administrators. DACL dipasang lebih dulu, baru isi folder diperiksa. Urutan: kunci dulu dengan DACL admin-saja tanpa warisan, periksa isi (pemilik, link, hardlink), baru pasang DACL akhir. Setelah perintah selesai, berkas di folder data dan cadangan diberi pemilik Administrators agar kebijakan non-default "default owner = object creator" tidak membuat perintah berikutnya menolak berkasnya sendiri. Perilaku perambatan izin Windows terhadap entri lama dicatat untuk diuji di L2. Bila folder tidak tepercaya, `--uninstall` tetap membersihkan registry dan COM tanpa menyentuh berkas. Akibatnya `active.json` hanya bisa ditulis proses admin sampai jalur tulis UI dirancang. | Mencegah serangan junction/penanaman berkas di ProgramData terhadap perintah yang berjalan sebagai admin. | `win/secure_dir.rs`; jalur tulis UI diputuskan bersama P1. |
| D24 | Nama DLL dibedakan per profil (`MicStudioApo.dll` rilis, `MicStudioApo-debug.dll` debug), mengikuti CLSID. Aplikasi hanya mendaftarkan DLL dengan profil yang sama; DLL juga menolak dibuat bila profilnya tidak cocok dengan pustaka Rust. | CLSID yang ditulis ke registry selalu cocok dengan DLL-nya. | `paths.rs`, `shim/CMakeLists.txt`. |
| D25 | Pemulihan cadangan (`--restore-last-good`) tidak pernah mengubah registrasi APO; bila berbeda dari snapshot, item itu dilaporkan gagal. Pemasangan setengah jadi diperbaiki oleh `--install`. | Pasang/lepas hanya lewat jalur yang juga mengurus COM dan `install.json`. | `install.rs`. |

## Butuh keputusan pemilik repo

Lihat juga laporan akhir. Ringkas:

- **P1. Kerangka UI** (tray, jendela EQ): WinUI 3 (native, berat di toolchain) vs Slint/egui (Rust, ringan). Rekomendasi: Slint.
- **P2. Model profil Kualitas**: DeepFilterNet vs tetap RNNoise; butuh rekaman asli mic Cloud 3.
- **P3. Lisensi** dan visibilitas repo. Catatan: RNNoise/nnnoiseless BSD-3, aman untuk proprietary maupun open source.
- **P4. Hotkey global** untuk saklar Efek (ada validasi di pengaturan, belum ada implementasi).
- **P5. Autostart**: HKCU Run (default) vs Task Scheduler.
- **P6. Bila Windows menolak tulis FxProperties** tanpa mengubah kepemilikan key: berhenti di Equalizer APO (cadangan PLAN), atau izinkan perubahan ACL terbatas.
