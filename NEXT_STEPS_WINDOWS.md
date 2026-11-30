# Langkah berikutnya di Windows

Langkah berurutan yang harus dilakukan sendiri di Windows, karena cloud (Linux) tidak bisa menguji COM/APO, registry, perangkat audio, installer, dan UI. **Jangan lompat lapisan**: lanjut ke langkah berikut hanya bila langkah sebelumnya lolos. Semua kode Windows saat ini **belum diuji di Windows**.

## 0. Persiapan (laptop, tanpa menyentuh audio)

1. Pasang Rust x64 (`rustup`, toolchain `stable-x86_64-pc-windows-msvc`).
2. Pasang Visual Studio 2022 Build Tools: workload "Desktop development with C++", Windows 11 SDK, CMake. Di tab **Individual components**, pasang juga **"MSVC v143 - VS 2022 C++ x64/x86 Spectre-mitigated libs (Latest)"**. Komponen ini wajib karena DLL dibangun dengan `/Qspectre`; tanpa komponen ini build berhenti dengan `error MSB8040`. Flag `/Qspectre` sengaja tidak dilepas, karena DLL berjalan di `audiodg.exe`, proses sistem. Pasang juga **"C++ ATL for latest v143 build tools (x86 & x64)"** dan **"C++ ATL for latest v143 build tools with Spectre Mitigations (x86 & x64)"**. Kode shim tidak memakai ATL, tetapi `audiobaseprocessingobject.lib` dari Windows SDK meminta `atls.lib`; tanpa komponen ini link berhenti dengan `LNK1104: cannot open file 'atls.lib'`.
3. Clone repo, lalu jalankan:
   ```
   cargo test --workspace
   cargo clippy --workspace --all-targets -- -D warnings
   cargo run -p harness-stub --release
   cargo bench -p dsp-core --bench deadline
   ```
   Catat angka benchmark di `PROGRESS.md` sebagai angka **laptop** (target PLAN: CPU < 2% di profil Hemat).
4. Build DLL:
   ```
   cargo build --release -p micstudio-apo
   cmake -S windows/apo/shim -B build/shim -A x64
   cmake --build build/shim --config Release
   ```
   DLL ini sudah terbukti bisa dibangun di CI windows-latest. CLSID dan nama DLL mengikuti `RUST_PROFILE` (default `release`: `MicStudioApo.dll`; `debug`: `MicStudioApo-debug.dll`). `MicStudio.exe` hanya mau mendaftarkan DLL dengan profil yang sama dengan dirinya (kalau tidak: "DLL APO tidak ada"), dan DLL menolak dibuat bila profilnya tidak cocok dengan pustaka Rust yang ditautkan. Letakkan `MicStudio.exe` dan DLL di folder yang sama (mis. Desktop) lalu jalankan `--install` dari PowerShell **admin**: DLL disalin otomatis ke `C:\Program Files\MicStudio\` dengan izin aman (D37, terbukti di VM: folder `SYSTEM/Administrators (F)`, `Users (RX)`, pemilik Administrators). Jangan menambah izin Users pada folder itu (D36: `--install` menolak DLL yang bisa ditulis non-admin). Bila izin atau pemilik terlanjur salah: `icacls "C:\Program Files\MicStudio" /setowner *S-1-5-32-544 /T` lalu `icacls "C:\Program Files\MicStudio" /reset /T`; cek dengan `--status` (`Izin DLL: aman`). Sisa TODO di `windows/apo/shim/MicStudioApo.cpp`: `CreateAudioMediaType`, `GetEffectsList`. Agregasi COM sudah didukung (D33). Rujukan: contoh resmi SwapAPO di Windows-driver-samples (`audio/sysvad/APO`).

## 1. Fase 4: riset APO (lingkungan terisolasi, bukan laptop harian)

Gunakan VM atau VHDX native boot dengan snapshot.

Hasil sejauh ini ada di `docs/research/fase4/equalizer-apo-vm.md`. VM: VMware Workstation Pro, UEFI + Secure Boot + vTPM, Cloud III lewat USB passthrough.

1. ~~Pasang APO pembanding tanpa test-signing~~ **Selesai**: Equalizer APO 1.4.2 dipakai sebagai pengganti SwapAPO (SwapAPO dipasang lewat driver sysvad yang butuh test-signing). APO pihak ketiga memproses mic Cloud III dengan Secure Boot aktif.
2. Efek berlaku di aplikasi: **Edge terbukti dengan EFX** (Edge memakai mode RAW, yang melewati SFX; D35), juga dengan AGC/NS/AEC browser aktif. Discord terbukti (pengaturan default). Teams dan Zoom tidak diuji atas keputusan pemilik repo (2026-11-30).
   Temuan: stream yang sudah terbuka sebelum `--install` tidak mendapat efek sampai stream dibangun ulang (restart Audiosrv atau aplikasi membuka ulang mic). Pemasang kini punya opsi `--restart-audio` untuk `--install`/`--uninstall` (D38, terbukti di VM); tanpa opsi itu dicetak petunjuk. UI nanti meminta persetujuan pengguna sebelum restart dan memperingatkan bahwa aplikasi yang sedang merekam (mis. Voice Recorder) terputus dan perlu dilanjutkan manual.
3. ~~Nilai registry dan izin~~ **Selesai**: EFX `,7` + mode pemrosesan EFX `{d3993a3f-…},7` (D35; tanpa nilai mode EFX diabaikan); Administrators cukup `SetValue` (`reg.exe add` ditolak karena meminta hak lebih luas); Users juga bisa menulis (D27). Pemasang/pelepas EFX lolos dari snapshot bersih (langkah 7).
4. **Sebagian selesai** (`docs/research/fase4/micstudio-apo-vm.md`): ACL folder data, `guard`, `backups`, dan pemilik berkas sesuai rancangan; uji LOCAL SERVICE lolos; folder DLL yang disiapkan manual terlalu longgar, kini ditolak pemasang (D36, terbukti di VM lewat `--status`). Uji tulis sebagai LOCAL SERVICE dan pengguna standar lolos 12/12 setelah izin Program Files diperbaiki. Uji serangan folder data yang ditanam pengguna biasa (junction folder data, folder milik non-admin, junction `backups`/`guard`) lolos: `--install` menolak dan target tidak tersentuh. `--status` dengan `check_readonly` lolos untuk pemasangan normal. Kebijakan "default owner = object creator" tidak bisa direproduksi: opsinya tidak ada di `secpol.msc` build Windows 11 VM, dan `nodefaultadminowner = 1` tidak mengubah pemilik berkas (perlu diuji ulang hanya bila ditemukan build yang masih memakainya). Nomor 4 selesai sejauh yang bisa diuji. Pastikan registrasi `AudioEngine\AudioProcessingObjects\{CLSID}` yang dibutuhkan, dan periksa ACL yang dipasang `win/secure_dir.rs` pada `ProgramData\MicStudio` (APO = LOCAL SERVICE: baca saja, kecuali subfolder `guard`): APO harus bisa menulis penanda, pengguna biasa tidak bisa menulis apa pun di sana. Periksa juga bahwa token audiodg.exe memuat SID LOCAL SERVICE, bahwa pemilik berkas yang ditulis admin menjadi grup Administrators (juga dengan kebijakan "Object creator"), dan bahwa hardlink/junction yang ditanam di folder lemah ditolak tanpa mengubah ACL target.
5. **Sebagian selesai** (`docs/research/fase4/micstudio-apo-vm.md`, bagian Voice Clarity): efek bawaan di VM adalah Voice Clarity; Windows menggantinya dengan Device Default Effects saat Mic Studio terpasang (tidak berjalan bersamaan), dan pelepasan mengembalikan Voice Clarity. Mic diam setelah pemasangan terjadi sekali dan tidak terulang (dua percobaan, termasuk dari snapshot clean); pantau di soak test Lapisan 2. Masih: teks UI yang menjelaskan bahwa Mic Studio menggantikan Voice Clarity. Cek interaksi dengan efek suara bawaan Windows 11. Di VM, endpoint Cloud III sudah punya `VocaEffectPack` ("Reduces background noise … using AI", kemungkinan Voice Clarity). Pastikan apakah efek itu aktif bersamaan dengan Mic Studio dan bagaimana mematikannya per perangkat.
6. ~~Registrasi `AudioEngine\AudioProcessingObjects`~~ **Selesai**: Equalizer APO menulis entri di sana untuk CLSID-nya; pemasang Mic Studio kini juga menulisnya (D29, belum diuji di Windows).
7. Lalu pasang Mic Studio sendiri di VM (dari snapshot bersih): `--uninstall` (harus no-op), `--install`, `--status`, uji `Preamp`-setara lewat `active.json`, `--uninstall`, dan bandingkan ekspor registry sebelum-sesudah.
   **Selesai** (2026-11-30, `docs/research/fase4/micstudio-apo-vm.md`): dari snapshot bersih dengan pemasang EFX, `gain_db` terdengar di Voice Recorder dan Edge (WebRTC, AGC mati), E4 lolos (`disabled` false), dan ekspor registry capture, AudioProcessingObjects, dan CLSID sesudah pelepasan **identik byte per byte** dengan sebelum pemasangan. Setelah pelepasan, Voice Recorder normal dan folder `guard` hilang.

## 2. Lapisan 1: harness di Windows

1. Tulis aplikasi uji yang memuat `MicStudioApo.dll` langsung (tanpa registrasi), memanggil `DllGetClassObject`, lalu menjalankan siklus `Initialize/IsInputFormatSupported/LockForProcess/APOProcess/UnlockForProcess` untuk semua format dan ukuran buffer, ribuan kali, termasuk konfigurasi rusak. Skenario di `crates/harness-stub` menjadi acuan.
2. Tambahkan ke CI `windows-latest`. Gerbang: "Harness lolos di runner Windows untuk semua format dan siklus".

## 3. Lapisan 2: terisolasi (VM/VHDX dengan snapshot)

1. Ekspor dulu key `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture` (cadangan manual).
2. `MicStudio.exe --uninstall` pada sistem bersih (harus no-op), lalu `--install`, `--status`, `--uninstall`. Bandingkan ekspor registry sebelum dan sesudah: **harus identik**. Gerbang: "Installer dan uninstaller lolos uji registry sebelum-sesudah". **Lolos di VM** (2026-11-30, langkah 7 Fase 4).
3. Uji gagal di tengah (cabut hak admin, DLL hilang): pastikan rollback.
4. Soak 8 jam dengan rekaman berjalan, cabut-colok USB berulang, sleep/resume, cold boot. Pantau Event Viewer (Application, faulting application `audiodg.exe`).
5. Uji penanda inisialisasi: paksa crash `audiodg.exe` (build debug dengan panic sengaja) 3 kali, pastikan APO bypass, lalu `--repair`. Uji juga kebalikannya: 4 aplikasi atau lebih membuka mic bersamaan, lalu tutup; APO **tidak** boleh bypass. Catat juga apakah shutdown/restart Windows saat mic sedang dipakai (mis. Discord terbuka) dihitung sebagai crash; bila ya, tiga kali restart seperti itu mematikan efek (D30).
6. Uji pemulihan dari cadangan: `--restore-last-good`.

## 4. Lapisan 3: laptop

1. Buat System Restore point dan ekspor registry endpoint capture.
2. Pasang build **rilis** (CLSID rilis) hanya ke endpoint mic Cloud III. Pemasangan pertama otomatis **mode bypass**: APO termuat, suara lewat tanpa diubah.
3. Pakai normal beberapa hari; pantau Event Viewer dan Reliability Monitor.
4. Aktifkan blok **satu per satu**, masing-masing beberapa hari: EQ, lalu gate, lalu noise suppression (lalu kompresor/limiter).
5. Matikan noise suppression/AGC di Discord dan Teams agar tidak diproses dua kali.

## Log diagnosis APO

Build rilis tidak menulis `apo-trace.log` kecuali diaktifkan (D39). Dari PowerShell admin, setelah `--install`:

```powershell
New-Item -ItemType File "C:\ProgramData\MicStudio\guard\apo-trace.log"    # aktifkan
Remove-Item "C:\ProgramData\MicStudio\guard\apo-trace.log"                # matikan
```

Log mulai terisi saat APO berikutnya dibuat (aplikasi membuka mic atau setelah restart Audiosrv). `--uninstall` menghapusnya. Build debug selalu menulis log.

## Jika audio mati

Ikuti "Risiko dan pemulihan" di `docs/PLAN.md`: saklar Efek Mati, `Restart-Service audiosrv -Force`, `MicStudio.exe --uninstall`, impor cadangan registry, System Restore.

## Yang juga masih harus dikerjakan

- UI tray dan jendela EQ (setelah keputusan kerangka UI).
- Reload konfigurasi di APO tanpa restart stream (IPC aman); sekarang APO membaca `active.json` hanya saat `LockForProcess`.
- Terapkan ulang gain setelah resume dari sleep (notifikasi perangkat sudah ada, resume belum).
- Fork `nnnoiseless` agar tidak ada alokasi di frame pertama (DECISIONS D8).
- Rekaman asli mic Cloud III untuk tuning preset (Fase 1).
