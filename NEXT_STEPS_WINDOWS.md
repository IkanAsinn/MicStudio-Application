# Langkah berikutnya di Windows

Langkah berurutan yang harus dilakukan sendiri di Windows, karena cloud (Linux) tidak bisa menguji COM/APO, registry, perangkat audio, installer, dan UI. **Jangan lompat lapisan**: lanjut ke langkah berikut hanya bila langkah sebelumnya lolos. Kode Windows yang belum tercatat terbukti di VM (`docs/research/fase4/micstudio-apo-vm.md`, `PROGRESS.md`) tetap dianggap **belum diuji di Windows**.


## Uji VM D62: beberapa mic (belum dijalankan)

Dari snapshot clean, dengan HyperX dan EarPods bisa disambungkan bergantian. Ekspor `FxProperties` kedua mic sebelum mulai.

1. Pasang v0.1.0 dengan HyperX, nyalakan efek dan ubah setelan. Cabut HyperX, sambungkan EarPods, lalu jalankan paket baru. Harapan: pembaruan berhasil, setelan utuh.
2. Buka jendela. Harapan: kartu menyebut HyperX dan EarPods, status tidak hijau, tombol "Add this mic" ada.
3. Tolak UAC sekali (pesan jelas, tidak ada yang berubah), lalu klik lagi dan setujui. Harapan: `--status` menampilkan dua mic, setelan utuh, efek terdengar di EarPods.
4. Tukar headset beberapa kali dengan jendela terbuka. Harapan: kartu, gain, dan meter mengikuti dalam sekitar satu detik; tanpa UAC dan tanpa restart audio. Sambungkan keduanya dan rekam bersamaan; crash 0.
5. Ubah Audio enhancements ke Off untuk mic yang dipakai, lalu Check again. Harapan: baris "Audio enhancements is off in Windows". Bila tidak muncul, bandingkan ekspor registry sebelum/sesudah dan perbaiki `enhancements_off` di `win/platform.rs`.
6. Mic dengan efek pabrikan sebagai default: tidak ada tombol tambah, `--install --endpoint` ditolak.
7. `--uninstall --endpoint <EarPods> --restart-audio`: HyperX tetap bekerja. Lalu `--uninstall --restart-audio`: `FxProperties` kedua mic identik dengan ekspor awal.
8. Dengan dua akun Windows: pasang dari akun A, lalu "Add this mic" dari akun B. Harapan: `icacls C:\ProgramData\MicStudio\user` tidak berubah dan akun A masih bisa mengubah setelan.
9. Hapus nilai `,7` MicStudio dari kedua mic lalu jalankan Setup lagi dengan mic lain sebagai default. Harapan: kedua mic lama terpasang kembali, mic default tidak disentuh, setelan utuh.
10. Klik "Listen to mic" dan buka Noise and Gate saat `Restart-Service Audiosrv -Force` berjalan. Harapan: jendela tetap merespons, dan klik kedua saat "Starting..." membatalkan.

## Serah terima (status 2026-11-30, untuk sesi berikutnya)

Sesi sebelumnya berjalan di cloud; uji Windows dijalankan pemilik repo di VM. Sesi berikutnya bisa berjalan lokal di host (Claude Desktop).

**Lingkungan uji.** VMware Workstation di host (laptop pemilik repo). VM Windows 11, Secure Boot aktif, headset HyperX Cloud III diteruskan lewat USB, snapshot **"clean"** (belum ada Mic Studio). Endpoint mic Cloud III di VM: `{0.0.1.00000000}.{57fa6f1c-586a-4314-9726-cac1db286f11}`. CLSID rilis `{c064b6b4-c9ee-4cd9-8158-1fe81d17868a}`. Build di **host** (bagian 0), lalu `MicStudio.exe` + `MicStudioApo.dll` disalin ke Desktop VM; `--install` dari PowerShell admin menyalin DLL ke Program Files sendiri (D37).

**Aturan untuk sesi lokal.** Jangan pernah menjalankan `MicStudio.exe --install` (atau apa pun yang mengubah audio/registry) di **host**; host baru disentuh di Lapisan 3. Semua uji di VM, mulai dari snapshot. Rencana otomasi: `vmrun` (VMware Tools di VM wajib) untuk revert snapshot, salin berkas, jalankan PowerShell di VM, ambil hasil. Kredensial VM tidak boleh ditulis di chat atau repo (simpan di variabel environment host). Periksa dulu apakah perintah `vmrun runProgramInGuest` berjalan elevated (UAC); `--install` butuh admin.

**Sudah terbukti di VM.** Fase 4 nomor 1–4 dan 6–7; nomor 5 sebagian (Voice Clarity digantikan Device Default Effects; teks UI belum). D35 (EFX), D36 (izin DLL), D37 (pemasang menyalin DLL: pasang pertama, timpa, tolak saat dimuat, isi identik, pelepasan), D38 (`--restart-audio`), D39 (log trace opsional). Edge dan Discord bekerja; Teams/Zoom tidak diuji atas keputusan pemilik repo.

**Otomasi `vmrun` (2026-12-01, terbukti).** VM terenkripsi (vTPM): setiap perintah butuh `-vp`. Kredensial dibaca dari variabel environment User host `MS_VM_ENC_PASS`, `MS_GUEST_USER`, `MS_GUEST_PASS`. Snapshot satu-satunya: `Clean`. `runProgramInGuest` berjalan elevated (High, session 0), jadi `--install` tidak memicu UAC. Kirim skrip `.ps1` lalu jalankan dengan `-File` (argumen berkutip rusak). Tanpa admin: `runas /trustlevel:0x20000`. Uji yang butuh mic memerlukan headset tersambung ke VM (`--install` hanya mencari endpoint aktif).

**Langkah berikutnya, berurutan:**
1. ~~Lapisan 2 nomor 3 (gagal di tengah)~~ **Lolos** 2026-12-01 dengan headset (A, B, C; `docs/research/fase4/micstudio-apo-vm.md`). Rincian rencana awal: Skenario: A tanpa admin; B DLL tidak ada; C key `HKLM\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{CLSID}` dibuat lebih dulu dengan ACE tolak `SetValue` untuk Administrators, sehingga `register_com` gagal setelah `install.json`/`active.json`/key CLSID ditulis. Harapan: rollback, FxProperties identik, `CLSID` dan berkas data hilang; catat apakah key yang ditolak itu bisa dihapus rollback. Setelahnya hapus ACE tolak dan key, `--uninstall`, `--status`. Bandingkan ekspor `FxProperties` endpoint dan daftar berkas `C:\ProgramData\MicStudio` sebelum/sesudah.
2. Lapisan 2 nomor 6 (`--restore-last-good`): **hanya kasus negatif** yang bisa diuji (tanpa `last-good.mss` harus gagal tanpa mengubah apa pun). **Lolos** 2026-12-01 setelah D40 (gagal, registry dan berkas identik; sebelumnya folder data kosong ikut dibuat). `BackupStore::mark_last_good` belum dipanggil aplikasi mana pun; penandaan otomatis (`LastGoodPolicy`) menunggu aplikasi tray.
3. ~~Lapisan 2 nomor 5 (penanda inisialisasi)~~ **Lolos** 2026-12-01 (`docs/research/fase4/micstudio-apo-vm.md`): 3 crash lalu bypass tanpa crash, 5 stream bersamaan tidak menonaktifkan, `--repair` memulihkan; restart dengan mic terbuka dihitung crash (DECISIONS P8). Cara uji (D41): Paket debug: `cargo build -p micstudio-apo -p micstudio-app`, `cargo build --release -p micstudio-app --example mic_hold`, `cmake -S windows/apo/shim -B build/shim-debug -A x64 -DRUST_PROFILE=debug` lalu `cmake --build build/shim-debug --config Release`; salin `target\debug\MicStudio.exe`, `MicStudioApo-debug.dll`, dan `mic_hold.exe` ke satu folder. Urutan uji (headset di VM, dari Clean): `--install --restart-audio`; 5 `mic_hold` bersamaan (penanda tidak boleh menonaktifkan); buat `guard\debug-crash-on-open` lalu buka mic berulang (harapan: 3 crash audiodg, lalu bypass tanpa crash, `--status` "dinonaktifkan otomatis: true"); hapus pemicu, `--repair`, buka mic (efek aktif lagi); D30: `mic_hold` terbuka saat Windows direstart, lalu baca `apo-guard.json` sebelum mic dibuka lagi (`pending` 1 = restart dihitung crash); `--uninstall --restart-audio`.
4. ~~Empat uji singkat dengan headset~~ **Selesai** 2026-12-01 (`docs/research/fase4/micstudio-apo-vm.md`): saklar efek di audiodg lolos; CPU di VM efek mati 3,12% dan rantai penuh Hemat 3,23% satu core (pembanding tanpa APO belum valid); cabut-colok USB lolos; `--restart-audio` dengan dependen aktif lolos. Untuk uji berikutnya: izinkan mic untuk `mic_hold.exe` di VM (`ConsentStore\microphone\NonPackaged\C:#Users#Public#ms#mic_hold.exe` = `Allow`), atau semua tangkapan sunyi.
5. Lapisan 2 nomor 4 (soak 8 jam) terakhir; pantau juga aliran Cloud III yang macet tanpa error (terjadi beberapa kali di VM, juga tanpa APO) dan mic diam setelah pemasangan.
6. Lapisan 1: harness selesai (D50), tinggal jalan pertama di CI. Lalu pekerjaan di bagian "Yang juga masih harus dikerjakan".
7. UI (D43, Slint): pratinjau `MicStudioUi.exe` sudah jalan di host (`cargo run -p micstudio-ui`, aman, tidak menulis apa pun). Jalur tulis folder pengguna D42 selesai dan terbukti di VM (2026-12-01: pengguna tanpa admin menulis `user\active.json`, APO menerapkannya, hardlink/symlink diabaikan; `docs/research/fase4/micstudio-apo-vm.md`). Jendela kini membaca dan menulis berkas itu (D44), terbukti di VM: akun tanpa admin mengubah suara lewat jendela, dan akun yang ditolak tidak bisa menulis. Tray dan layar Status/Cadangan (D46) terbukti di VM 2026-12-03, termasuk langkah (a)–(g) dan revert D44. Temuan: `last-good` belum pernah dibuat aplikasi. Berikutnya: meter, gain mic, dan deteksi izin mic per aplikasi.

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

1. ~~Tulis aplikasi uji yang memuat `MicStudioApo.dll` langsung~~ **Selesai** 2026-12-03 (D50): `windows/apo/harness/apo_harness.cpp`, dibangun bersama DLL (`cmake --build build/shim --config Release` menghasilkan `MicStudioApoHarness.exe`). Mode salin aman dijalankan di mana saja (tidak menulis berkas); mode aktif (`--active`) hanya di runner CI atau VM tanpa pemasangan. Lolos di host dan VM.
2. Ditambahkan ke CI `windows-latest` (langkah "Harness L1"); belum pernah berjalan di sana. Gerbang: "Harness lolos di runner Windows untuk semua format dan siklus".

## 3. Lapisan 2: terisolasi (VM/VHDX dengan snapshot)

1. Ekspor dulu key `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture` (cadangan manual).
2. `MicStudio.exe --uninstall` pada sistem bersih (harus no-op), lalu `--install`, `--status`, `--uninstall`. Bandingkan ekspor registry sebelum dan sesudah: **harus identik**. Gerbang: "Installer dan uninstaller lolos uji registry sebelum-sesudah". **Lolos di VM** (2026-11-30, langkah 7 Fase 4).
3. Uji gagal di tengah (cabut hak admin, DLL hilang): pastikan rollback.
4. Soak 8 jam dengan rekaman berjalan, cabut-colok USB berulang, sleep/resume, cold boot. Sleep/resume (S1) dan cold boot **lolos di VM** 2026-12-03 (`docs/research/fase4/micstudio-apo-vm.md`); di laptop perlu diulang dengan S3/Modern Standby yang sungguhan. Pantau Event Viewer (Application, faulting application `audiodg.exe`).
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

- ~~UI tray dan jendela EQ~~ Ditulis 2026-12-02 (D43, D46); uji di VM menyusul (nomor 7 di atas).
- Reload konfigurasi di APO tanpa restart stream (IPC aman); sekarang APO membaca `active.json` hanya saat `LockForProcess`.
- Terapkan ulang gain setelah resume dari sleep (notifikasi perangkat sudah ada, resume belum).
- ~~Fork `nnnoiseless` agar tidak ada alokasi di frame pertama (DECISIONS D8).~~ Selesai 2026-12-02 (`third_party/nnnoiseless`).
- Rekaman asli mic Cloud III untuk tuning preset (Fase 1).
