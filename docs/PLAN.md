# Rencana Aplikasi Mic Studio untuk Windows

Nov 29, 2026 · @IkanAsin

Mic Studio adalah aplikasi tray ringan untuk mic apa pun di Windows (awalnya dikembangkan dan diuji dengan HyperX Cloud 3 USB; sejak D48 generik) yang menambah EQ, gate, dan noise suppression lewat APO buatan sendiri, dengan prioritas aman, hasil bagus, dan hemat daya.

## Tujuan

Membuat aplikasi Windows untuk mic apa pun (headset USB, mic USB, mic bawaan; HyperX Cloud 3 sebagai perangkat uji utama) yang punya EQ dengan preset (seperti G Hub), gate dan atur sensitivitas, dan noise suppression, hasilnya langsung terpakai di Discord, Teams, Zoom, dan browser tanpa memilih mic virtual.

**Prioritas, berurutan:** aman, hasil suara bagus, hemat CPU/RAM/daya. Waktu pengembangan bukan kendala.

**Target terukur**

| Aspek | Target |
| --- | --- |
| CPU saat mic dipakai (profil Hemat) | di bawah 2% |
| CPU saat mic tidak dipakai | 0% (tanpa wakeup) |
| RAM aplikasi pengendali (tray, jendela tertutup) | di bawah 10 MB |
| Latensi tambahan | di bawah 30 ms |
| Stabilitas | 8 jam tanpa crash dan tanpa kebocoran memori |
| Efek aktif sejak Windows menyala | ya, tanpa aplikasi pengendali berjalan |

**Di luar cakupan (untuk saat ini):** Bluetooth, noise suppression untuk speaker/output, mixer multi-aplikasi, dan versi macOS/Linux.

**Keputusan kunci:** pemrosesan berjalan sebagai APO (Audio Processing Object) di engine audio Windows, bukan virtual cable. Equalizer APO dipakai sebagai batu loncatan dan cadangan, bukan tujuan akhir.

## Arsitektur

Pemrosesan berjalan sebagai APO di engine audio Windows, bukan virtual cable. Discord, Teams, dan browser tetap memakai mic yang sama seperti biasa, dan efeknya aktif sejak Windows menyala.

&#91;embedded content: arsitektur · mic, engine audio, APO, pengendali\]

Preset terakhir dibaca APO langsung dari file saat mulai. Perubahan langsung dari aplikasi pengendali dikirim lewat shared memory atau named pipe dengan ACL ketat.

**Komponen**

- `dsp-core` (Rust): chain DSP tanpa alokasi memori, dipakai sama di app uji, harness, dan APO.
- APO: shim C++ tipis untuk COM ditambah `dsp-core`, terpasang di endpoint mic sebagai efek endpoint (EFX, `,7`, dengan daftar mode pemrosesan EFX berisi mode Default), fail-open. Riset Fase 4 di VM membuktikan EFX dimuat di Cloud III tanpa test-signing dan berlaku juga untuk aplikasi yang membuka mic dalam mode RAW (Edge), yang melewati SFX (DECISIONS D35).
- Aplikasi pengendali: tray dan UI native ringan; preset, grafik EQ, gate, gain lewat `IAudioEndpointVolume`, saklar Efek Aktif/Mati dan tombol Perbaiki, health check saat start.
- File preset di `ProgramData`: sumber kebenaran saat boot.
- Jalur cadangan: Equalizer APO (EQ via konfigurasi) atau virtual cable.

## Mockup desain

Empat layar aplikasi pengendali sudah dibuat sebagai mockup: [Mockup Mic Studio](https://claude.ai/artifact/HtWoJQpRv1SjxjoY9v1nTk). Semua angka di dalamnya hanya contoh.

| Layar | Isi |
| --- | --- |
| Equalizer | Grafik kurva EQ dengan node yang bisa digeser, kartu band, daftar 9 preset yang bisa digulir, Bandingkan A/B, Reset, saklar Efek Aktif/Mati |
| Noise dan Gate | Gain mic, ambang gate (sensitivitas), kekuatan noise suppression, kompresor, profil Hemat atau Kualitas, meter masuk dan keluar |
| Cadangan | Daftar snapshot (waktu, alasan, status), tombol Pulihkan, Cadangkan sekarang, Ekspor, saklar cadangan otomatis, penanda terakhir baik |
| Tray dan Status | Menu tray (preset, saklar Efek Aktif/Mati, autostart), pemeriksaan saat start, banner Perbaiki, tombol darurat |

**Prinsip desain**

- Ringan: aplikasi hidup di tray, jendela dibuat hanya saat dibuka, grafik dan meter hanya bergerak saat jendela terlihat.
- Sensitivitas jelas: slider gate memberi peringatan bahwa ambang terlalu tinggi membuat mic terasa mati, dan saklar Efek Aktif/Mati selalu terlihat di kanan atas.
- Aman: layar Status dan Perbaikan menampilkan health check, tombol Perbaiki, Matikan efek sekarang, Reset device, dan Copot APO.
- Efek mati terbaca jelas: saklar berupa ikon power yang berwarna teal saat aktif dan abu-abu saat mati, dengan label dan keterangan bahwa suara asli yang dikirim. Kontrol EQ, gate, noise suppression, dan kompresor diredupkan tetapi tetap bisa diubah; gain dan meter level tetap aktif.
- Tema gelap mengikuti Windows 11, kontras teks minimal 4,5:1, dan kontrol memakai elemen standar (tombol, slider, switch) agar bisa dipakai dengan keyboard.

## Preset EQ bawaan

Mic Studio membawa preset buatan sendiri dengan tujuan serupa preset bawaan G Hub; nilai G Hub tidak disalin. Menurut [panduan Blue VO!CE](https://www.logitechg.com/en-ph/software/guides/blue-voice), G Hub menyediakan preset bawaan dan preset komunitas lewat tombol Browse, jadi Mic Studio juga mendukung impor dan ekspor preset.

| Preset | Tujuan | Titik awal EQ | Dinamika |
| --- | --- | --- | --- |
| Flat | Tanpa perubahan, untuk membandingkan | Semua band nol | Gate dan kompresor mati |
| Voice Boost | Suara lebih hadir di Discord dan Teams | HP 80 Hz, -3 dB di 300 Hz (Q 1,2), +2,5 dB di 3,5 kHz (Q 1,0), shelf +1,5 dB di 10 kHz | Gate sedang, kompresor ringan |
| Siaran | Suara penyiar yang hangat dan penuh | HP 80 Hz, shelf +2 dB di 120 Hz, -2 dB di 300 Hz, +2 dB di 4 kHz | Kompresor sedang |
| Podcast | Nyaman didengar lama, desis dikurangi | HP 70 Hz, -2,5 dB di 250 Hz, +1,5 dB di 3 kHz, -2 dB di 7 kHz | Kompresor sedang, de-esser ringan |
| Gaming/Discord | Jelas di antara suara game | HP 100 Hz, -2 dB di 350 Hz, +3 dB di 3 kHz | Gate sedang, kompresor ringan |
| Ruangan Berisik | Meredam kipas, AC, dan keyboard | HP 120 Hz, -3 dB di 300 Hz, +2 dB di 2,5 kHz | Gate ketat, noise suppression penuh |
| Warm | Lembut dan tidak tajam | HP 70 Hz, shelf +2 dB di 200 Hz, -1,5 dB di 4 kHz, shelf -2 dB di 9 kHz | Kompresor ringan |
| Jernih | Artikulasi tajam untuk suara yang teredam | HP 90 Hz, -2 dB di 300 Hz, +3 dB di 5 kHz, shelf +2 dB di 10 kHz | Kompresor sedang |
| Radio/Telepon | Efek suara radio | HP 300 Hz, LP 3,4 kHz | Kompresor kuat |

Angka di tabel hanyalah titik awal untuk disetel dengan telinga dan beberapa mic (Cloud 3 dan mic lain) di Fase 1, bukan nilai terukur.

**Sistem preset**

- Preset bawaan tidak bisa diubah; bisa diduplikasi menjadi preset pengguna, dan bisa dikembalikan ke aslinya.
- Preset pengguna: simpan, ganti nama, duplikat, hapus, dan Bandingkan A/B.
- Impor dan ekspor satu file kecil per preset, berformat versi. Saat impor, isinya divalidasi parser yang sama dengan APO (sudah di-fuzz) dan semua nilai dibatasi rentangnya. File preset tidak pernah mengeksekusi apa pun.
- Daftar preset di UI bisa di-scroll dan dikelompokkan, supaya tetap rapi saat jumlahnya bertambah.
- Blok tambahan seperti de-esser dan de-popper yang ada di rantai filter G Hub bisa menyusul setelah chain inti stabil.

## Tahapan

Pekerjaan berjalan bertahap. Kode baru masuk ke lapisan yang lebih dekat ke Windows hanya setelah lolos gerbang di lapisan sebelumnya. Estimasi untuk kerja paruh waktu; waktu bukan kendala.

| Fase | Isi | Estimasi | Gerbang keputusan |
| --- | --- | --- | --- |
| 0 | `dsp-core` (Rust) dan app konsol: mic atau WAV, chain DSP, speaker. Ukur CPU per frame 10 ms. | 2 minggu | Chain berjalan, CPU terukur |
| 1 | Tuning kualitas: gate, EQ, kompresor, RNNoise, preset awal. Prototipe Python dan sampel rekaman mic untuk didengarkan. | 2-3 minggu | Kualitas suara disetujui |
| 2 | Validasi Equalizer APO di Cloud 3 (uji reboot, Voice Focus, Discord/Teams) dan pengendali penulis konfigurasi. | 2 minggu | Stabil di Windows 11 |
| 3 | Aplikasi pengendali: tray, jendela EQ, preset, autostart, health check, saklar Efek Aktif/Mati dan tombol Perbaiki, cadangan otomatis dan pemulihan. | 2 minggu | Dipakai harian |
| 4 | Riset APO: build SYSVAD SwapAPO, coba di Cloud 3, posisi EFX, persyaratan penandatanganan, interaksi dengan Voice Focus. | 2 minggu | **Berhenti** jika butuh test-signing atau menurunkan keamanan |
| 5 | APO sendiri: porting `dsp-core`, baca preset dari file saat init, IPC aman, mode bypass, penanda inisialisasi, installer dan uninstaller yang memulihkan registry dari snapshot. | 4-6 minggu | Lolos uji crash, fuzz, dan stres |
| 6 | Uji ketahanan: 8 jam, cold boot, sleep/resume, update Windows, Discord/Teams/Zoom/browser. Pemasangan pertama dalam mode bypass. | 2 minggu | Layak dipakai harian |

**Cadangan** jika Fase 4 gagal: tetap di Equalizer APO (EQ dan gain via konfigurasi, gate dan noise suppression via plugin VST2), atau virtual cable (stabil, tapi aplikasi harus berjalan dan mic dipilih per aplikasi).

Total sekitar 4-5 bulan paruh waktu. Setelah Fase 3, aplikasi sudah bisa dipakai harian, jadi Fase 4-6 bisa dikerjakan tanpa terburu-buru.

## Testing

Tujuan pengujian: risiko kecil di laptop. Cloud dan CI menutup bug kode dan input; risiko integrasi dengan Windows 11 dan perangkat mic hanya bisa ditutup di Windows asli, dengan mitigasi.

| Lapisan | Yang diuji | Di mana | Risiko ke PC |
| --- | --- | --- | --- |
| 0. Offline | Unit test `dsp-core`, WAV acuan, fuzz parser (preset, impor, cadangan), uji NaN/batas, cek alokasi memori, benchmark kasus terburuk 10 ms, `miri` | Cloud, CI | Nol |
| 1. Harness | DLL APO dimuat di aplikasi uji (tanpa registrasi): format audio, ukuran buffer, ribuan siklus mulai/berhenti, konfigurasi rusak | Runner Windows (GitHub Actions) | Nol |
| 2. Terisolasi | Registrasi APO sungguhan, installer/uninstaller (registry sebelum-sesudah identik), soak 8 jam, cabut-colok USB, sleep/resume, uji pemulihan dari cadangan | VHDX native boot atau VM dengan snapshot | Terisolasi |
| 3. PC utama | Verifikasi akhir dengan mic Cloud 3 dan setidaknya satu mic lain | Laptop | Rendah, dengan cadangan |

**Gerbang sebelum menyentuh laptop**

- [ ] Semua test, fuzz, dan benchmark deadline hijau di cloud dan CI
- [ ] Harness lolos di runner Windows untuk semua format dan siklus
- [ ] Installer dan uninstaller lolos uji registry sebelum-sesudah
- [ ] Soak 8 jam dan uji cabut-colok lolos di lingkungan terisolasi
- [ ] Fail-open, penanda inisialisasi, dan saklar Efek Aktif/Mati sudah ada dan teruji

**Pemasangan pertama di laptop**

1. Buat System Restore point dan ekspor registry endpoint capture.
2. Pasang dalam **mode bypass**: APO termuat, suara lewat tanpa diubah.
3. Pakai normal beberapa hari, pantau Event Viewer untuk crash `audiodg.exe`.
4. Aktifkan blok satu per satu: EQ, lalu gate, lalu noise suppression.
5. Pasang hanya ke mic yang dipilih pengguna: mic default Windows atau pilihan pengguna saat pertama (D48), lalu mic lain satu per satu (D62).

**Batas cloud:** Lingkungan Claude Code cloud adalah Linux. Lapisan 0 dan tuning suara (kirim sampel rekaman, terima WAV hasil proses) bisa di sana; Lapisan 1 butuh runner Windows; Lapisan 2 dan 3 butuh Windows asli. Benchmark CPU di cloud hanya relatif, angka final diukur di laptop.

## Cadangan otomatis

Aplikasi mencadangkan sendiri file yang rentan rusak, supaya pengguna tidak perlu melakukannya manual dan bisa memulihkan dengan satu klik. Audio tidak pernah dicadangkan.

| Yang dicadangkan | Kenapa rentan | Kapan |
| --- | --- | --- |
| Registrasi APO di endpoint mic yang dipilih (registry) | Update driver atau Windows bisa menghapus atau merusaknya; paling kritis | Sebelum pemasangan, update, dan tombol Perbaiki |
| File preset aktif dan daftar preset (`ProgramData`) | Satu file rusak membuat APO jatuh ke bypass | Setiap preset berubah (snapshot ringan) |
| Pengaturan aplikasi (autostart, profil Hemat/Kualitas, hotkey) | Sering berubah | Saat berubah |
| Salinan DLL APO versi terakhir yang stabil | Agar Perbaiki bisa memasang ulang tanpa internet | Saat versi baru dinyatakan stabil |
| Nilai gain mic terakhir | Aplikasi call suka mengubahnya | Saat diterapkan |

**Cara kerja**

- **Terakhir baik (last-known-good):** konfigurasi yang berjalan beberapa jam tanpa crash `audiodg.exe` ditandai baik. Jika APO gagal naik atau crash berulang, ia memakai konfigurasi itu dan aplikasi menawarkan Pulihkan.
- **Retensi:** sekitar 10 snapshot terakhir, ditambah titik terakhir baik dan snapshot sebelum pemasangan; dua yang terakhir tidak dihapus otomatis.
- **Lokasi:** lokal di `ProgramData\MicStudio\backups`, dengan opsi ekspor manual ke folder pilihan. Tanpa cloud dan tanpa telemetri.
- **System Restore:** aplikasi bisa membuat titik pemulihan sebelum pemasangan atau perbaikan. Windows membatasi frekuensinya dan perlindungan sistem bisa nonaktif di sebagian PC, jadi aplikasi memeriksanya dan memberi peringatan, tidak mengandalkannya.

**Pemulihan**

- Layar Cadangan: daftar snapshot dengan waktu dan alasan (misalnya Sebelum pemasangan, Preset diubah, Terakhir baik), tombol Pulihkan, Cadangkan sekarang, Ekspor.
- Tetap bisa dipakai saat aplikasi rusak: pintasan Start Menu "Mic Studio Pemulihan" (atau `MicStudio.exe --restore-last-good`), dan uninstaller yang mengembalikan registry dari snapshot sebelum pemasangan.

**Keamanan cadangan**

- Penulisan atomik (file sementara lalu rename), checksum SHA-256, nomor versi format.
- Saat pemulihan, isi divalidasi parser yang sama dan sudah di-fuzz. Pemulihan hanya mengembalikan data dan tidak pernah mengeksekusi apa pun dari cadangan.
- Hak tulis folder cadangan dibatasi seperti file preset.

**Batasan**

- Memulihkan registry endpoint butuh hak admin, dan di Windows 11 sebagian key audio dilindungi. Apakah bisa ditulis langsung atau perlu cara lain dipastikan di Fase 4 dan diuji di lingkungan terisolasi.
- Cadangan tidak menggantikan System Restore: ia melindungi file Mic Studio, bukan seluruh sistem. Jika disk rusak atau Windows diinstal ulang, hanya ekspor manual yang membantu.

## Risiko dan pemulihan

APO berjalan di user-mode, jadi BSOD praktis tidak ikut dalam jalur ini; dampak terburuknya audio mati sementara yang bisa dipulihkan. Skala 1 (rendah) sampai 10 (tinggi), penilaian subjektif yang akan diperbarui setelah Fase 4.

| Jalur | BSOD | Audio putus atau mic senyap | Keseluruhan |
| --- | --- | --- | --- |
| Aplikasi pengendali | 1 | 1 | 1 |
| Equalizer APO di mic | 1 | 4 | 3-4 |
| APO sendiri, saat pengembangan | 2 | 5 | 4-5 |
| APO sendiri, setelah gerbang dan mode bypass | 1 | 3 | 2-3 |
| VB-Cable | 2 | 3 | 3 |
| Driver kernel sendiri (tidak dipakai) | 8 | 7 | 8 |

**Jika audio mati, langkah pemulihan (dari paling cepat)**

1. Cek hal sepele: device default, mute, gate atau gain terlalu tinggi, cabut-colok USB.
2. Restart layanan audio: `Restart-Service audiosrv -Force` (PowerShell Administrator).
3. Matikan efek: saklar Efek Aktif/Mati di aplikasi, atau hapus APO dari device; restart layanan audio lagi.
4. Uninstall entri mic di Device Manager, lalu cabut dan colok USB.
5. Impor cadangan registry endpoint, atau System Restore.
6. Jika audio crash sejak boot: Safe Mode atau Windows Recovery, lalu uninstall APO atau restore.

Penyebab dicari di Event Viewer (Application, faulting application `audiodg.exe`) dan Reliability Monitor.

## Poin penting pengembangan

**Aman**

- Jalur proses audio tanpa alokasi memori, tanpa lock, tanpa logging file; panic tidak boleh melewati batas FFI (`catch_unwind`).
- **Fail-open:** konfigurasi hilang atau rusak berarti bypass. Penanda inisialisasi menonaktifkan APO sendiri jika gagal naik atau crash berulang.
- DLL APO dimuat proses sistem berhak tinggi: preset di `ProgramData` dengan hak tulis terbatas, parser sederhana, semua nilai dibatasi rentangnya, tanpa memuat plugin VST ke dalam APO.
- Jangan aktifkan test-signing atau menurunkan Secure Boot di PC harian. Jika pemuatan APO membutuhkannya, jalur itu ditolak.
- Audio tidak pernah ditulis ke disk atau dikirim ke jaringan; tanpa telemetri. File yang rentan rusak dicadangkan otomatis (lihat Cadangan otomatis).
- Tulis dan uji uninstaller sebelum installer. CLSID berbeda untuk build debug dan rilis. Pasang hanya ke mic yang dipilih pengguna (D62).

**Hasil bagus**

- Penekan noise modular: RNNoise (profil Hemat) dan model lebih kuat seperti DeepFilterNet (profil Kualitas), dibenchmark dulu di Cloud 3 dan mic lain.
- Chain: Gain, high-pass, noise suppression, gate, EQ, kompresor, limiter. Noise dibuang sebelum EQ dan kompresor.
- Gain hardware lewat `IAudioEndpointVolume`; gate dan gain tambahan di software supaya konsisten walau firmware membatasi rentang gain.
- Matikan noise suppression/AGC di Discord dan Teams agar suara tidak diproses dua kali.

**Hemat daya**

- APO hanya bekerja saat ada aplikasi yang membuka mic. Aplikasi pengendali tanpa timer atau polling saat idle; menunggu event (device dicolok, resume, ganti preset).
- Grafik EQ dan meter hanya aktif saat jendela terlihat. UI native ringan (bukan Electron/WebView).

**Startup dan ketahanan**

- APO mandiri saat boot: membaca preset terakhir dari file sendiri, tidak bergantung pada aplikasi pengendali.
- Pengendali autostart lewat `HKCU\...\Run` atau Task Scheduler dengan jeda 10-15 detik, mulai tersembunyi di tray. Tanpa Windows Service.
- Terapkan ulang gain saat device muncul (`IMMNotificationClient`) dan setelah resume dari sleep.
- Health check saat start: deteksi registrasi APO yang hilang (misalnya setelah update driver), beri peringatan dan tombol Perbaiki.

**Hal yang belum pasti (diverifikasi di Fase 4)**

- Apakah APO di posisi EFX berlaku di Discord, Teams, dan Zoom seperti di Edge, dan bagaimana AGC aplikasi tersebut berinteraksi dengan gain Mic Studio. Edge (mode RAW, tanpa AGC browser) dan Voice Recorder sudah terbukti di VM.
- Persyaratan penandatanganan DLL APO untuk pemakaian pribadi, dan apakah registry endpoint bisa dipulihkan dari cadangan tanpa menurunkan keamanan.
- Interaksi dengan Voice Focus Windows 11 dan perilaku setelah update besar Windows.
- Apakah parameter plugin VST di Equalizer APO bisa diatur dari luar (disimpan sebagai data biner di editornya).
