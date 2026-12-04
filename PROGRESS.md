# Progres

Status jujur per gerbang pengujian di `docs/PLAN.md` (bagian Testing). Tiga kategori:

- **Terverifikasi**: dijalankan dan lolos, dengan bukti (nama tes/perintah).
- **Ditulis, belum diuji**: kode ada, belum dijalankan di lingkungan yang dimaksud. Semua kode khusus Windows ada di sini: **belum diuji di Windows**.
- **Belum dikerjakan**.

Terakhir diperbarui: 2026-12-01.

## Gerbang sebelum menyentuh laptop

| Gerbang (PLAN.md) | Status | Bukti / keterangan |
| --- | --- | --- |
| Semua test, fuzz, dan benchmark deadline hijau di cloud dan CI | **Terverifikasi (Lapisan 0)** | `cargo test --workspace` (165 tes) lolos di Linux dan di CI `windows-latest`; `cargo test --workspace --release`; clippy `-D warnings`; `cargo fmt --check`; miri (`cargo +nightly miri test -p dsp-core --no-default-features --lib exchange`); cargo-fuzz `preset_parse` 2,54 jt run, `settings_parse` 1,81 jt, `backup_container` 2,64 jt (dengan segel ulang checksum sehingga parser entri dan validasi isi ikut di-fuzz; versi sebelumnya praktis berhenti di checksum), `snapshot_items` 2,68 jt, tanpa crash; korpus awal `cargo run -p preset --example fuzz_seeds -- fuzz/seeds` dan `cargo run -p backup --example fuzz_seeds -- fuzz/seeds`; `cargo bench -p dsp-core --bench deadline`. CI: job `linux`, `miri`, `fuzz`, `windows` di `.github/workflows/ci.yml`. |
| Harness lolos di runner Windows untuk semua format dan siklus | **Terverifikasi: lolos di runner CI `windows-latest` (run 47128905004, 23/23, mode salin + aktif), host, dan VM (2026-12-03)** | Harness L1 `windows/apo/harness/apo_harness.cpp` (D50) memuat `MicStudioApo.dll` rilis lewat `LoadLibrary` dan `DllGetClassObject`, tanpa registrasi: `MicStudioApoHarness.exe <dll> [--active] [--cycles=N]`. Mode salin di host (23 skenario dalam dua mode; mode salin 12): COM (CLSID lain ditolak, QueryInterface, agregasi, argumen Initialize), `IsInputFormatSupported` tepat daftar D49 (93 format), 27 format identik bit untuk ukuran panggilan 1 sampai 100 ms di tempat dan terpisah, buffer diam tetap diam, Lock/Unlock ganda ditolak, 2.000 siklus (+2.000 pemanasan) tanpa pertumbuhan memori dan `DllCanUnloadNow` S_OK; 100.000 siklus juga mendatar. Mode aktif di VM (ProgramData uji, endpoint palsu): gain +12,00 dB di 27 format dengan kanal disalin dan latensi dilaporkan, konfigurasi hilang/rusak/di luar rentang/efek mati lewat tanpa penguatan, endpoint lain identik bit, NaN/Inf tidak keluar, `active.json` diubah saat stream terbuka diterapkan, 2.000 siklus rantai aktif, penanda kembali 0; mode aktif menolak (exit 2) bila ada tanda pemasangan. Langkah CI "Harness L1" di job `windows` lolos pada push 8b1b5c9. Harness tiruan `crates/harness-stub` (158 skenario C ABI) tetap ada. |
| Installer dan uninstaller lolos uji registry sebelum-sesudah | **Terverifikasi di VM (satu mesin, Windows 11 + Secure Boot, Cloud III)** | `install::tests::install_then_uninstall_restores_registry_exactly`, `failure_mid_install_rolls_back`, `uninstall_without_install_is_noop`, `foreign_effect_is_never_overwritten`, `exactly_one_endpoint` (Linux + Windows CI, platform palsu). Implementasi registry/COM nyata (`windows/app/src/win/platform.rs`): `--install`, `--status`, `--uninstall` berjalan di VM dan APO termuat (lihat Riset Fase 4). Dari snapshot bersih (2026-11-30, build 757bdf1): ekspor `MMDevices\Audio\Capture`, `AudioEngine\AudioProcessingObjects`, dan `Classes\CLSID\{c064b6b4-…}` sesudah `--uninstall` identik byte per byte dengan sebelum `--install`; render hanya berbeda pada `Properties` `{1e94c58f-…},2` yang juga berubah tanpa Mic Studio (`docs/research/fase4/micstudio-apo-vm.md`). Setelah pelepasan, folder `guard` hilang dan suara normal. **Paket pemasang Inno Setup (D52) terbukti di VM 2026-12-04** (`docs/research/fase4/micstudio-apo-vm.md`, "Paket pemasang Inno Setup"): pasang diam dan lewat wizard, pembaruan saat DLL dimuat `audiodg` (setelan gain +12 dipertahankan), pelepasan lewat wizard dan diam, `FxProperties` kedua mic identik, folder Program Files, shortcut, dan entri Apps hilang; cabang gagal pelepas diuji dengan exe palsu (batal bila APO masih terdaftar, lanjut bila sudah dilepas); `paths::tests::installer_script_matches_paths_and_clsid`. Belum: mesin lain, Cloud III fisik tanpa VM, alur UAC normal (wizard diuji lewat Task Scheduler tanpa UAC), paket belum ditandatangani. |
| Soak 8 jam dan uji cabut-colok lolos di lingkungan terisolasi | **Cabut-colok tunggal lolos di VM (2026-12-01), cabut-colok berulang 20 siklus lolos di VM (2026-12-04); sleep/resume (S1) dan cold boot lolos di VM (2026-12-03); soak 8 jam belum** | Cabut-colok berulang (2026-12-04, "Cabut-colok berulang dan CPU audiodg"): 20 siklus nonaktif/aktif perangkat USB Cloud III lewat PnP, saat stream terbuka dan saat diam; endpoint kembali dalam 1 s, gain +12 tetap berlaku (−40,8…−43,2 dBFS), PID `audiodg` tidak berubah, crash 0, `pending` 0. Bukan cabut fisik; cabut fisik dengan stream terbuka diuji di PC utama. Sleep/resume dan cold boot: gain +12 dB dari `user/active.json` tetap berlaku (sebelum tidur 12,1 dB, sesudah resume 11,0 dB, sesudah cold boot 11,6 dB), crash `audiodg` 0, `pending` 0, `FxProperties` identik sesudah pelepasan (`docs/research/fase4/micstudio-apo-vm.md`, bagian sleep/resume). Penerapan ulang gain mic Windows (IAudioEndpointVolume) setelah resume belum ada di aplikasi, jadi tidak diuji.  Cabut-colok lewat VMware saat mic terbuka: audiodg tidak crash, guard `pending` 0, endpoint dan registrasi utuh, APO termuat lagi dan audio normal (`docs/research/fase4/micstudio-apo-vm.md`, "Empat uji singkat"). Temuan terbuka: aliran Cloud III sesekali macet di VM, juga tanpa APO. `win/notify.rs` (IMMNotificationClient) ditulis, belum diuji di Windows. |
| Fail-open, penanda inisialisasi, dan saklar Efek Aktif/Mati sudah ada dan teruji | **Logika terverifikasi; penanda terbukti di audiodg (VM, build debug); saklar terbukti di audiodg (VM, build rilis, 2026-12-01)** | Saklar saat stream berjalan: efek mati −50 dBFS, +12 dB aktif sekitar −40 dBFS, mati lagi −51 dBFS (`mic_hold`, "Empat uji singkat"). Penanda di `audiodg.exe` (2026-12-01, D41, `docs/research/fase4/micstudio-apo-vm.md`): 3 crash nyata lalu bypass tanpa crash dengan audio tetap lewat, 5 stream bersamaan tidak menonaktifkan, `--repair` memulihkan; restart dengan mic terbuka dihitung crash (DECISIONS P8). Fail-open: `ffi::tests::missing_or_bad_config_is_bypass`, harness `konfigurasi rusak: *` (25 kasus), `chain::tests::nan_and_inf_input_never_leak`. Penanda (dihitung per proses `audiodg.exe`, banyak stream bersamaan tidak dianggap crash; D30): `init_guard::tests::*` (7), `ffi::tests::open_uses_dir_and_guard`. Saklar: tes bypass bit-exact di `dsp-core` dan `golden_sweep_bypass_is_identity`, harness "saklar efek + preset berganti". |

## Riset Fase 4 (VM)

`docs/research/fase4/equalizer-apo-vm.md`: APO pihak ketiga (Equalizer APO 1.4.2) memproses mic Cloud III di VM dengan Secure Boot aktif dan tanpa test-signing, lewat SFX `,5`; berlaku di Voice Recorder dan WebRTC (Edge). Administrators cukup `SetValue` pada `FxProperties`; Users juga bisa menulis. Equalizer APO juga mendaftar di `AudioEngine\AudioProcessingObjects`; pemasang Mic Studio kini meniru itu (D29). Discord/Teams/Zoom belum diuji.

**APO Mic Studio sendiri memproses mic Cloud III di VM** (2026-11-30, `docs/research/fase4/micstudio-apo-vm.md`): setelah dua perbaikan shim (agregasi COM, D33; `Initialize` tanpa kelas basis), `apo-trace.log` (D32) menunjukkan `CreateInstance` → `Initialize` (endpoint sama dengan `install.json`) → format float32 mono 48 kHz → `LockForProcess ... rust=aktif`; Audio enhancements tetap di Device Default Effects; `gain_db` -20/+20 di `active.json` terdengar berubah di Voice Recorder (penilaian telinga pemilik repo); `apo-guard.json` ditulis audiodg (`pending` 0, `disabled` false). Edge awalnya tidak terpengaruh (mode RAW melewati SFX); setelah CLSID dipindah tangan ke EFX `,7` dengan daftar mode `{d3993a3f-…},7`, gain berlaku di Edge dan Voice Recorder (D35). Pemasang EFX dari snapshot bersih lolos: registry sesudah pelepasan identik dengan sebelum pemasangan, E4 (beberapa aplikasi, restart Audiosrv) tidak memicu `disabled`, `apo-trace.log` tanpa kegagalan. Edge dengan AGC/NS/AEC browser aktif: gain berlaku dan berubah langsung (setelah stream dibangun ulang dengan restart Audiosrv; stream yang terbuka sebelum pemasangan tidak mendapat efek). Discord (pengaturan default): gain berlaku. Teams dan Zoom tidak diuji atas keputusan pemilik repo (belum terverifikasi).

**Folder pengguna D42 terbukti di VM** (2026-12-01, build rilis, `docs/research/fase4/micstudio-apo-vm.md`, "Folder pengguna D42"):
- SID buruk ditolak sebelum apa pun berubah.
- DACL folder `user` sesuai rancangan.
- Pengguna tanpa admin bisa menulis `active.json`, dan APO menerapkannya saat stream berjalan (+12 dB: −53,5 → −40,8 dBFS; −24 dB: −50,3 → −72,4 dBFS).
- Hardlink dan symlink ke berkas −24 dB diabaikan APO: level tetap sekitar −49 dBFS.
- Pemasangan ulang mengganti link tanpa menyentuh targetnya.
- Serangan pengguna (subfolder, junction, rename, folder data, `install.json`, `guard`, ACL) semuanya ditolak.
- Ganti akun mencabut hak akun lama.
- Pelepasan mengembalikan `FxProperties` identik; crash 0.

Tes Rust: `fsio::tests::nofollow_*`, `write_new_then_rename_*`, `ffi::tests::active_only_from_user_dir_and_never_hardlink`, `install::tests::repair_never_follows_planted_links_in_user_dir`, `user_sid::tests::*`. Belum: memeriksa bahwa akun sedang login, dan aplikasi tray yang menulis berkas ini.

## Lapisan pengujian

| Lapisan | Status |
| --- | --- |
| 0. Offline | Terverifikasi (lihat atas). |
| 1. Harness (DLL di aplikasi uji) | Terverifikasi (D50): CI `windows-latest`, host (mode salin), dan VM (mode salin + aktif), 2026-12-03. |
| 2. Terisolasi | Sebagian di VM: nomor 2 (registry sebelum-sesudah) lolos. Nomor 3 **lolos** dengan headset (2026-12-01, exe 92b8ffc): A (tanpa admin) dan B (DLL hilang) gagal tanpa mengubah registry atau berkas; C (`register_com` ditolak di tengah) rollback berhasil, `FxProperties` identik, `CLSID`, `install.json`, `active.json` hilang; setelah `--uninstall` registry identik dengan awal (tersisa DLL sesuai D37 dan `pre-install.mss` sesuai rancangan). Kegagalan "mic tidak ditemukan" kini tidak meninggalkan apa pun (D40, terbukti di VM). Nomor 6 kasus negatif: lolos setelah D40 (gagal, registry dan berkas identik). Rincian: `docs/research/fase4/micstudio-apo-vm.md`. Nomor 5 **lolos** (2026-12-01, build debug, D41; tes `ffi::tests::debug_crash_trigger_only_regular_file_in_guard`). Nomor 4: sleep/resume (S1) dan cold boot lolos (2026-12-03); soak 8 jam belum. |
| 3. PC utama | Belum. |

## Rincian per komponen

### Terverifikasi (Linux; tes portabel juga lolos di CI windows-latest)

- `dsp-core`: rantai lengkap, biquad RBJ dan stabilitas, smoothing, gate/kompresor/limiter (tanpa overshoot), RNNoise (latensi 480 terukur), FIFO frame, crossfade saklar, NaN/Inf/denormal. Tes unit 44, golden WAV 5, properti/proptest 6, tanpa alokasi 4 (`no_alloc`: termasuk frame pertama dan thread baru, sejak salinan `third_party/nnnoiseless`, D8), kesamaan keluaran salinan dengan `nnnoiseless` 0.5.2 asli (`rnnoise_vendored`). **Salinan ini terbukti berjalan di `audiodg.exe` (VM, 2026-12-03)**: derau latar −42 → sekitar −100 dBFS saat NS hidup, diubah lewat `active.json` saat stream berjalan, crash 0 (`docs/research/fase4/micstudio-apo-vm.md`, bagian D8). Mutu suara bicara belum dinilai.
- `preset`: 9 preset bawaan, parser ketat (duplikat field, field tak dikenal, rentang, ukuran, nama), pustaka preset, pengaturan, `decide_active` fail-open. Tes 27 + fuzz proptest 4 + cargo-fuzz.
- `backup`: kontainer ber-SHA-256, retensi 10, pre-install terkunci, terakhir-baik, pemulihan diverifikasi utuh sebelum menulis (isi tidak sah = tidak ada yang diubah); penulisan berurutan tanpa rollback, kegagalan sebagian dilaporkan dan snapshot "Sebelum pemulihan" dibuat lebih dulu; disk penuh. Tes 8 + 13 + cargo-fuzz.
- `dsp-cli`: proses WAV, evaluasi objektif (`docs/EVAL_SYNTHETIC.txt`).
- `windows/apo` (bagian Rust): C ABI dengan `catch_unwind`, poisoned → salin, null/ukuran liar, multikanal passthrough, CLSID debug ≠ rilis dan sama dengan `shim/clsid.h`, fail-open menyalin tanpa tunda, `install.json` ketat, APO menolak endpoint selain yang tercatat (D27), header C sinkron dengan ABI, `active.json` diterapkan ulang saat stream berjalan (D34). Tes 20.
- `windows/app` (logika portabel): pemasang/pelepas, health check, autostart, parser argumen; pelepas untuk endpoint dicabut, snapshot rusak, dan snapshot tertanam; perbaikan pemasangan setengah jadi; nama DLL per profil; pelepasan darurat registry-saja; folder penanda dibersihkan; EFX `,7` + mode pemrosesan EFX (D35, menggantikan SFX D26), efek pihak lain di semua slot ditolak, nilai mode milik driver tidak disentuh, CLSID kita di endpoint lain (termasuk render) ditemukan dan dihapus; aturan izin DLL APO (D36, `dll_acl::tests`); keputusan salin DLL oleh pemasang (D37, `deploy::tests`); opsi `--restart-audio` (D38, `tests::parses_restart_audio`). Tes 29.
- `harness-stub`: 158 skenario lolos.

### Ditulis, belum diuji di Windows

- `windows/apo/shim/*`: kelas COM APO (IAudioProcessingObject, RT, Configuration, IAudioSystemEffects2), class factory, `.def`, CMake. **`MicStudioApo.dll` terkompilasi dan tertaut di CI windows-latest** (MSVC 19.52, SDK 10.0.26100, `audiobaseprocessingobject.lib`, `audiomediatypecrt.lib`) **dan di laptop Windows pemilik repo** (VS 2022 / MSBuild 17.14, langkah 0.4, setelah memasang komponen Spectre-mitigated libs dan ATL), dan **dimuat serta memproses audio di `audiodg.exe` di VM** (gain terdengar; cabut-colok PnP berulang lolos; belum: soak, cabut fisik berulang, banyak aplikasi, laptop). TODO(windows) ada di kode dengan rujukan dokumentasi.
- `windows/app/src/win/*`: restart layanan audio lewat Service Control Manager (`win/audiosrv.rs`, D38, terbukti di VM, termasuk dengan dependen `AarSvc_47b42` aktif pada 2026-12-01); penyalinan DLL ke Program Files dengan izin aman (`win/deploy.rs`, D37): pemasangan pertama, penimpaan DLL yang tidak dimuat, penolakan mengganti DLL yang dimuat, isi identik dipakai apa adanya, dan pelepasan terbukti di VM; pembacaan ACL DLL untuk D36 (`win/dll_acl.rs`), terbukti di VM lewat `--status`; pemeriksaan baca-saja folder data untuk `--status` (`secure_dir::check_readonly`, kasus normal terbukti di VM); penolakan folder data tanaman (junction, milik non-admin, junction `backups`/`guard`) terbukti di VM tanpa menyentuh target; pengamanan folder data berbasis handle (`secure_dir.rs`: pembuatan atomik dengan DACL, tolak junction/pemilik non-admin termasuk berkas di dalamnya, handle ditahan), registry HKLM/HKCU, registrasi COM, enumerasi MMDevice, `IAudioEndpointVolume`, `IMMNotificationClient`, autostart `HKCU\...\Run`, perintah `--install/--uninstall/--restore-last-good/--repair/--status/--autostart`. Hanya dicek kompilasi dan clippy (target `x86_64-pc-windows-msvc`).

- `windows/ui` (`MicStudioUi.exe`, Slint 1.19, D43): **pratinjau, dijalankan di laptop pemilik repo** (2026-12-01, build debug; tidak mengubah audio, registry, atau berkas). Terlihat di layar: Equalizer (kurva dari `dsp_core::biquad`, titik band, tooltip, kartu band), Noise dan Gate, Cadangan (keadaan kosong), Status dan Perbaikan, Tentang (AboutSlint). Saklar Efek Aktif/Mati, pilihan preset, navigasi, dan titik band merespons klik. Memori sekitar 8,5 MB (private, debug). Logo (`windows/ui/assets/`, sumber SVG, dirender `render_icon.py`) tampil di title bar, taskbar, dan ikon exe (resource `winresource`). **Tersambung ke `user\active.json` (D44, 2026-12-01):** jendela membaca setelan aktif saat dibuka. Saklar efek, preset, profil, dan slider ditulis kembali; slider ditulis setelah jeda 300 ms. Bilah status menampilkan keadaan sambungan.
- Logika baca/tulis portabel `store::tests::*` (6 di Windows; tes tautan tambahan di Unix/CI): folder tidak ada = belum terpasang dan tidak pernah dibuat; bolak-balik semua preset bawaan; nilai liar ditolak dengan berkas lama utuh; berkas rusak dan tautan dibaca seperti APO; penulisan mengganti tautan, bukan targetnya.
- Di laptop (Mic Studio tidak terpasang): status "belum terpasang", efek mati; saklar dan pilihan preset merespons; `ProgramData\MicStudio` tetap tidak ada.
- **Terbukti di VM (2026-12-01, build rilis, `docs/research/fase4/micstudio-apo-vm.md`, "Jendela Mic Studio menulis setelan"):**
  - jendela dijalankan akun tanpa admin dan dikendalikan lewat UI Automation;
  - membuka jendela tidak menulis apa pun;
  - slider gate tertulis sekitar 0,3 s setelah digeser, dengan pemilik berkas akun pengguna;
  - saklar efek mengubah suara lewat APO (gate 0 dB: −56 → −136 dBFS, lalu kembali −56);
  - saat hak dipindah ke akun lain, berkas tidak berubah dan bilah status menampilkan penolakan;
  - setelah hak dikembalikan, perubahan tertulis lagi;
  - pelepasan bersih, crash 0.
- Kontrol buatan sendiri kini punya aksi aksesibel (bisa dipakai pembaca layar).
- **Geser titik EQ dan Reset EQ (2026-12-04):** menekan dalam 14 px dari titik memilih band; seret mendatar mengubah frekuensi (skala log, dibulatkan 3 angka penting), tegak mengubah gain (0,1 dB, dalam rentang grafik ±12 dB dan batas preset); gerakan relatif terhadap posisi tekan. Ditulis 300 ms setelah gerakan terakhir dan langsung saat dilepas (jalur tulis yang sama dengan slider, D44). Judul menjadi "Preset X (edited)." dan daftar preset tidak disorot. Tombol Reset aktif hanya bila EQ berbeda dari preset bawaan asalnya (dikenali dari nama, jadi tetap berlaku setelah jendela dibuka ulang) dan hanya mengembalikan band EQ dan high-pass; gate, noise, dan kompresor tidak disentuh. Tes: `model::tests::drag_moves_frequency_on_log_scale_and_gain_vertically`, `drag_stays_inside_limits` (hasil selalu lolos `Preset::validate`), `nearest_node_within_radius`, `eq_difference_ignores_dynamics`, `controller::tests::dragged_eq_is_written_and_reset_restores_only_eq`. **Dicoba di host** (belum terpasang, pratinjau): titik 3,5 kHz diseret ke 2 kHz +5,5 dB, kartu dan tooltip mengikuti, Reset mengembalikan Voice Boost. **Terbukti di VM terpasang (2026-12-04, "Geser titik EQ dengan Mic Studio terpasang")**: geser menulis `active.json` dalam 1 s, Reset mengembalikan EQ preset tanpa menyentuh gate, dan perubahan sampai ke audio (titik 100 Hz +11,9 dB lawan Reset: −60,2/−60,1 lawan −63,1/−62,9 dBFS, berulang).
- Teks aplikasi berbahasa Inggris (D47, 2026-12-03): jendela, tray, layar, `MicStudio.exe`, pesan galat crate, dan nama preset bawaan. Lolos `cargo test --workspace`, clippy, fmt; jendela dan menu tray dilihat di VM (tangkapan layar).
- **Mic generik (D48, 2026-12-03):** `--install` tanpa `--endpoint` memakai mic default Windows, bukan nama "Cloud III" (`install::tests::exactly_one_endpoint`, `preflight_rejects_without_side_effects`); `--restore-last-good` memakai endpoint di `install.json`. **Terbukti di VM 2026-12-03** (`docs/research/fase4/micstudio-apo-vm.md`, bagian mic generik): tanpa `--endpoint` terpilih mic default Windows (EarPods, lalu mic VMware saat yang lain dinonaktifkan); tanpa mic aktif pemasang menolak tanpa mengubah apa pun. Sebelum D49, mic VMware stereo 44,1 kHz ditolak APO (stream tetap berjalan, crash 0).
- **Semua format mic (D49, 2026-12-03):** `dsp_core::resample` dan `dsp_core::adapt` (tes `resample::tests::*`, `adapt::tests::*`, `no_alloc::format_adapter_does_not_allocate`, harness `format * Hz x2` kini memeriksa salinan mono), `ffi::tests::other_formats_are_processed_or_copied`, health `Issue::FormatUnsupported` (`health::tests::detects_lost_registration_and_guard`, `screens::tests::unsupported_format_is_never_green`). **Terbukti di VM**: APO aktif di mic VMware stereo 44,1 kHz dan EarPods 44,1 kHz (gain +12 dB terukur 12,0 dB rata-rata), Cloud III 48 kHz tanpa regresi, crash 0, `FxProperties` identik sesudah pelepasan. **Terbukti di VM** juga (bagian "Format mic di Windows, NS di 44,1 kHz, dan 96 kHz"): `WinPlatform::capture_format` cocok dengan registry di keempat format yang ada dan mengikuti perubahan format (dicetak `--status`); Cloud III 96 kHz dan 44,1 kHz: APO aktif, gain +12 dB terukur 11,9 dan 11,6 dB, NS menekan derau ruangan dari sekitar −42 ke di bawah −90 dBFS, crash 0. Mic stereo bersinyal (mic VMware tersambung sementara ke mic host): APO aktif `ch=2 rate=44100`, gain +12 dB terukur 12,7 dB rata-rata, NS menekan derau tetap ke sekitar −105 dBFS, crash 0, `FxProperties` identik sesudah pelepasan. Belum diuji di perangkat: 16 kHz (tidak ada mic yang menawarkannya) dan stereo dengan isi kanal berbeda.
- **Headset kedua (Apple EarPods USB-C) di VM, 2026-12-03** (`docs/research/fase4/micstudio-apo-vm.md`, bagian headset kedua): `--install --endpoint` memasang hanya ke EarPods; gain +12 dB berlaku; pelepasan mengembalikan `FxProperties` ketiga mic identik; crash 0. Temuan: nama "Cloud 3" ditanam di kartu perangkat dan layar Status (diperbaiki dan terbukti di VM hari itu juga: nama dari `install.json`, tes `screens::tests::device_card_never_names_a_fixed_headset`, `health::tests::detects_lost_registration_and_guard`); NS di EarPods hanya menurunkan level sekitar 16 dB dan naik-turun (penyebab belum diketahui).
- Temuan uji VM (saat penulisan ditolak, jendela tetap menampilkan pilihan yang belum tersimpan) diperbaiki 2026-12-02: tampilan kembali ke setelan terakhir yang ada di berkas (D44). **Terbukti di VM 2026-12-03**: saat akun ditolak, klik Podcast kembali ke Siaran.
- Tray dan proses aplikasi (D46, 2026-12-02): satu instance per sesi, ikon tray dengan menu (preset, efek, autostart, buka, keluar), jendela dibuat saat dibuka dan dilepas saat ditutup, autostart menunjuk `MicStudioUi.exe --autostart`. **Terbukti di VM 2026-12-03** (`docs/research/fase4/micstudio-apo-vm.md`, bagian tray): instance kedua hanya memunculkan jendela; menu tray mengubah preset, efek, dan nilai Run; ikon kembali setelah Explorer di-restart; jendela ditutup, proses tetap di tray (RAM 42,5 → 37,6 MB); setelah login hanya tray yang muncul (12,8–25,9 MB); Keluar menutup proses tanpa mengubah setelan.
- Layar Status dan Cadangan (D46): hasil health check dan daftar cadangan dibaca di thread latar saat jendela dibuka, tombol Periksa ulang. Teks perbaikan menyebut perintah admin. **Terbukti di VM 2026-12-03**: sehat, headset dinonaktifkan, guard mematikan efek, lalu `--repair`. Layar Cadangan hanya menampilkan `pre-install`, karena `last-good` belum pernah dibuat oleh aplikasi (`BackupStore::mark_last_good` belum dipanggil).

Bagian portabel yang diuji: `model::tests::*` (6), `controller::tests::*` (5), `launch::tests::*`, `screens::tests::*` (7), `store::tests::*`. Bagian Windows (`app`, `tray`) diuji manual di VM (2026-12-03), belum ada tes otomatis.

- **Perbaikan review PR #5 (D45, 2026-12-02), terbukti di VM 2026-12-03** (`docs/research/fase4/micstudio-apo-vm.md`, bagian D45). Lolos `cargo test --workspace`, `clippy -D warnings`, dan `fmt --check`. Tes yang ditambah atau diubah:
  - `ffi::tests::missing_or_bad_config_is_effects_off_but_recoverable`;
  - `ffi::tests::active_json_changes_apply_while_open` (kasus dibuka saat berkas rusak lalu diperbaiki);
  - `install::tests::uninstall_finishes_when_user_dir_cannot_be_removed`;
  - `store::tests::unreadable_for_this_account_is_denied` (Unix/CI).

  Yang terbukti di VM:
  - hardlink tanaman di `user\` tidak mengubah ACL targetnya, baik dengan `--install` ulang maupun `--repair`;
  - `active.json` yang hilang atau rusak mematikan efek, dan perbaikan berlaku tanpa membuka ulang stream, termasuk stream yang dibuka saat berkas rusak;
  - jendela menampilkan "akun ditolak" saat membaca ditolak;
  - `--repair` menolak dan `--uninstall` tidak membuat folder data bila folder itu tidak ada;
  - pelepasan tetap selesai saat `user\` tidak bisa dihapus.

  Temuan kecil: peringatan pelepasan menyebut sebab yang salah (os error 267, bukan berkas sedang dipakai). Diperbaiki 2026-12-03 (`remove_user_entry`, tes `install::tests::locked_user_file_reports_real_cause` di Windows). **Terbukti di VM 2026-12-03**: peringatan menyebut os error 32 (berkas sedang dipakai).

### Belum dikerjakan

- UI: mengubah Q dan tipe band dari kartu, Bandingkan A/B, preset baru, tombol Perbaiki/Pulihkan dengan elevasi (sekarang hanya teks perintah admin, D46), cadangan manual dan ekspor, meter, gain mic (IAudioEndpointVolume), deteksi izin mic per aplikasi. Kerangka sudah diputuskan: Slint (D43).
- Uji L2/L3 yang tersisa (harness L1 selesai dan lolos di CI, D50).
- Nama "MicStudio" di Windows (D51): **terbukti di VM 2026-12-04** (`docs/research/fase4/micstudio-apo-vm.md`, "Nama MicStudio, shortcut, dan preset Flat"): `--install` menyalin `MicStudioUi.exe` ke Program Files dan membuat `MicStudio.lnk`; shortcut membuka salinan Program Files dengan judul "MicStudio"; `--uninstall` menghapus shortcut; registry identik. Sisa Windows Search (salinan lepas `MicStudio*.exe` di folder yang diindeks) dijawab dengan paket pemasang (D52): pengguna hanya mengunduh `MicStudioSetup-<versi>.exe`; di VM hasil teratas "MicStudio" adalah aplikasi MicStudio.
- IPC dari aplikasi ke APO (sementara: APO memantau `active.json`, D34, `ffi::tests::active_json_changes_apply_while_open`; belum diuji di Windows); terapkan ulang gain setelah resume.
- Profil Kualitas dengan model lebih kuat (sekarang fallback ke RNNoise).
- Hotkey global.
- Tuning preset dengan rekaman asli mic Cloud III.

## Benchmark rantai DSP

`cargo bench -p dsp-core --bench deadline`, per frame 10 ms. Kedua tabel hanya mengukur rantai DSP pada satu core, tanpa overhead `audiodg.exe` dan mesin audio Windows.

### Laptop Windows pemilik repo (2026-11-30)

Dijalankan oleh pemilik repo sebagai langkah 0.3 di `NEXT_STEPS_WINDOWS.md` dan hasilnya disalin apa adanya. Pada langkah yang sama, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo run -p harness-stub --release` juga lolos menurut laporan pemilik repo (keluaran lengkap tidak disalin). Model CPU dan status daya (listrik/baterai) tidak dicatat. Build sebelum judul benchmark menampilkan OS, sehingga keluarannya masih bertuliskan "Linux".

| Konfigurasi | Rata-rata | p99 | Maks | Beban rata-rata |
| --- | --- | --- | --- | --- |
| Efek mati (bypass) | 2,0 µs | 3,2 µs | 20,4 µs | 0,020% |
| Rantai default (netral) | 11,7 µs | 14,9 µs | 43,6 µs | 0,117% |
| Rantai penuh tanpa NS | 36,3 µs | 45,5 µs | 177,6 µs | 0,363% |
| Rantai penuh + RNNoise | 83,6 µs | 114,7 µs | 235,6 µs | 0,836% |

Profil Hemat (rantai penuh + RNNoise) memakai rata-rata 0,84% dari tenggat pada satu core. Ini indikasi kuat target PLAN (CPU < 2% di profil Hemat) tercapai, tetapi **belum** membuktikannya: angka final diukur setelah APO berjalan di `audiodg.exe` (Lapisan 2). Di VM (2026-12-04, `docs/research/fase4/micstudio-apo-vm.md`, "Cabut-colok berulang dan CPU audiodg"): rantai penuh Hemat 24,37% lawan efek mati 24,01% satu core, selisih di bawah sebaran antar-run (±2 poin), jadi biaya APO tidak terukur di atas beban audio VM; tanpa Mic Studio (Voice Clarity aktif) 27,70%. Angka final tetap di laptop (Lapisan 3).

### Mesin cloud Linux (RELATIF, 4 core)

| Konfigurasi | Rata-rata | p99 | Maks | Beban rata-rata |
| --- | --- | --- | --- | --- |
| Efek mati (bypass) | 4,1 µs | 8,0 µs | 218,9 µs | 0,041% |
| Rantai default (netral) | 14,8 µs | 29,0 µs | 69,4 µs | 0,148% |
| Rantai penuh tanpa NS | 41,9 µs | 59,5 µs | 134,3 µs | 0,419% |
| Rantai penuh + RNNoise | 135,8 µs | 220,6 µs | 2634,5 µs | 1,358% |

Nilai maksimum bervariasi antar-run (run lain: 762 µs untuk RNNoise) karena mesin cloud dibagi; tetap jauh di bawah tenggat 10 ms.

## Evaluasi objektif (sinyal sintetis, bukan penilaian telinga)

Dari `docs/EVAL_SYNTHETIC.txt` (`scripts/eval_all.sh`): latensi 1007 sampel = 21,0 ms (target < 30 ms); efek mati identik bit-per-bit; puncak -1 dBFS masuk → -1,00 dBFS keluar; THD 1 kHz -12 dBFS Voice Boost 0,015%; reduksi noise jeda dengan RNNoise 100% sekitar 16-19 dB; Ruangan Berisik 23,3 dB. Catatan: gate -50 dB pada Voice Boost hampir tidak menutup untuk noise -50 dBFS (reduksi 1,0 dB) — perlu tuning dengan rekaman asli.
