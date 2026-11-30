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
   DLL ini sudah terbukti bisa dibangun di CI windows-latest. CLSID dan nama DLL mengikuti `RUST_PROFILE` (default `release`: `MicStudioApo.dll`; `debug`: `MicStudioApo-debug.dll`). `MicStudio.exe` hanya mau mendaftarkan DLL dengan profil yang sama dengan dirinya (kalau tidak: "DLL APO tidak ada"), dan DLL menolak dibuat bila profilnya tidak cocok dengan pustaka Rust yang ditautkan. Sisa TODO di `windows/apo/shim/MicStudioApo.cpp` dan `dllmain.cpp`: flag APO untuk EFX capture, agregasi COM, `CreateAudioMediaType`, `GetEffectsList`. Rujukan: contoh resmi SwapAPO di Windows-driver-samples (`audio/sysvad/APO`).

## 1. Fase 4: riset APO (lingkungan terisolasi, bukan laptop harian)

Gunakan VM atau VHDX native boot dengan snapshot.

1. Build dan pasang contoh SwapAPO dari Microsoft pada endpoint mic. Pastikan **tidak butuh test-signing atau menurunkan Secure Boot**. Bila butuh: **berhenti** dan pakai jalur cadangan PLAN (Equalizer APO).
2. Pastikan posisi EFX berlaku untuk mic Cloud III di Discord, Teams, Zoom, browser (mode shared dan communications).
3. Pastikan nilai registry yang benar (`PKEY_FX_EndpointEffectClsid` `,7` vs `PKEY_CompositeFX_EndpointEffectClsid` `,15`) dan apakah Administrators bisa menulis FxProperties tanpa mengubah kepemilikan key. Perbarui `windows/app/src/install.rs` dan `win/platform.rs`.
4. Pastikan registrasi `AudioEngine\AudioProcessingObjects\{CLSID}` yang dibutuhkan, dan periksa ACL yang dipasang `win/secure_dir.rs` pada `ProgramData\MicStudio` (APO = LOCAL SERVICE: baca saja, kecuali subfolder `guard`): APO harus bisa menulis penanda, pengguna biasa tidak bisa menulis apa pun di sana. Periksa juga bahwa token audiodg.exe memuat SID LOCAL SERVICE, bahwa pemilik berkas yang ditulis admin menjadi grup Administrators (juga dengan kebijakan "Object creator"), dan bahwa hardlink/junction yang ditanam di folder lemah ditolak tanpa mengubah ACL target.
5. Cek interaksi dengan Voice Focus Windows 11.

## 2. Lapisan 1: harness di Windows

1. Tulis aplikasi uji yang memuat `MicStudioApo.dll` langsung (tanpa registrasi), memanggil `DllGetClassObject`, lalu menjalankan siklus `Initialize/IsInputFormatSupported/LockForProcess/APOProcess/UnlockForProcess` untuk semua format dan ukuran buffer, ribuan kali, termasuk konfigurasi rusak. Skenario di `crates/harness-stub` menjadi acuan.
2. Tambahkan ke CI `windows-latest`. Gerbang: "Harness lolos di runner Windows untuk semua format dan siklus".

## 3. Lapisan 2: terisolasi (VM/VHDX dengan snapshot)

1. Ekspor dulu key `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture` (cadangan manual).
2. `MicStudio.exe --uninstall` pada sistem bersih (harus no-op), lalu `--install`, `--status`, `--uninstall`. Bandingkan ekspor registry sebelum dan sesudah: **harus identik**. Gerbang: "Installer dan uninstaller lolos uji registry sebelum-sesudah".
3. Uji gagal di tengah (cabut hak admin, DLL hilang): pastikan rollback.
4. Soak 8 jam dengan rekaman berjalan, cabut-colok USB berulang, sleep/resume, cold boot. Pantau Event Viewer (Application, faulting application `audiodg.exe`).
5. Uji penanda inisialisasi: paksa crash (build debug dengan panic sengaja) 3 kali, pastikan APO bypass, lalu `--repair`.
6. Uji pemulihan dari cadangan: `--restore-last-good`.

## 4. Lapisan 3: laptop

1. Buat System Restore point dan ekspor registry endpoint capture.
2. Pasang build **rilis** (CLSID rilis) hanya ke endpoint mic Cloud III. Pemasangan pertama otomatis **mode bypass**: APO termuat, suara lewat tanpa diubah.
3. Pakai normal beberapa hari; pantau Event Viewer dan Reliability Monitor.
4. Aktifkan blok **satu per satu**, masing-masing beberapa hari: EQ, lalu gate, lalu noise suppression (lalu kompresor/limiter).
5. Matikan noise suppression/AGC di Discord dan Teams agar tidak diproses dua kali.

## Jika audio mati

Ikuti "Risiko dan pemulihan" di `docs/PLAN.md`: saklar Efek Mati, `Restart-Service audiosrv -Force`, `MicStudio.exe --uninstall`, impor cadangan registry, System Restore.

## Yang juga masih harus dikerjakan

- UI tray dan jendela EQ (setelah keputusan kerangka UI).
- Reload konfigurasi di APO tanpa restart stream (IPC aman); sekarang APO membaca `active.json` hanya saat `LockForProcess`.
- Terapkan ulang gain setelah resume dari sleep (notifikasi perangkat sudah ada, resume belum).
- Fork `nnnoiseless` agar tidak ada alokasi di frame pertama (DECISIONS D8).
- Rekaman asli mic Cloud III untuk tuning preset (Fase 1).
