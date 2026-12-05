# APO Mic Studio di VM (langkah 7)

Tanggal: 2026-11-30. VM yang sama dengan `equalizer-apo-vm.md` (VMware Workstation Pro, Windows 11, UEFI + Secure Boot + vTPM, Cloud III lewat USB passthrough). Endpoint Cloud III: `{0.0.1.00000000}.{57fa6f1c-586a-4314-9726-cac1db286f11}`, format "1 channels, 24 bit, 48000 Hz".

Percobaan ini **tidak** dimulai dari snapshot bersih (APO dipasang-lepas beberapa kali), jadi perbandingan registry sebelum-sesudah belum dilakukan.

## Kronologi

1. **Build awal (main, PR #4).** `--install` berhasil. `tasklist /m MicStudioApo.dll` menunjukkan DLL dimuat `audiodg.exe`, tanpa crash di log Application. Tetapi Audio enhancements selalu kembali ke **Off** saat diubah ke Device Default Effects, folder `guard` kosong, dan `gain_db` tidak berpengaruh. Artinya efek gagal dibuat sebelum `LockForProcess`.
2. **`Initialize` tanpa kelas basis** (commit `c1ccfe1`), meniru SwapAPO (`swapaposfx.cpp` tidak memanggil `CBaseAudioProcessingObject::Initialize` dan mengisi `m_bIsInitialized` sendiri). Gejala sama. Tidak diketahui apakah perubahan ini perlu; perubahan ini tidak diuji terpisah.
3. **Log diagnosis** `guard\apo-trace.log` (D32, commit `9d57f54`). Isi:
   ```
   DllGetClassObject OK
   CreateInstance CLASS_E_NOAGGREGATION
   ```
   audiodg membuat APO lewat **agregasi COM** (objek luar), dan class factory kita menolaknya.
4. **Dukungan agregasi COM** (D33, commit `401f12c`). Hasil:
   - log: `CreateInstance agregasi=ya ... hr=0x00000000` → `Initialize cb=88` (= `sizeof(APOInitSystemEffects2)`) `S_OK endpoint=` sama dengan `install.json` → `IsInputFormatSupported req=float/4b/32v/1ch/48000Hz` → `LockForProcess S_OK ch=1 rate=48000 rust=aktif`;
   - Audio enhancements tetap di Device Default Effects;
   - `gain_db` -20 dan +20 di `active.json` terdengar berbeda di Voice Recorder (penilaian telinga pemilik repo, bukan pengukuran);
   - `guard\apo-guard.json`: `{"pending":0,"disabled":false}` (ditulis audiodg, jadi izin tulis LOCAL SERVICE di `guard` bekerja);
   - `--status`: health check kosong, APO tidak dinonaktifkan.

## Pengamatan lain dari log

- audiodg membuat banyak instance per stream dan menanyakan puluhan antarmuka opsional per instance (`{00000003-…}` = `IMarshal`, dan lainnya). Semua dijawab `E_NOINTERFACE` tanpa masalah. Pencatatannya dihapus karena memenuhi batas log 64 KiB.
- Sekali audiodg menanyakan `IsOutputFormatSupported` dengan 2 kanal; kelas basis menjawab `S_FALSE` (0x1, menyarankan format lain) dan grafik tetap memakai 1 kanal.
- Setelah pengujian, `--status` menunjukkan endpoint mic HD Audio lain punya nilai mode SFX `{d3993a3f-…},5` sendiri. Nilai itu bukan milik kita dan tidak disentuh.

## Edge

- Edge awalnya tidak menerima suara sama sekali, juga tanpa Mic Studio: Input volume Cloud III menjadi 0 (dipulihkan lewat `mmsys.cpl`), lalu izin/perangkat default perlu dibetulkan setelah kamera USB dicolok. Masalah VM/Edge, bukan APO.
- Setelah itu stream Edge **melewati APO kita** (`LockForProcess ... rust=aktif`), tetapi `gain_db` baru tidak berpengaruh, juga tanpa AGC browser (`getUserMedia` dengan `autoGainControl:false`). Log hanya berisi dua `LockForProcess` untuk beberapa kali Edge dibuka, dan yang terakhir tanpa `UnlockForProcess`: audiodg memakai ulang instance yang sudah terkunci, sedangkan APO hanya membaca `active.json` di `LockForProcess`. Equalizer APO (registrasi sama) membaca ulang berkasnya saat berubah. Perbaikan: D34 (belum diuji di Windows).

### SFX dan mode RAW (dokumentasi, belum dibuktikan di VM)

- Live reload (D34) terbukti di Voice Recorder (gain berubah tanpa membuka ulang aplikasi), tetapi tidak di Edge. Dugaan: Edge membuka mic dalam mode RAW.
- Microsoft Learn, "Audio processing object architecture": "Stream effects are not used for raw streams." dan "An endpoint effect is always applied, even to raw streams." (https://learn.microsoft.com/windows-hardware/drivers/audio/audio-processing-object-architecture)
- "Audio signal processing modes": aplikasi hanya bisa meminta RAW bila `System.Devices.AudioDevice.RawProcessingSupported` bernilai true (https://learn.microsoft.com/windows-hardware/drivers/audio/audio-signal-processing-modes).
- Chromium (`media/audio/win/audio_low_latency_input_win.cc`): bila perangkat mendukung RAW, capture dibuka dengan `AUDCLNT_STREAMOPTIONS_RAW` (kategori Communications), kecuali AEC sistem diminta. Nama flag dan versi Chromium belum dipastikan.
- Akibat: SFX dilewati oleh Edge dan kemungkinan aplikasi berbasis Chromium lain (Discord, Teams). EFX (`,7`) seharusnya tetap berjalan. Belum dijelaskan kenapa Equalizer APO (SFX) dulu berefek di Edge.

### EFX terbukti (2026-11-30)

Uji manual di VM, dengan Mic Studio terpasang (SFX) lalu nilai registry diubah tangan:

1. `reg add` ke `FxProperties` ditolak ("Access is denied") walau admin; `reg.exe` meminta hak lebih luas dari `SetValue` + `ReadKey` (D16). Berhasil lewat .NET `OpenSubKey(..., RegistryRights.SetValue | ReadKey)`.
2. CLSID kita dipindah dari `{d04e05a6-…},5` ke `{d04e05a6-…},7` (EFX), `,5` dihapus. Hasil: **APO tidak dimuat sama sekali** (tanpa `apo-trace.log`), gain tidak berubah di Voice Recorder.
3. Ditambah `{d3993a3f-99c2-4402-b5ec-a92a0367664b},7` (REG_MULTI_SZ) = `{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}` (mode Default), lalu Audiosrv direstart. Audio enhancements tetap Device Default Effects. Log: `CreateInstance` → `Initialize` (endpoint benar) → `IsInputFormatSupported float/4b/32v/1ch/48000Hz` → **satu** `LockForProcess S_OK ch=1 rate=48000 rust=aktif` (satu instance per endpoint, bukan per aplikasi).
4. **`gain_db` berubah di Edge** tanpa membuka ulang Edge (live reload D34), dengan `getUserMedia({audio:{autoGainControl:false, noiseSuppression:false, echoCancellation:false}})` dari console. Penilaian telinga pemilik repo. Dengan pemrosesan WebRTC bawaan (AGC aktif) belum diuji; AGC browser bisa menormalkan perubahan gain.

Kesimpulan: untuk mic Cloud III dengan driver kelas USB bawaan, EFX dimuat **asalkan** daftar mode EFX `{d3993a3f-…},7` ada; tanpa nilai itu EFX diabaikan diam-diam. EFX berlaku untuk stream yang dilewati SFX (Edge, kemungkinan RAW), sesuai dokumentasi. Riset Fase 4 sebelumnya menyimpulkan "EFX belum terbukti" karena nilai mode ini tidak ditulis.

Belum (saat itu): Discord, Teams, Zoom; beberapa aplikasi sekaligus dengan EFX; pemasang/pelepas yang menulis dan menghapus `,7` beserta daftar modenya. Pemasang/pelepas EFX dan beberapa aplikasi sekaligus kini sudah diuji, lihat bagian berikut.

### Langkah 7 resmi dengan pemasang EFX (2026-11-30)

Dari snapshot "clean", memakai build commit 757bdf1 (pemasang EFX, D35). Ekspor registry diambil dengan fungsi `snap` (`MMDevices\Audio\Capture`, `MMDevices\Audio\Render`, `Classes\AudioEngine\AudioProcessingObjects`, `Classes\CLSID\{c064b6b4-…}`) pada tiga titik: before, during, after.

1. `--uninstall` sebelum pemasangan: no-op.
2. `--install`, `--status`: `{d04e05a6-…},7 = {c064b6b4-…}` dan `{d3993a3f-…},7 = {C18E2F7E-…}` pada endpoint Cloud III saja.
3. `gain_db` di `active.json` terdengar berubah di Voice Recorder dan di Edge (halaman sampel WebRTC getUserMedia/audio dengan kode console AGC/NS/AEC mati), tanpa membuka ulang aplikasi (D34). Penilaian telinga pemilik repo.
4. E4: beberapa aplikasi membuka mic bergantian dan bersamaan, Audiosrv direstart, `active.json` diedit dengan Notepad. `--status`: `APO dinonaktifkan otomatis: false`, health check kosong.
5. `--uninstall`: `registry_restored: true`, `com_unregistered: true`, berkas dihapus `install.json`, `active.json`, `guard/apo-guard.json`. Lalu Audiosrv direstart.

Perbandingan ekspor (dibandingkan byte per byte di Linux):

| Ekspor | before vs during | before vs after |
|---|---|---|
| Capture | `,7` EFX + mode `,7` ditambahkan di endpoint Cloud III; cache format milik Windows (`{3d6e1656-…}`, `{33b83365-…}`, `{624f56de-…}`, `{e4870e26-…},0`, `{3f777207-…},0`, `{c876062a-…},3`) berubah karena pemakaian | **identik byte per byte** |
| AudioProcessingObjects | entri `{c064b6b4-…}` "Mic Studio APO" ditambahkan | **identik** |
| CLSID | `InprocServer32` = `C:\Program Files\MicStudio\MicStudioApo.dll`, `ThreadingModel` Both | **identik** (key tidak ada) |
| Render | hanya `{1e94c58f-…},2` di `Properties` dua endpoint render | hanya `{1e94c58f-…},2` di `Properties` satu endpoint render |

Nilai render `{1e94c58f-…},2` ada di `Properties` (bukan `FxProperties`) dan berubah juga tanpa Mic Studio (sudah berbeda antara during dan after, setelah pelepasan). Kemungkinan besar status yang ditulis Windows sendiri; Mic Studio tidak pernah menulis `Properties` atau endpoint render. Nilai mode `,5` milik endpoint HD Audio (bukan Cloud III) tidak disentuh, sesuai rancangan. Cache format di `Properties` capture yang muncul saat during hilang lagi setelah restart Audiosrv; itu bukan hasil pelepas (pelepas hanya menyentuh `FxProperties`).

`apo-trace.log` (copy saat during, 156 baris): semua `CreateInstance agregasi=ya ... hr=0x00000000`, semua `Initialize cb=88 S_OK` dengan endpoint Cloud III saja, semua negosiasi format float32 mono 48 kHz, 11 pasang `LockForProcess S_OK ... rust=aktif` / `UnlockForProcess`, tanpa satu pun kegagalan. Setiap pembukaan stream membuat dua instance sebelum satu yang dikunci (instance sementara, lihat `init_guard.rs`); `UnlockForProcess` kadang dipanggil dari thread lain dibanding `LockForProcess` (normal untuk audiodg, tidak ada state per thread di APO).

Setelah pelepasan (konfirmasi pemilik repo): suara di Voice Recorder normal, dan `Test-Path C:\ProgramData\MicStudio\guard` = False.

## Catatan

- Suara "kurang jernih" yang sempat dilaporkan ternyata karena mic yang dipilih salah, bukan karena APO (konfirmasi pemilik repo).

## Pelajaran

- Audio enhancements yang selalu kembali ke Off adalah tanda efek gagal dibuat, bukan crash.
- Tanpa log, kegagalan di audiodg tidak terlihat sama sekali (fail-open bekerja "terlalu baik"). Log D32 dipertahankan sampai APO stabil.

## Belum

- ~~Ulangi langkah 7 dari snapshot bersih dengan ekspor registry before/during/after.~~ Selesai (lihat atas).
- ~~E4: beberapa aplikasi sekaligus; `--status` tidak boleh `disabled`.~~ Selesai.
- ~~Edge dengan AGC/NS/AEC browser aktif~~ Selesai (lihat bawah).
- ~~Discord~~ Selesai (lihat bawah). Teams dan Zoom tidak diuji atas keputusan pemilik repo (2026-11-30).

## Edge dengan pemrosesan WebRTC bawaan (2026-11-30)

Setelah pemasangan ulang (EFX, `--status` bersih), halaman sampel WebRTC getUserMedia/audio dibuka tanpa kode console, jadi AGC/NS/AEC browser memakai default (aktif).

- Sebelum `Restart-Service Audiosrv`, perubahan `gain_db` tidak terdengar di Edge. Sesudah restart, suara Edge berubah, dan perubahan `gain_db` berikutnya (-20, +20, 0) **langsung terdengar** tanpa restart lagi (live reload D34). Penilaian telinga pemilik repo.
- Penjelasan paling mungkin: stream mic Edge sudah ada sebelum `--install`; Windows hanya memasang efek saat graf stream dibangun ulang. Ini perilaku Windows, bukan kegagalan APO. Akibatnya untuk pemasang final: setelah memasang (dan melepas), aplikasi yang sedang memakai mic harus membuka ulang stream, atau Audiosrv direstart. Dicatat di NEXT_STEPS.
- AGC browser tidak menghapus efek gain secara nyata dalam uji singkat ini. Input volume Cloud III di `mmsys.cpl` tidak berubah selama uji (AGC Edge tidak menggeser volume mic Windows kali ini, berbeda dengan kejadian volume 0 sebelumnya). Belum diukur apakah AGC menormalkan gain dalam sesi panjang.

## Discord (2026-11-30)

Mic Studio terpasang (EFX), Discord desktop dengan pengaturan suara default (noise suppression bawaan Discord tidak diubah). Perubahan `gain_db` di `active.json` terdengar lewat Mic Test Discord: "aman" menurut pemilik repo (penilaian telinga). Detail versi Discord dan mode suara tidak dicatat.

## Izin folder data dan DLL (2026-11-30, Fase 4 nomor 4)

`icacls` dan pemilik (PowerShell admin):

- `C:\ProgramData\MicStudio`: SYSTEM dan Administrators `(OI)(CI)(F)`, LOCAL SERVICE dan Users `(OI)(CI)(RX)`. Sesuai `DATA_SDDL`.
- `guard`: LOCAL SERVICE `(RX,WD)` pada folder (tambah berkas saja) dan `(OI)(CI)(IO)(M)` pada isinya. Sesuai `GUARD_SDDL`.
- `backups`: tanpa LOCAL SERVICE; Users `(RX)`. Sesuai `BACKUP_SDDL`.
- Pemilik `active.json`, `install.json`, `backups\pre-install.mss`, dan folder: Administrators. `guard\apo-guard.json` dan `guard\apo-trace.log`: LOCAL SERVICE, yang menunjukkan audiodg berjalan sebagai LOCAL SERVICE.
- **`C:\Program Files\MicStudio`: `BUILTIN\Users:(OI)(CI)(F)` eksplisit**, dan DLL mewarisi `Users:(F)` plus ACE penuh untuk akun pengguna (CREATOR OWNER). Izin ini ditambahkan pemilik repo secara manual agar bisa menyalin DLL, tetapi pemasang tidak memeriksanya. Diperbaiki dengan D36: `--install` kini menolak DLL seperti itu, `--status` melaporkannya.

Uji tulis sebagai LOCAL SERVICE (tugas terjadwal, `whoami` = `nt authority\local service`):

| Uji | Hasil |
|---|---|
| baca `active.json` | boleh (benar) |
| buka-tulis `active.json`, `install.json` | ditolak (benar) |
| buat berkas di folder data, di `backups` | ditolak (benar) |
| buat berkas di `guard`, buka-tulis `apo-guard.json` | boleh (benar) |
| buat folder, junction, hardlink `active.json` di `guard` | ditolak (benar) |
| buka-tulis DLL | ditolak, tetapi kemungkinan karena DLL sedang dimuat audiodg (sharing violation), **bukan** karena ACL; bukan bukti |
| buat berkas di `Program Files\MicStudio` | **boleh (salah)**, akibat izin manual di atas |

Pemeriksaan D36 di VM (build `MicStudio.exe` dengan f1af664):

1. Dengan izin manual: `--status` → `Izin DLL: TIDAK AMAN: ...MicStudioApo.dll: pemiliknya S-1-5-21-…-1001 (bukan admin/SYSTEM)`. Pemilik DLL adalah akun pengguna karena DLL disalin dari proses tanpa elevasi.
2. `icacls /reset /T` saja tidak cukup: ACE `CREATOR OWNER:(OI)(CI)(IO)(F)` warisan Program Files menjadi ACE penuh untuk pemilik (akun pengguna), dan `--status` tetap `TIDAK AMAN`.
3. `icacls "C:\Program Files\MicStudio" /setowner *S-1-5-32-544 /T` lalu `/reset /T`: DLL hanya SYSTEM/Administrators `(F)`, Users dan paket aplikasi `(RX)`; `--status` → `Izin DLL: aman`.

Jadi pembacaan ACL Windows (`win/dll_acl.rs`) terbukti menolak dan meloloskan dengan benar pada kasus ini. `--install` yang menolak belum dijalankan langsung (memakai fungsi yang sama).

Uji LOCAL SERVICE diulang setelah perbaikan izin: **12 dari 12 OK**, termasuk "buat berkas di Program Files\MicStudio" kini ditolak.

Uji tulis sebagai pengguna biasa: percobaan pertama ternyata berjalan dengan token admin penuh (`BUILTIN\Administrators` Enabled, Group owner), jadi semua "boleh" dan hasilnya tidak berlaku. Diulang dengan akun lokal standar sementara (`runas /user:mstest`, grup hanya `BUILTIN\Users`): **12 dari 12 OK**: hanya baca `active.json` yang boleh; semua tulis ditolak, termasuk berkas, folder, junction, dan hardlink di `guard`, DLL, dan `Program Files\MicStudio`. Buka-tulis DLL di sini sah sebagai bukti ACL hanya sebagian (DLL juga sedang dimuat), tetapi `icacls` DLL sudah menunjukkan Users hanya `(RX)`.

Sisa poin Fase 4 nomor 4 yang belum diuji: kebijakan "default owner = object creator".

## Uji serangan: folder data ditanam pengguna biasa (2026-11-30)

Dari snapshot "clean". `MicStudio.exe` dan DLL disalin ke `C:\Program Files\MicStudio` dari PowerShell admin (pemilik Administrators, `Izin DLL: aman`). Target serangan `C:\canary` (hanya admin yang boleh menulis, berisi `rahasia.txt`); ACL-nya disimpan dengan `icacls /save` dan dibandingkan dengan hash setelah tiap langkah. Penyerang: akun lokal standar `mstest`.

| Skenario | Yang ditanam `mstest` | Hasil `--install` | canary |
|---|---|---|---|
| 1 | `C:\ProgramData\MicStudio` = junction ke canary | gagal: "adalah link/junction"; registry tidak berubah | SAMA |
| 2 | folder `MicStudio` milik `mstest` + `active.json` | gagal: "dimiliki pengguna non-admin"; ACL folder itu tidak diubah sama sekali (hanya warisan) | - |
| 3 | folder milik admin (warisan ProgramData: Users boleh menambah isi), berisi junction `backups` dan `guard` ke canary + `install.json` | gagal: "`backups` adalah link/junction"; folder data tertinggal terkunci SYSTEM/Administrators saja | SAMA |
| 3b | seperti 3, junction `backups` dihapus | gagal: "`guard` adalah link/junction" | SAMA |

`--uninstall` di skenario 3: tidak ada berkas yang disentuh, registry/COM memang belum terpasang, canary SAMA.

Dua kekurangan kecil yang ditemukan dan diperbaiki (belum diuji ulang di Windows):
- Pesan `--uninstall` menyebut "registry dan COM dibersihkan" walau tidak ada yang terpasang. Kini "tidak ada pemasangan di registry/COM" bila laporan menunjukkan tidak ada yang dipulihkan.
- `--status` membaca `install.json` tanaman (melaporkan `InstallStateCorrupt`). Tidak berbahaya (parser ketat, keluaran hanya label), tetapi `--status` kini memanggil `secure_dir::check_readonly` lebih dulu: folder data dan `backups` harus bukan link, milik admin/SYSTEM, dan tidak bisa ditulis non-admin; isinya lolos pemeriksaan yang sama dengan `prepare`. Bila tidak, `--status` mencetak "Folder data TIDAK AMAN, isinya tidak dibaca" dan tidak membaca `install.json` maupun penanda.

Uji ulang `--status` dengan `check_readonly` (build 355d38e, dari snapshot clean, DLL dan exe di `Program Files\MicStudio`): sebelum pemasangan `Health check: [NotInstalled]`; setelah `--install` `Health check: []`, `Izin DLL: aman`, tanpa baris "Folder data TIDAK AMAN". Pemeriksaan tidak terlalu ketat untuk pemasangan normal. Kasus negatif (folder tanaman) untuk `--status` belum dijalankan ulang dengan build ini.

## Kebijakan "default owner = object creator" (2026-11-30): tidak bisa direproduksi

`HKLM\SYSTEM\CurrentControlSet\Control\Lsa\nodefaultadminowner` di-set `1` lalu VM direstart. Berkas baru yang dibuat dari PowerShell admin tetap dimiliki `BUILTIN\Administrators`. Di `secpol.msc` (Security Options) build Windows 11 di VM ini, opsi "System objects: Default owner for objects created by members of the Administrators group" **tidak ada** lagi (yang ada hanya "Require case insensitivity…" dan "Strengthen default permissions…"; UAC juga menampilkan opsi baru "Configure type of Admin Approval Mode: Legacy"). Jadi kebijakan ini tampaknya tidak berlaku di build ini dan skenarionya tidak bisa diuji di VM. Kode tetap menangani kemungkinan itu: `DataDirLock` menjadikan Administrators pemilik berkas data setelah tiap perintah, dan folder yang baru dibuat diberi pemilik Administrators (`secure_dir.rs`). Nilai registry uji dikembalikan dengan revert snapshot.

## Voice Clarity (Fase 4 nomor 5, 2026-11-30)

Endpoint Cloud III di VM punya paket efek Windows **Voice Clarity** (perangkat `SWD\DRIVERENUM\{96BEDF2C-…}#VOCAEFFECTPACK…`, kelas `AudioProcessingObject`, DLL `voiceclaritycpuapo.dll`). Di `FxProperties` ia tercatat lewat `{9e6136e0-…},100` (penunjuk paket) dan subkey `{ec58d46d-…}\Default` (efek "Voice Focus": `{c050f28d-…},1 = 0xFFFFFFFF`, `,2` = deskripsi). Mic Studio tidak menyentuh nilai-nilai itu. `voiceclaritycpuapo.dll` sudah dimuat audiodg sejak Audiosrv mulai (juga tanpa mic dipakai), jadi keberadaan modul tidak menunjukkan efek sedang bekerja.

Settings → Sound → Cloud III → **Audio enhancements**:

- Tanpa Mic Studio: pilihan **Off / Voice Clarity** (terpilih: Voice Clarity, dengan sub-pengaturan Voice Focus = Automatic).
- Setelah `--install` + restart Audiosrv: otomatis **Device Default Effects**; Voice Clarity dan Voice Focus tidak lagi ditampilkan. Jadi Windows memperlakukan efek perangkat (EFX Mic Studio) dan Voice Clarity sebagai pilihan yang saling menggantikan: tidak ada pemrosesan ganda, tetapi pemasangan Mic Studio **menggantikan** Voice Clarity. Perlu dijelaskan ke pengguna (noise suppression Mic Studio menjadi penggantinya).
- **Masalah:** tepat setelah pemasangan, mic tidak menghasilkan suara sampai pilihan diubah ke Off lalu kembali ke Device Default Effects. Setelah itu `LockForProcess S_OK ch=1 rate=48000 rust=aktif` muncul saat merekam dan suara normal.

Perbandingan ekspor endpoint (`ae-1` clean, `ae-2` setelah pasang, `ae-4` setelah Off → Default), selain nilai FxProperties milik kita dan cache format milik Windows:

| Nilai `Properties` | clean | setelah pasang (tanpa suara) | setelah Off → Default |
|---|---|---|---|
| `{c876062a-a276-4ed6-b15b-3962e69007f8},3` | GUID `{348C62B2-0B77-466D-A7DB-E2AB84498212}`, lalu 1, 2, 1 | GUID `{00D5B26C-4D0F-4A83-BB69-C2F12DC5FB10}`, lalu 0, 0, 1 | sama dengan clean |
| `{c876062a-…},2` | tidak ada | tidak ada | `"{348C62B2-…}"` |
| `{3f777207-7e55-4a2a-8a26-39e31d49bdc1},0` | (blok A) | (blok B) | blok A |

Nilai-nilai ini ditulis Windows sendiri, bukan pemasang. Arti GUID dan propertinya belum diketahui (belum ditemukan di dokumentasi; jangan ditebak). Blok B yang sama juga muncul pada snapshot "during" langkah 7. Belum dipastikan apakah mic juga diam waktu itu sebelum pengguna mengubah pilihan.

Percobaan ulang (tanpa revert snapshot): `--uninstall` + restart Audiosrv mengembalikan pilihan ke **Voice Clarity** (pelepasan memulihkan pilihan pengguna). Lalu `--install` + restart Audiosrv: suara **langsung terdeteksi** di Voice Recorder dan meter `mmsys.cpl`, log menunjukkan siklus normal sampai `LockForProcess S_OK … rust=aktif`. Mic diam **tidak terulang**. Penyebab kejadian pertama belum diketahui: mungkin transisi pertama dari Voice Clarity ke efek perangkat pada endpoint yang belum pernah punya efek perangkat (`{c876062a-…},3` = `{00D5B26C-…}`), mungkin urutan langkah. Perlu diulang dari snapshot clean (pemasangan pertama) sebelum menyimpulkan; bila terulang, installer perlu menangani transisi ini (mis. restart Audiosrv kedua atau mengikuti cara Settings menulis pilihan).

Percobaan ketiga dari snapshot **clean** (pemasangan pertama, salin exe/DLL dari PowerShell admin, `--install`, restart Audiosrv): Audio enhancements otomatis menjadi Device Default Effects dan suara **langsung masuk** (pemilik repo: "aman"). Mic diam tidak terulang dalam dua percobaan, termasuk pemasangan pertama dari snapshot clean. Kejadian pertama dianggap belum terjelaskan dan tidak bisa direproduksi; kemungkinan terkait urutan langkah saat itu (mis. aplikasi perekam sudah terbuka sebelum restart Audiosrv). Dicatat sebagai risiko untuk soak test Lapisan 2; tidak ada perubahan kode.

## Pemasang menyalin DLL sendiri (D37, 2026-11-30)

Build 55c69f4, dari snapshot clean. `MicStudio.exe` dan `MicStudioApo.dll` di Desktop; tidak ada salinan manual ke Program Files.

- `--install` (PowerShell admin): `DLL disalin: …\Desktop\MicStudioApo.dll -> C:\Program Files\MicStudio\MicStudioApo.dll`, lalu pemasangan normal dalam mode bypass.
  - `icacls` folder: `SYSTEM:(OI)(CI)(F)`, `Administrators:(OI)(CI)(F)`, `Users:(OI)(CI)(RX)`, tanpa `(I)`: DACL terlindung, persis `PROGRAM_SDDL`.
  - `icacls` DLL: tiga ACE yang sama, diwarisi `(I)` dari folder.
  - Pemilik DLL: `BUILTIN\Administrators`.
  - Isi folder hanya `MicStudioApo.dll`; tidak ada berkas `.new`.
  - `--status`: `Health check: []`, `Izin DLL: aman`.
- Restart Audiosrv lalu rekam: suara normal.
- Mengganti DLL yang sedang dimuat (DLL di Desktop ditambah satu byte, Voice Recorder merekam, `--install` lagi): gagal dengan `… tidak bisa diganti (Access is denied. (0x80070005)); kemungkinan masih dimuat audiodg: …`. DLL lama tetap (ukuran dan waktu sama), tidak ada `.new` tertinggal. Catatan: Windows melaporkan akses ditolak, bukan sharing violation, saat mengganti image yang sedang dimuat; pesan kita tetap menyebut kemungkinan penyebab dan langkahnya.
- `--uninstall` + restart Audiosrv: registry dipulihkan, COM dicabut, berkas data dihapus; `Test-Path` DLL `True` (sengaja, D37).

- Menimpa DLL yang tidak dimuat (setelah `--uninstall` + restart Audiosrv; `--status`: `[NotInstalled]`, DLL Program Files 1822208 byte, DLL Desktop 1822209 byte): `--install` menghasilkan `DLL disalin`, DLL Program Files menjadi 1822209 byte, tidak ada `.new`, ACE tetap `SYSTEM/Administrators (I)(F)`, `Users (I)(RX)`, pemilik Administrators, `--status` `Health check: []`, `Izin DLL: aman`.

- `--install` lagi dengan isi DLL identik: `DLL dipakai apa adanya`, `already_installed: true`.
- Kembali ke DLL asli: `--uninstall` + restart Audiosrv, DLL asli ke Desktop, `--install`: `DLL disalin`, 1822208 byte; restart Audiosrv, `--status` `Health check: []`, `Izin DLL: aman`. `files_removed` pada pelepasan ini tanpa `guard/apo-guard.json`: wajar, penanda itu ditulis APO saat dimuat (`windows/apo/src/init_guard.rs`), dan di antara pemasangan dan pelepasan itu Audiosrv tidak direstart sehingga APO belum pernah dimuat.

Kesimpulan: semua jalur D37 terbukti di VM: pemasangan pertama, penimpaan DLL yang tidak dimuat, penolakan penggantian DLL yang dimuat, isi identik dipakai apa adanya, dan pelepasan. Belum diuji: exe dijalankan langsung dari `Program Files\MicStudio` (berkas yang sama; jalur kode yang sama dengan isi identik).

## Opsi `--restart-audio` (D38, 2026-11-30)

Build 5de11e0, DLL sama dengan sebelumnya, mulai dari kondisi terpasang.

- `Get-Service Audiosrv -DependentServices`: `AarSvc` dan `AarSvc_<id>` (Agent Activation Runtime), keduanya **Stopped**; jadi tidak ada dependen aktif yang perlu dihentikan/dijalankan ulang di VM ini.
- `--status --restart-audio`: ditolak (`argumen berlebih`) beserta bantuan.
- `--uninstall --restart-audio`: pelepasan normal, lalu `Me-restart layanan audio Windows…` / `Layanan audio sudah berjalan kembali.`; `Audiosrv` dan `AudioEndpointBuilder` Running; `tasklist /m MicStudioApo.dll`: tidak ada proses (DLL dilepas tanpa restart manual).
- Voice Recorder sedang merekam, lalu `--install --restart-audio`: `DLL dipakai apa adanya`, pemasangan, restart berhasil. Voice Recorder menampilkan **"audio disconnected"** dan rekaman harus dilanjutkan manual. `tasklist` tepat setelah perintah: belum ada proses yang memuat DLL (belum ada stream mic setelah restart). Beberapa saat kemudian dan saat merekam lagi: `audiodg.exe` memuat `MicStudioApo.dll`.
- `--install` tanpa opsi (sudah terpasang): mencetak petunjuk, tanpa restart.

Kesimpulan: D38 terbukti di VM. Untuk UI: peringatan sebelum restart harus menyebut bahwa aplikasi yang sedang memakai audio bisa terputus dan mungkin perlu dilanjutkan manual (Voice Recorder tidak menyambung sendiri). Belum diuji: restart dengan layanan dependen yang sedang berjalan.

## Log trace opsional (D39, 2026-11-30)

Build 1fc26c7 (DLL dan exe baru). `--uninstall --restart-audio` lalu `--install --restart-audio`: `DLL disalin` (DLL lama dilepas audiodg oleh restart, jadi penggantian berhasil tanpa langkah manual; D37 + D38 bekerja bersama).

- Tanpa berkas log: setelah merekam, `apo-trace.log` tidak ada, `audiodg.exe` memuat `MicStudioApo.dll`. Build rilis tidak menulis apa pun.
- `New-Item` berkas kosong (PowerShell admin): ACL diwarisi dari `guard`: `SYSTEM (I)(F)`, `Administrators (I)(F)`, `LOCAL SERVICE (I)(M)`, `Users (I)(RX)`. Setelah Voice Recorder dibuka ulang dan merekam, log terisi oleh audiodg (pid sama dengan `tasklist`): `IsInput/OutputFormatSupported` float32 mono 48 kHz `hr=0`, `LockForProcess S_OK ch=1 rate=48000 rust=aktif`, `UnlockForProcess`.
- `Remove-Item` mematikan lagi.

Kesimpulan: D39 terbukti di VM.

## Gagal di tengah dan pemulihan tanpa headset (Lapisan 2 nomor 3 dan 6, 2026-12-01)

Build 1fc26c7 (exe dan DLL). Otomatis lewat `vmrun` dari host: setiap skenario dimulai dengan revert ke snapshot **Clean**, lalu skrip di VM merekam kondisi sebelum dan sesudah (ekspor `MMDevices\Audio\Capture`, `AudioEngine\AudioProcessingObjects`, `reg query` `Classes\CLSID\{c064b6b4-…}`, daftar berkas `ProgramData\MicStudio` dan `Program Files\MicStudio`) dan membandingkan hash-nya. **Headset tidak tersambung ke VM.** UAC aktif (`EnableLUA=1`, `ConsentPromptBehaviorAdmin=5`).

| Skenario | Hasil | Registry (3 ekspor) | Berkas |
| --- | --- | --- | --- |
| B: `--install` elevated, DLL tidak ada di samping exe | `gagal: DLL APO tidak ada …`, exit 1 | identik | identik (tidak ada folder dibuat) |
| A: `--install` tanpa admin (token Basic User, `isAdmin=False`) | `gagal: C:\Program Files\MicStudio: Access is denied. (0x80070005)`, exit 1 | identik | identik |
| R: `--restore-last-good` elevated, tanpa `last-good.mss` | `gagal: cadangan "last-good.mss" tidak ditemukan`, exit 1 | identik | **berbeda**: `ProgramData\MicStudio\backups` dan `guard` (kosong) dibuat |
| (tidak sengaja) `--install` elevated, mic Cloud III tidak ada | `DLL disalin …` lalu `gagal: mic HyperX Cloud III tidak ditemukan`, exit 1 | identik | **berbeda**: DLL tertinggal di `Program Files\MicStudio`, `ProgramData\MicStudio\backups` dan `guard` dibuat |

Temuan:

- Registry tidak pernah berubah pada kegagalan apa pun di atas.
- **Sisa berkas saat gagal sebelum pemeriksaan endpoint.** `cli::install` menjalankan `deploy_dll` dan `secure_dir::prepare` sebelum `install::install` memeriksa endpoint, jadi kegagalan "mic tidak ditemukan" meninggalkan DLL di Program Files (izin aman, tidak terdaftar, tidak dimuat) dan folder data kosong. `--restore-last-good` juga membuat folder data kosong lewat `secure_dir::prepare`. Tidak berbahaya (tidak ada registrasi, ACL sesuai rancangan), tetapi melanggar harapan "gagal tanpa mengubah apa pun". Diperbaiki di D40 (lihat di bawah).
- Cara menjalankan tanpa admin dari `vmrun` (yang selalu elevated, High, session 0): scheduled task S4U `RunLevel Limited` untuk akun admin **tetap** memberi token admin; task S4U untuk akun standar baru tidak berjalan sama sekali; `runas /trustlevel:0x20000` (Basic User) berhasil dan tanpa password.
- Argumen `vmrun runProgramInGuest` yang memuat tanda kutip rusak di jalan; kirim skrip `.ps1` lalu jalankan dengan `-File`.

### Uji ulang setelah D40 (2026-12-01)

Exe baru (pemeriksaan awal sebelum penyalinan DLL; `--restore-last-good` tidak membuat folder data), DLL sama (1fc26c7), tanpa headset, dari snapshot Clean:

| Skenario | Hasil | Registry (3 ekspor) | Berkas |
| --- | --- | --- | --- |
| N: `--install` elevated, DLL ada, mic tidak ada | `gagal: mic HyperX Cloud III tidak ditemukan`, exit 1 | identik | identik (`Program Files\MicStudio` dan `ProgramData\MicStudio` tidak ada) |
| R: `--restore-last-good` tanpa cadangan | `gagal: cadangan "last-good.mss" tidak ditemukan (C:\ProgramData\MicStudio belum ada)`, exit 1 | identik | identik |

Catatan: satu percobaan N pertama gagal di skrip host karena VMware Tools tidak aktif dalam 4 menit setelah revert (sebelumnya selalu < 1 menit); VM kemudian mati. Percobaan ulang normal. Penyebab tidak diketahui.

Akibat D40, `--install` tanpa admin (A) dan tanpa DLL (B) kini gagal di pemeriksaan mic bila headset tidak ada, sehingga hasil A/B di atas (exe lama) tidak lagi mewakili urutan baru. Diulang dengan headset di bawah.

## Lapisan 2 nomor 3 dengan headset (2026-12-01)

Exe dengan D40 (92b8ffc), DLL 1fc26c7. Revert ke Clean, headset Cloud III dipindah ke VM, lalu B, A, C berurutan dalam satu boot (A dan B tidak mengubah apa pun, dibuktikan per langkah). `--status` awal: Cloud III terlihat di endpoint `{57fa6f1c-…}`.

| Skenario | Hasil | Registry | Berkas |
| --- | --- | --- | --- |
| B: DLL tidak ada di samping exe | `gagal: DLL APO tidak ada …`, exit 1 | identik dengan awal | identik |
| A: tanpa admin (`runas /trustlevel:0x20000`, `isAdmin=False`) | `gagal: C:\Program Files\MicStudio: Access is denied`, exit 1 | identik | identik |
| C: key `AudioProcessingObjects\{CLSID}` dibuat lebih dulu dengan ACE tolak `SetValue` untuk Administrators | `DLL disalin …`, lalu `gagal: langkah registrasi COM gagal (Access is denied); rollback berhasil`, exit 1 | `MMDevices\Audio\Capture` (termasuk `FxProperties`) **identik**; key `Classes\CLSID\{…}` tidak ada; key yang ditanam **ikut dihapus** rollback | `install.json` dan `active.json` tidak ada; tersisa `Program Files\MicStudio\MicStudioApo.dll` dan `ProgramData\MicStudio\backups\pre-install.mss` |

Setelah C: ACE tolak dan key dihapus (key sudah tidak ada), `--uninstall` (exit 0, tidak ada yang perlu dibersihkan), `--status`: kedua mic tanpa nilai efek, `Health check: [NotInstalled]`, `Izin DLL: aman`. Dibanding kondisi awal: ketiga ekspor registry **identik**; berkas berbeda hanya pada DLL di Program Files (sesuai D37: `--uninstall` tidak menghapus DLL) dan `pre-install.mss` (sesuai rancangan: cadangan disimpan, pelepas tidak pernah menulis dari snapshot dan hanya memakainya untuk mengetahui endpoint; lihat `install::tests::install_then_uninstall_restores_registry_exactly`).

Kesimpulan: Lapisan 2 nomor 3 **lolos** untuk tiga skenario. Catatan: rollback menghapus key `AudioProcessingObjects\{CLSID}` yang sudah ada sebelum pemasangan (ACE tolak hanya untuk `SetValue`, bukan hapus). Karena key itu memakai CLSID Mic Studio, ini diterima.

## Penanda inisialisasi di audiodg (Lapisan 2 nomor 5, 2026-12-01)

Paket **debug** (D41): `MicStudio.exe` debug, `MicStudioApo-debug.dll` (CLSID debug, log trace selalu aktif), `mic_hold.exe`. Dari snapshot Clean, headset Cloud III di VM, `--install --endpoint {57fa6f1c-…} --restart-audio`. Mic dibuka dengan `mic_hold` (WASAPI shared) lewat `vmrun` (session 0); log trace menunjukkan `LockForProcess ... rust=aktif` dan `UnlockForProcess` dari proses itu.

| Langkah | `apo-guard.json` | Pengamatan |
| --- | --- | --- |
| Satu stream dibuka lalu ditutup | `pending` 0 | `audiodg` sama |
| 5 stream bersamaan (saat terbuka) | `pending` 1, `disabled` false | satu proses audiodg, dihitung sekali (D30) |
| 5 stream ditutup | `pending` 0, `disabled` false | kelima `mic_hold` exit 0 |
| Pemicu `guard\debug-crash-on-open`, buka mic ke-1, 2, 3 | `pending` 1, 2, 3 | tiap kali audiodg berhenti, `mic_hold` gagal; Application log: 3 event 1000 `AUDIODG.EXE`, modul `MicStudioApo-debug.dll`, kode `0xc0000409` (abort) |
| Buka mic ke-4, 5, 6 (pemicu masih ada) | `pending` 3, **`disabled` true** | **tanpa crash**, audiodg baru stabil, `mic_hold` membaca audio normal (APO bypass); `--status`: `APO dinonaktifkan otomatis: true` |
| Hapus pemicu, `--repair` | `pending` 0, `disabled` false | buka mic: exit 0, `tasklist /m`: audiodg memuat `MicStudioApo-debug.dll`; `--status`: `false` |
| **D30**: `mic_hold` terbuka (`pending` 1), lalu `shutdown /r` | setelah restart, sebelum mic dibuka: **`pending` 1** | restart Windows dengan mic terbuka **dihitung sebagai satu crash** (UnlockForProcess tidak dipanggil) |
| `--uninstall --restart-audio` | (folder `guard` dihapus) | `--status`: `NotInstalled`, tanpa nilai efek |

Kesimpulan: penanda inisialisasi bekerja di `audiodg.exe` sesuai rancangan: crash berulang mematikan efek tanpa memutus audio, banyak stream bersamaan tidak dianggap crash, `--repair` memulihkan. Pertanyaan D30 terjawab: restart/shutdown saat mic sedang dipakai dihitung crash, jadi tiga kali berturut-turut (tanpa satu pun penutupan stream yang bersih di antaranya) akan menonaktifkan efek. Butuh keputusan pemilik repo (DECISIONS P8).

Catatan: percobaan pertama berhenti di skrip uji (exit code `Start-Process` tidak terbaca), bukan di Mic Studio; diulang dari Clean.

## Empat uji singkat dengan headset (2026-12-01)

Paket **rilis** (`MicStudio.exe`, `MicStudioApo.dll`, `mic_hold.exe` dengan level RMS per detik dan hitungan paket SILENT). Dari snapshot Clean, headset Cloud III di VM, `--install --endpoint {57fa6f1c-…} --restart-audio`. Mic dibuka dengan `mic_hold` lewat `vmrun`. VM 2 core. Selama uji, pemilik repo bersuara atau memutar musik di dekat mic.

### Mic sunyi: izin mic per aplikasi desktop

Semua tangkapan awal bernilai −inf dBFS, baik sebelum maupun sesudah pemasangan, di session 0 maupun desktop pengguna (scheduled task interaktif, token Limited). Hampir semua paket (sekitar 100 per detik) bertanda `AUDCLNT_BUFFERFLAGS_SILENT`. Izin privasi global dan `NonPackaged` bernilai Allow, endpoint tidak di-mute, volume 100%, dan Voice Recorder di VM merekam normal dari Cloud III (perangkat default). Penyebabnya: Windows 11 versi ini membuat entri per aplikasi `ConsentStore\microphone\NonPackaged\C:#Users#Public#ms#mic_hold.exe` tanpa nilai (aplikasi paket lain bernilai `Prompt`). Selama izin per aplikasi belum diberikan, Windows mengirim paket diam tanpa error. Setelah entri itu diberi `Allow` (hanya di VM), level normal.

Akibat untuk produk: APO tidak terpengaruh, karena berjalan di `audiodg.exe`. Aplikasi tray yang membuka mic sendiri (meter level, uji suara) akan membaca sunyi sampai pengguna memberi izin. UI harus mendeteksi paket SILENT yang terus-menerus dan memberi tahu pengguna, bukan menampilkan meter kosong.

### CPU dan saklar efek

Diukur setelah `Restart-Service Audiosrv` (lihat aliran macet di bawah). `TotalProcessorTime` `audiodg.exe` selama 30 detik saat satu stream terbuka.

| Kondisi | CPU audiodg (satu core) | Level `mic_hold` |
| --- | --- | --- |
| APO, efek mati (`effects_enabled` false) | 3,12% | sekitar −48 dBFS |
| APO, rantai penuh profil Hemat | 3,23% | −50 sampai −150 dBFS (NS dan gate bekerja; −150 saat gate menutup) |
| Tanpa APO (setelah pelepasan) | **tidak valid** | aliran macet setelah 3,3 detik |

Selisih rantai penuh terhadap efek mati sekitar 0,1% satu core. Angka ini angka **VM** (2 core, VMware), bukan angka laptop. Pembanding tanpa APO belum ada: pengukuran sebelum pemasangan juga terganggu aliran macet dan sinyal sunyi. Angka final tetap dari Lapisan 3.

Saklar efek saat stream berjalan (`active.json` diganti, D34): efek mati sekitar −50 dBFS, gain +12 dB aktif −42 sampai −34 dBFS, mati lagi −51 dBFS. Perubahan terlihat dalam selang satu detik pengukuran, tanpa membuka ulang stream. Guard `pending` 0, tanpa crash.

### Cabut-colok USB

Mic dibuka 150 detik (gain +12 dB aktif), lalu pemilik repo memilih **VM → Removable Devices → HyperX Cloud III → Disconnect**, menunggu sekitar 10 detik, lalu **Connect**.

- Stream yang terbuka berhenti dengan `AUDCLNT_E_DEVICE_INVALIDATED` (0x88890004), reaksi normal Windows.
- `audiodg.exe` tetap proses yang sama, tanpa event crash, `apo-guard.json` kembali `pending` 0 (penutupan bersih).
- Setelah sambung ulang: ID endpoint sama, nilai EFX `,7` dan daftar mode utuh, `APO dinonaktifkan otomatis: false`. Stream baru membaca audio normal (sekitar −40 dBFS) dan `tasklist /m` menunjukkan `audiodg.exe` memuat `MicStudioApo.dll`.

Catatan: `pnputil /restart-device` pada perangkat USB HyperX saat stream terbuka tidak menggantikan cabut-colok: Windows menjawab "System reboot is needed" dan perangkat tidak di-restart.

### `--restart-audio` dengan layanan dependen aktif

Dependen `Audiosrv` di VM: `AarSvc` dan instance per pengguna `AarSvc_47b42`. `AarSvc_47b42` dijalankan lebih dulu (`AarSvc` induk tidak bisa dijalankan langsung, wajar untuk templat layanan per pengguna). `--uninstall --restart-audio`: exit 0, laporan `registry_restored: true`, `com_unregistered: true`, berkas data dihapus, "Layanan audio sudah berjalan kembali". Sesudahnya `AudioEndpointBuilder`, `Audiosrv`, dan `AarSvc_47b42` berjalan. `--status`: `NotInstalled`, tanpa nilai efek. Tanpa event crash `audiodg` sepanjang uji.

### Temuan terbuka: aliran Cloud III macet

Aliran capture Cloud III beberapa kali berhenti di tengah stream tanpa error ke aplikasi:
- tiga kali di awal (7,3 s, 3,6 s, dan 1,4 s) setelah `--install --restart-audio`;
- satu kali dengan rantai penuh di detik ke-26. Sesudahnya stream baru tidak menerima frame sama sekali (LockForProcess S_OK, nol frame), padahal mic virtual VMware di `audiodg.exe` yang sama tetap mengalir dan CPU `audiodg` diam. Pulih setelah `Restart-Service Audiosrv`.
- satu kali **tanpa APO** (setelah pelepasan dan restart audio, DLL tidak termuat): macet setelah 3,3 detik.

Banyak stream lain normal, termasuk tiga stream 15 detik berturut-turut, stream 50 detik efek mati dan rantai penuh, dan stream 40 detik untuk ukur CPU. Karena macet juga terjadi tanpa APO, dugaan terkuat adalah passthrough USB VMware atau audio di VM 2 core, bukan APO. Belum terbukti. Perlu dipantau di soak test (Lapisan 2 nomor 4) dan di Lapisan 3 (host tanpa VM).

## Folder pengguna D42 (2026-12-01, build rilis e8a9e46)

Paket rilis (`MicStudio.exe`, `MicStudioApo.dll`) dari snapshot bersih, headset Cloud III tersambung ke VM. Aksi "pengguna" dijalankan sebagai BINTANGH tanpa hak admin (`runas /trustlevel:0x20000`, `IsInRole(Administrator)` = false).

**Validasi SID sebelum apa pun berubah.** `--install --user-sid` dengan `S-1-5-32-544`, `S-1-5-18`, `S-1-5-21-1)(A;;FA;;;WD)` (sisipan SDDL), dan `S-1-5-21-1-2-3-999999` (akun tidak ada): semuanya exit 1, folder `ProgramData\MicStudio` tidak dibuat, `FxProperties` identik dengan sebelumnya.

**Pemasangan.** Tanpa `--user-sid`, pemasang memakai akun token: "Setelan bisa diubah tanpa admin oleh BINTANGH-VM\BINTANGH (…-1001)". Folder `user` milik `BUILTIN\Administrators`; `icacls`: SYSTEM (OI)(CI)(F), Administrators (OI)(CI)(F), LOCAL SERVICE (OI)(CI)(RX), BINTANGH `(RX,WD)` pada folder dan `(OI)(IO)(M)` untuk berkas. `active.json` mewarisi `(I)(M)` untuk BINTANGH. `active.json` lama di folder data tidak ada; health check `[]`.

**Serangan pengguna tanpa admin, semua ditolak:** membuat subfolder, junction `mklink /J`, mengganti nama folder `user`, menulis ke folder data, menulis `install.json`, menulis ke `guard`, mengubah ACL folder `user`. Isi `user` tetap hanya `active.json`.

**Audio (APO di `audiodg.exe`, `mic_hold`, rata-rata RMS per jendela detik):**

| Uji | Sebelum | Sesudah | Arti |
| --- | --- | --- | --- |
| Pengguna menulis +12 dB (temp lalu rename) saat stream berjalan | −53,5 dBFS (efek mati) | −40,8 dBFS | Setelan pengguna diterapkan langsung |
| Kontrol: pengguna menulis −24 dB | −50,3 | −72,4 | Sasaran −24 dB jelas terdengar bila diterapkan |
| Pengguna mengganti `active.json` dengan **hardlink** ke berkas miliknya berisi −24 dB | −49,1 | −49,4 | Hardlink ditolak (efek mati), bukan −24 dB |
| Admin mengganti `active.json` dengan **symlink** ke berkas berisi −24 dB | −49,6 | −49,8 | Symlink ditolak (efek mati), bukan −24 dB |

Per detik, kedua uji link datar dalam ±0,6 dB selama 22 detik. Percobaan pertama memakai sasaran +12 dB; hasilnya tidak bisa disimpulkan karena suara ruangan naik sampai −23 dBFS di tengah rekaman. Karena itu uji diulang dengan sasaran −24 dB dan kontrol positif.

**Pemasangan ulang di atas link.** Setelah hardlink ditanam (`fsutil hardlink list` = 2 nama), `--install` exit 0. Isi berkas sasaran milik pengguna tetap utuh (hash sama), `active.json` kembali menjadi berkas tersendiri (1 nama), efek mati. Setelah symlink, `--install` mengganti tautannya (LinkType kosong), dan sasarannya juga utuh.

**Ganti akun.** `--install --user-sid` untuk akun lain `msd42test` (…-1002) berhasil; BINTANGH tidak bisa lagi menulis (`.active.json.new` ditolak). Setelah `--install` tanpa opsi, BINTANGH bisa menulis lagi.

**Pelepasan.** `--uninstall --restart-audio` exit 0, folder `user` hilang (tersisa `backups`, sesuai rancangan), ekspor `FxProperties` akhir identik dengan awal. Crash `audiodg` 0 sepanjang uji, guard `pending` 0, `disabled` false.

Belum: memeriksa bahwa akun SID sedang login (DECISIONS D42), symlink yang dibuat pengguna sendiri (butuh Developer Mode; di sini dibuat admin), dan aplikasi tray yang menulis berkas ini.

### Catatan lingkungan VM

- **Sesi terkunci = mic sunyi.** Setelah VM tidur lalu bangun, Windows di VM kembali ke layar login. Selama terkunci, semua stream capture (Cloud III maupun mic virtual VMware) hanya menerima paket `AUDCLNT_BUFFERFLAGS_SILENT`, padahal endpoint tidak mute dan izin mic Allow. Setelah login, audio normal kembali. Untuk diagnosis, `vmrun captureScreen` menunjukkan layar guest walau konsol VMware hitam.
- **Jendela VMware ditutup = VM ter-suspend**, lalu headset USB tidak tersambung lagi setelah resume (endpoint absen, `mic_hold` 0x88890004). Headset harus disambungkan ulang lewat VM → Removable Devices.
- **`vmrun start ... gui`** membuat proses VMware mewarisi pipa keluaran, dan PowerShell menunggu selamanya. Jalankan lewat `cmd /c "... >NUL 2>&1"`.

## Jendela Mic Studio menulis setelan (D44, 2026-12-01)

Paket rilis dari snapshot bersih, Cloud III di VM. `MicStudio.exe --install --restart-audio` (admin, SID bawaan BINTANGH), lalu `MicStudioUi.exe` dijalankan di sesi interaktif dengan token terbatas (`runas /trustlevel:0x20000`, pemilik proses BINTANGH). Klik mouse dari host tidak sampai ke dalam VM (VMware mengabaikan input sintetis), jadi jendela dikendalikan dari dalam VM lewat **UI Automation**. Jalurnya sama dengan pembaca layar; untuk itu tombol, tab, item preset, saklar efek, dan tombol profil diberi `accessible-action-default`.

| Langkah lewat jendela | `active.json` | Level mic |
| --- | --- | --- |
| Jendela dibuka | tidak berubah (pemilik Administrators, waktu ubah sama); tampil Flat, efek mati, status hijau "Tersambung" | −56 dBFS |
| Pindah ke layar Noise dan Gate | tidak berubah | – |
| Slider gate ke 0 dB (efek masih mati) | ditulis sekitar 0,3 s kemudian: `gate=true/0`, **pemilik BINTANGH** | −56 dBFS (efek mati) |
| Saklar Efek → aktif | `effects_enabled=true` | **−136 dBFS** (gate menutup penuh) |
| Saklar Efek → mati | `effects_enabled=false` | −56 dBFS |
| Hak dipindah ke akun lain (`--install --user-sid`), lalu pilih preset Siaran | tidak berubah (tetap Voice Boost, pemilik Administrators) | – |
| Hak dikembalikan (`--install`), lalu saklar efek | ditulis lagi (preset Siaran dari memori, pemilik BINTANGH) | – |

Saat ditolak, bilah status kuning menulis "Akun Windows ini tidak diizinkan mengubah setelan. Pasang ulang Mic Studio dari akun ini." Hanya `active.json` yang ada di folder `user`, tanpa berkas sementara yang tertinggal. Pelepasan: exit 0, folder `user` hilang, `FxProperties` identik dengan awal, crash `audiodg` 0.

Temuan (dicatat di D44): selama penulisan ditolak, jendela tetap menampilkan pilihan yang belum tersimpan (misalnya Siaran dan "Efek aktif"), sedangkan APO masih memakai setelan lama; peringatan hanya ada di bilah status.

## Perbaikan review PR #5 (D45) di VM (2026-12-03)

Paket rilis dari commit `fca319e` (cabang `dev-ui-tray`), snapshot Clean, headset Cloud III di VM, `--install --endpoint {57fa6f1c-…} --restart-audio`. Akun pengguna (BINTANGH) dijalankan tanpa admin lewat `runas /trustlevel:0x20000`. Level mic diukur `mic_hold` (RMS dBFS, preset uji `gain_db` 12).

| D45 | Uji | Hasil |
| --- | --- | --- |
| (1) | ACL sesudah pemasangan | `user\` dilindungi (tidak mewarisi), hanya BINTANGH yang bisa mengubah; `guard\` hanya LOCAL SERVICE yang menulis; `backups\` dan `install.json` dibaca Users. Lolos |
| (1) | Pengguna menanam hardlink `user\planted.txt` ke berkas miliknya, lalu `--install` ulang | ACL target tidak berubah (SDDL sama), isi utuh. Lolos |
| (1) | Admin menanam hardlink di `user\` ke berkas milik admin (DACL dilindungi, hanya SYSTEM dan Administrators), lalu `--repair` | ACL target tidak berubah. Lolos |
| (2) | Mic terbuka dengan +12 dB, pengguna menghapus `active.json`, lalu menulis JSON rusak, lalu menulis lagi +12 dB | -41,9 → **-54,2** (hilang) → **-54,0** (rusak) → **-41,9** (diperbaiki, tanpa membuka ulang). Guard `pending` 1 saat terbuka, `disabled` false, tanpa crash. Lolos |
| (2) | Mic **dibuka** saat `active.json` rusak, lalu berkas diperbaiki | stream normal +12 dB: -42,8; dibuka saat rusak: **-54,7**; sesudah diperbaiki: **-42,7** (tanpa membuka ulang). Log trace: satu `LockForProcess rust=aktif` per stream. Lolos |
| (3), (6) | `--install --user-sid` akun lain (`msd46test`), lalu jendela dibuka sebagai BINTANGH | membaca `active.json` ditolak (Access is denied); bilah status: "Akun Windows ini tidak diizinkan mengubah setelan. Minta admin memasang ulang Mic Studio untuk akun ini (MicStudio.exe --install --user-sid <SID akun ini>)." Lolos |
| (5) | `active.json` dibuka tanpa berbagi hapus oleh proses lain, lalu `--uninstall --restart-audio` | exit 0, registry dan COM bersih, audio di-restart, `user\` tertinggal dengan peringatan. Lolos, tetapi peringatan menyebut sebab yang salah: "The directory name is invalid (os error 267)". Sebab sebenarnya adalah berkas sedang dipakai: `remove_user_dir` mencoba `remove_dir` sesudah `remove_file` gagal, lalu melaporkan galat yang kedua. Diperbaiki sesudah uji ini: galat `remove_file` yang dilaporkan |
| (4) | Terpasang, folder data dihapus, lalu `--repair` | exit 1, "Mic Studio belum terpasang (C:\ProgramData\MicStudio belum ada)", folder tidak dibuat. Lolos |
| (4) | Lanjut `--uninstall --restart-audio` | exit 0, folder data tidak dibuat, COM terhapus, ekspor `FxProperties` identik byte per byte dengan sebelum pemasangan. Lolos |

Temuan sampingan, belum dipastikan: sesudah `--uninstall --restart-audio`, `--install` **tanpa** `--restart-audio` tidak memberi efek pada stream baru (dibuka sesudah pemasangan). Level tetap sekitar -58,6 dBFS sebelum dan sesudah berkas diperbaiki; log trace belum aktif pada percobaan itu. Dengan restart Audiosrv, efek berlaku. Pemasang sudah mencetak petunjuk restart bila opsi itu tidak dipakai; UI nanti sebaiknya selalu menawarkan restart.

Catatan: jendela untuk akun yang ditolak menampilkan model bawaan (preset Voice Boost terpilih, Efek mati), karena berkas tidak bisa dibaca.

## Tray, layar Status/Cadangan (D46), dan revert D44 di VM (2026-12-03)

Paket dan VM sama dengan bagian D45 di atas. `MicStudioUi.exe` dijalankan tanpa admin (`runas /trustlevel:0x20000`) di sesi interaktif. Klik dan menu dikendalikan lewat UI Automation dan `SendInput` dari skrip di VM; layar diambil dengan `vmrun captureScreen`.

| Langkah | Hasil |
| --- | --- |
| (a) Jendela ditutup, `MicStudioUi.exe` dijalankan lagi | jendela muncul lagi di proses yang sama (satu PID), instance kedua keluar. Lolos |
| (b) Menu tray | baris status abu-abu, 9 preset (radio pada preset aktif, tanpa tanda untuk preset kustom), Efek aktif ✓, Mulai bersama Windows, Buka Mic Studio (tebal, default), Keluar. Lolos |
| (b) Pilih Siaran dari menu | `active.json` menjadi Siaran, jendela ikut berubah, tooltip "Mic Studio: Efek aktif: Siaran". Lolos |
| (b) Efek aktif dua kali | `effects_enabled` false lalu true. Lolos |
| (b) Mulai bersama Windows | nilai Run `MicStudio = "C:\Users\Public\ms\MicStudioUi.exe" --autostart`, menu menampilkan ✓. Lolos |
| (c) Explorer di-restart | ikon kembali dengan tooltip yang benar. Lolos |
| (d) Jendela ditutup | proses tetap di tray, working set 42,5 → 37,6 MB. Lolos |
| (e) Status: sehat | empat baris hijau, "Semua pemeriksaan lolos". Lolos |
| (e) Status: perangkat USB Cloud III dinonaktifkan (`Disable-PnpDevice`, setara dicabut) | baris kuning "Mic Cloud 3 tidak terhubung" dengan ID endpoint. Lolos |
| (e) Status: guard `disabled` true | baris merah "Efek dinonaktifkan otomatis" dengan petunjuk `--repair`; sesudah `--repair` kembali hijau. Lolos |
| (e) Cadangan | "Sebelum pemasangan (dikunci)", jam lokal benar. `last-good` tidak ada karena belum pernah dibuat (lihat temuan) |
| (f) Akun ditolak (`--install --user-sid` akun lain), klik Podcast di jendela | tampilan kembali ke Siaran (setelan di berkas), bilah status kuning menyebut akun ditolak; berkas tidak berubah. Lolos (D44) |
| (g) VM di-restart, pengguna login | `MicStudioUi.exe --autostart` mulai sekitar satu menit sesudah Explorer (penundaan startup Windows ditambah penundaan aplikasi), hanya ikon tray, tanpa jendela, 25,9 MB. Lolos |
| Keluar (dengan jendela terbuka, dan pada proses `--autostart` yang belum pernah membuka jendela, 12,8 MB) | proses keluar, `active.json` tidak berubah (efek tetap berjalan). Lolos |

Temuan:

- `last-good.mss` tidak pernah dibuat: `BackupStore::mark_last_good` ada di crate `backup`, tetapi belum dipanggil oleh pemasang maupun UI. `--restore-last-good` dan layar Cadangan karena itu belum berguna.
- Kartu perangkat di sidebar tetap menulis "HyperX Cloud 3 · Efek aktif" saat headset dinonaktifkan; hanya layar Status yang memperbarui keadaan. (Sebagian diperbaiki 2026-12-03, lihat bagian headset kedua: kartu kini ikut pemeriksaan Status, belum seketika.)
- Tooltip ikon tray bisa menutupi sebagian menu, karena tooltip muncul saat kursor masih di atas ikon. Ini perilaku bawaan Windows, hanya kosmetik.
- Butir menu tray (menu Win32) tidak terlihat oleh UI Automation di VM ini, jadi uji menu memakai klik koordinat.

## Noise suppression di audiodg (D8) dan uji ulang pesan 267 (2026-12-03)

Paket sama dengan dua bagian di atas (`MicStudioApo.dll` rilis yang memuat salinan `third_party/nnnoiseless`, `MicStudio.exe` dari commit 1a818a8). Mic Studio masih terpasang dari uji tray; guard `pending` 0.

**D8.** Satu stream `mic_hold` 52 detik. Akun tanpa admin menulis `active.json` empat kali saat stream berjalan: gain +12 dB, blok lain mati, lalu noise suppression (profil Hemat, kekuatan 1,0) bergantian mati dan hidup. Ruangan sunyi, tanpa suara bicara, jadi yang terukur hanya derau latar.

| Rentang | NS | RMS |
| --- | --- | --- |
| 3–11 s | mati | −42,2 dBFS |
| 16–24 s | hidup | −88,5 dBFS (turun bertahap: −65 → −88 → −102 dalam 10 detik pertama) |
| 29–37 s | mati | −41,8 dBFS |
| 42–50 s | hidup | −102,8 dBFS (langsung, sekitar 1 detik) |

- crash audiodg baru 0, guard `pending` 0 `disabled` false;
- `apo-trace.log`: `LockForProcess S_OK ch=1 rate=48000 rust=aktif`, tanpa kegagalan;
- audiodg sesudah 45 detik: private 7,7 MB, CPU 0–1,6 % (VM, angka relatif).

Belum diuji: mutu suara bicara dengan NS hidup (butuh orang berbicara ke mic), stream yang berpindah thread, dan profil Kualitas (masih fallback ke RNNoise).

**Pesan 267.** Fase `d45-lock` diulang: `active.json` dibuka tanpa izin hapus, lalu `--uninstall --restart-audio`. Peringatan kini menyebut sebab yang benar: "being used by another process. (os error 32); delete it manually as admin". Exit 0, registry dipulihkan, COM dilepas. Sesudah kunci dilepas, `--uninstall` kedua menghapus `user\`; `FxProperties` identik dengan awal, crash 0.

Keadaan VM sesudahnya: Mic Studio dilepas (tersisa `backups`, sesuai rancangan). Nilai `HKCU\...\Run\MicStudio` dari uji tray masih ada, karena pelepas tidak menyentuh HKCU.

## Headset kedua: Apple EarPods USB-C (2026-12-03)

Paket sama dengan bagian di atas. EarPods (`USB\VID_05AC&PID_110B`, driver kelas audio USB bawaan Windows) dan Cloud III sama-sama tersambung ke VM. Skrip: `guest-mic2.ps1` (scratchpad, tidak di repo).

Endpoint capture yang aktif:

| Endpoint | Format perangkat | FxProperties sebelum pemasangan |
| --- | --- | --- |
| EarPods `{c5afdda6-…}` | mono, 48 kHz, 24-bit | `{d04e05a6-…},0`, `{b725f130-…},10`, daftar mode `,5` dan `,6`, tanpa `,7` |
| Cloud III `{57fa6f1c-…}` | mono, 48 kHz, 24-bit | daftar mode `,7` |
| Mic virtual VMware `{5279508c-…}` | stereo, 44,1 kHz, 16-bit | daftar mode `,5` |

| Langkah | Hasil |
| --- | --- |
| Level EarPods tanpa Mic Studio | −32,6 dBFS (ruangan sama; jauh di atas Cloud III yang sekitar −54) |
| `--install --endpoint <EarPods> --restart-audio` | exit 0, mode bypass; `--status`: CLSID kita di EarPods (`,7` dan daftar mode `,7`), Cloud III dan mic VMware tidak berubah, health check kosong |
| `apo-trace.log` | `Initialize S_OK` dengan endpoint EarPods, format float32 mono 48 kHz, tanpa kegagalan |
| Gain +12 dB (akun tanpa admin menulis `active.json`) | −32,6 → −20,1 dBFS. Lolos |
| NS hidup 40 detik dalam stream yang sama | rata-rata sekitar −37 dBFS, naik-turun antara −26 dan −61 dBFS; dimatikan lagi −19,4 dBFS. Lihat temuan |
| `active.json` dihapus saat stream berjalan | kembali ke level mentah −32,3 dBFS (efek mati, fail-open) |
| Jendela dan layar Status | berjalan; semua pemeriksaan hijau. Lihat temuan |
| `--uninstall --restart-audio` | exit 0; `FxProperties` ketiga endpoint identik byte per byte dengan sebelum pemasangan; crash audiodg 0, guard `pending` 0 sepanjang uji |

Temuan:

- **Teks perangkat ditanam di UI.** Kartu di sidebar menulis "HyperX Cloud 3 · USB, mono, 48 kHz", dan layar Status menulis "APO installed on Cloud 3" serta tombol "Reset Cloud 3 device", padahal APO terpasang di EarPods. Nama dan format sebaiknya dibaca dari endpoint di `install.json`. **Diperbaiki dan terbukti di VM pada hari yang sama:** kartu dan layar Status kini memakai nama endpoint di `install.json` (`health::installed_device_name`). Kartu menampilkan "Headset Microphone (EarPods) · Connected"; Status: "APO installed on Headset Microphone (EarPods)". Saat EarPods dinonaktifkan (`Disable-PnpDevice`) lalu Check again ditekan, kartu menjadi "Mic not connected · Plug in the headset". Kartu diperbarui saat pemeriksaan berjalan (jendela dibuka atau Check again), belum seketika saat perangkat dicabut. Baris format ("USB, mono, 48 kHz") dihapus karena tidak dibaca dari perangkat. Pelepasan sesudahnya: `FxProperties` ketiga endpoint identik, crash 0.
- **NS di EarPods tidak setenang di Cloud III.** Pada Cloud III, derau latar turun rata ke sekitar −100 dBFS. Pada EarPods, level hanya turun sekitar 16 dB dan naik-turun. Penyebabnya belum diketahui: bisa suara di dekat EarPods yang dikenali RNNoise sebagai suara bicara, atau sifat derau EarPods yang jauh lebih keras. Perlu didengarkan atau direkam dengan alat uji.
- Pemilihan otomatis tanpa `--endpoint` tidak diuji ulang, karena dengan Cloud III tersambung hasilnya hanya memasang ulang ke Cloud III (sudah tercakup tes `select_endpoint`).
- Belum diuji: mic dengan format lain (mic VMware stereo 44,1 kHz 16-bit tersedia di VM) dan driver yang sudah memakai slot `,7` sendiri.

## Mic generik (D48) di VM (2026-12-03)

`MicStudio.exe` baru (pemilihan mic default Windows), DLL sama. Tiga mic capture aktif: EarPods, Cloud III, dan mic virtual VMware (stereo, 44,1 kHz, 16-bit). Perangkat dinonaktifkan dengan `Disable-PnpDevice` untuk mengganti mic default.

| Langkah | Hasil |
| --- | --- |
| `--install --restart-audio` tanpa `--endpoint`, tiga mic aktif | Windows memakai EarPods sebagai default (dicek dengan `mic_hold` tanpa id); `install.json` mencatat EarPods. Lolos |
| Cloud III dan EarPods dinonaktifkan; `--install` tanpa `--endpoint` | default berpindah ke mic VMware, pemasang memilihnya. Lolos |
| Mic VMware dengan efek aktif (+12 dB di `active.json`) | `apo-trace.log`: `IsInputFormatSupported req=float/2ch/44100Hz -> APOERR_FORMAT_NOT_SUPPORTED`, tanpa `LockForProcess`; stream `mic_hold` tetap terbuka 15 detik (exit 0), crash audiodg 0 |
| Semua mic dinonaktifkan; `--install` | exit 1, "no active default microphone; pick one with --endpoint"; folder data dan CLSID tidak berubah. Lolos |
| Semua perangkat diaktifkan lagi | `FxProperties` ketiga mic identik dengan sebelum uji EarPods; crash 0 |

Batas uji: mic VMware mengirim senyap total (−inf dBFS) dengan maupun tanpa Mic Studio, jadi uji ini membuktikan stream tetap berjalan saat format ditolak, tetapi tidak bisa membuktikan isi audio lewat utuh. Perlu diulang dengan mic stereo yang benar-benar menangkap suara (mis. mic array laptop).

Temuan: saat format ditolak, `--status` dan layar Status tetap "semua lolos", padahal efek tidak pernah berjalan di mic itu. Health check belum tahu format mic (P9).

## Semua format mic diproses (D49) di VM (2026-12-03)

DLL dan `MicStudio.exe` baru: rantai tetap mono 48 kHz, format lain disesuaikan di `dsp_core::adapt` (gabung kanal, resampling polifase, salin ke semua kanal). Format EarPods diubah lewat panel Sound (Advanced, "1 channel, 24 bit, 44100 Hz") untuk mendapat mic 44,1 kHz bersinyal, lalu dikembalikan ke 48 kHz.

| Mic dan format | Hasil |
| --- | --- |
| Mic VMware, stereo 44,1 kHz | `IsInputFormatSupported 2ch/44100Hz -> basis S_OK`, `LockForProcess S_OK ch=2 rate=44100 rust=aktif` (sebelumnya ditolak); stream berjalan, crash 0. Mic ini senyap, jadi level tidak terukur |
| EarPods, mono 44,1 kHz | `LockForProcess ch=1 rate=44100 rust=aktif`. Gain +12 dB hidup/mati bergantian tiap 6 detik: rata-rata hidup −18,3, mati −30,3 dBFS (selisih 12,0 dB; per pasang 8–16 dB karena derau EarPods tidak stabil). Crash 0, guard `pending` 0 |
| Cloud III, mono 48 kHz (regresi jalur lama) | hidup −42,5 sampai −43,4, mati −54,3 sampai −54,9 dBFS: selisih 12 dB di keempat pasang. Crash 0 |
| Pelepasan | `FxProperties` ketiga mic identik dengan awal, crash 0 |

Belum diuji di VM saat itu: NS di jalur 44,1 kHz, mic stereo bersinyal, rate 16/96 kHz di perangkat sungguhan, dan `capture_format`. Tiga di antaranya diuji di bagian berikut.

## Format mic di Windows, NS di 44,1 kHz, dan 96 kHz (2026-12-03)

`--status` kini mencetak format tiap mic dari `WinPlatform::capture_format` (`PKEY_AudioEngine_DeviceFormat`). Panel Sound (Advanced) Cloud III menawarkan 1 kanal 16/24 bit pada 44,1, 48, dan 96 kHz; EarPods hanya 44,1 dan 48 kHz. Tidak ada mic di VM yang menawarkan 16 kHz.

| Uji | Hasil |
| --- | --- |
| `capture_format` vs registry | Mic VMware `44100 Hz, 2 ch`, Cloud III `48000 Hz, 1 ch`, EarPods `48000 Hz, 1 ch`: sama dengan isi blob di registry. Setelah format Cloud III diubah lewat panel Sound, `--status` langsung membaca `96000 Hz, 1 ch` lalu `44100 Hz, 1 ch`. Health check `[]` saat terpasang di 44,1 kHz |
| Cloud III 96 kHz | `LockForProcess S_OK ch=1 rate=96000 rust=aktif`. Gain +12 dB bergantian tiap 6 detik: hidup −42,8/−42,3/−44,5/−41,4, mati −53,9/−56,2/−55,3/−53,0 dBFS (rata-rata selisih 11,9 dB). NS (gain +12 dB tetap): mati −42,5, hidup −94,1 lalu −102,3 dan −105,7, mati lagi −42,1 dBFS dalam stream yang sama. Crash 0 |
| Cloud III 44,1 kHz | `LockForProcess S_OK ch=1 rate=44100 rust=aktif`. NS: mati −41,7, hidup −90,8 lalu −98,0 dan −98,7, mati lagi −41,9 dBFS. Gain bergantian: hidup −41,8/−41,0/−41,2/−42,9, mati −52,8/−52,9/−54,7/−54,6 dBFS (rata-rata 11,6 dB). Crash 0 |
| Pelepasan | `FxProperties` Cloud III hanya kehilangan nilai Mic Studio. Satu nilai baru `{1da5d803-…},5 = 0` (Disable_SysFx, "audio enhancements" aktif) ditulis panel Sound saat OK ditekan, bukan oleh Mic Studio (EarPods mendapat nilai yang sama pada uji 44,1 kHz sebelumnya). Format Cloud III dikembalikan ke 48 kHz/24-bit |

Sinyal Cloud III di VM hanya derau ruangan (tidak ada suara bicara), jadi NS di sini membuktikan penekanan derau di 44,1/96 kHz, bukan kualitas suara bicara. Belum diuji: rate 16 kHz (tidak ada perangkat yang menawarkannya; tes unit `adapt::tests::every_format_applies_gain_without_underflow` mencakupnya) dan mic stereo bersinyal (lihat bagian berikut).

## Mic stereo bersinyal: mic VMware tersambung ke host (2026-12-03)

Mic VMware senyap karena kartu suara VM tidak tersambung ke host (`sound.startConnected = "FALSE"`). Atas izin pemilik repo, kartu suara disambungkan sementara (`vmrun connectNamedDevice ... sound`), sehingga mic default host masuk ke VM sebagai mic stereo 44,1 kHz 16-bit. Setelah uji diputus lagi (`disconnectNamedDevice`); pengaturan host tidak diubah.

| Uji | Hasil |
| --- | --- |
| Level tanpa Mic Studio | −71,4 dBFS rata-rata, `silent=0` (sebelumnya −inf). Level derau host naik turun lebar (−153 sampai −44 dBFS per detik) |
| APO | `LockForProcess S_OK ch=2 rate=44100 rust=aktif` di kelima stream, crash 0, guard `pending` 0 |
| Gain +12 dB bergantian tiap 6 detik | hidup −53,3/−64,4/−60,9/−62,3, mati −75,0/−68,9/−76,5/−71,3 dBFS: rata-rata selisih 12,7 dB, per pasang 4,5–21,7 dB karena derau host tidak stabil |
| NS (gain +12 dB tetap) | mati sekitar −60 dBFS. Hidup: derau tetap turun ke −98 sampai −108,5 dBFS (detik 12–21); bunyi sesaat dari ruangan host sesudahnya tetap lewat (−53 sampai −75 dBFS). Mati lagi −58,1 dBFS |
| Pelepasan | `FxProperties` ketiga mic identik dengan sebelum pemasangan, crash 0 |

Batas: sinyal dari host kemungkinan mono yang disalin ke dua kanal, jadi uji ini membuktikan jalur stereo (gabung kanal, resampling 44,1 kHz, salin balik) dengan sinyal nyata, bukan perilaku pada dua kanal yang berbeda isinya (dicakup tes unit). `mic_hold` hanya mengukur RMS gabungan, tidak memeriksa kesamaan kanal di perangkat.

## Sleep/resume dan cold boot di VM (2026-12-03)

Mic Studio dipasang di Cloud III (48 kHz) dengan `user/active.json` gain +12 dB. Yang diuji adalah gain APO dari berkas itu. Penerapan ulang gain mic Windows (IAudioEndpointVolume) setelah resume belum ada di aplikasi (PROGRESS, "Belum dikerjakan"), jadi tidak diuji.

Cara ukur: gain hidup/mati bergantian tiap 6 detik (fase `ab`). Peralihan terjadi sekitar 3 detik setelah jadwal (runas ditambah interval pantau 500 ms), jadi rata-rata diambil dari detik ke-4 sampai ke-7 tiap segmen. Jendela lama (detik 2–5) mencampur dua keadaan dan memberi angka sekitar 7,6 dB pada data yang sama.

| Keadaan | Hasil |
| --- | --- |
| Sebelum tidur | hidup −41,0/−42,7/−42,4/−42,8, mati −53,7/−54,8/−54,8/−54,1 dBFS: 12,1 dB rata-rata (per pasang 11,3–12,7). Crash 0, `pending` 0 |
| Tidur | Guest hanya mendukung Standby S1 (`powercfg -a`: S2, S3, hibernate, dan S0 tidak didukung firmware VM). Saat guest masuk S1, VMware men-suspend seluruh VM ke disk, sehingga timer bangun guest tidak bisa membangunkannya; VM dilanjutkan dengan `vmrun start`. Windows di guest mencatat "The system has returned from a low power state" (tidur 14:45:18Z, bangun 14:48:14Z) |
| Stream terbuka melewati tidur | `mic_hold` berjalan sampai tidur, lalu sesudah resume berhenti dengan `AUDCLNT_E_DEVICE_INVALIDATED` (0x88890004) karena headset USB terlepas. APO menutup bersih (`UnlockForProcess`), crash 0, `pending` 0 |
| USB sesudah resume | VMware mengembalikan Cloud III dan EarPods ke host ("Disconnecting missing device") dan tidak menyambungkannya lagi; pemilik repo menyambungkan ulang lewat menu VM. Ini perilaku USB passthrough VMware, bukan Mic Studio |
| Sesudah resume (headset disambung ulang) | hidup −44,1/−44,8/−43,6/−43,4, mati −56,2/−54,6/−54,2/−55,0 dBFS: 11,0 dB rata-rata (per pasang 9,8–12,1; plateau per detik sekitar −43,5 lawan −55). Crash 0, `pending` 0 |
| Cold boot | `vmrun stop soft` lalu `start`. Crash 0, `pending` 0. Headset lagi-lagi tidak tersambung otomatis; health check melaporkan `EndpointAbsent` dengan benar sampai headset disambung ulang, lalu `[]` |
| Sesudah cold boot | Percobaan pertama tidak terpakai: mic senyap digital (−inf) 20 detik pertama setelah USB tersambung, dan runas pertama setelah boot lambat (jeda sampai 18 detik), jadi peralihan meleset. APO sudah aktif (`LockForProcess S_OK ch=1 rate=48000 rust=aktif`). Ulangan: hidup −42,5/−41,0/−41,5/−42,0, mati −55,5/−51,7/−53,7/−52,5 dBFS: 11,6 dB rata-rata (per pasang 10,5–13,0). Crash 0 |
| Pelepasan | `FxProperties` ketiga mic identik dengan ekspor bersih sesudah pelepasan sebelumnya (06:16), crash 0, folder data hanya berisi `backups` |

Batas: VM tidak punya S3 atau Modern Standby, dan USB passthrough terlepas saat VM di-suspend, jadi ini bukan tidur laptop yang sesungguhnya. Di laptop (Lapisan 3), headset USB biasanya tetap terhubung atau dienumerasi ulang oleh Windows sendiri; uji itu perlu diulang di sana. Senyap 20 detik setelah USB tersambung sejalan dengan temuan lama "mic diam setelah pemasangan" dan juga perlu diamati di laptop.

## Nama MicStudio, shortcut, dan preset Flat (2026-12-04)

Build b686ee4 ditambah perbaikan preset Flat. Headset kini masuk ke VM sendiri saat VM menyala: `.vmx` (enkripsi parsial, entri biasa berlaku) diberi `usb.autoConnect.device0 = "0x03f0:0x089d"` saat VM mati. Selama VM berjalan, headset tidak tersedia di host.

| Uji | Hasil |
| --- | --- |
| Cold boot dengan sambung otomatis | Cloud III `OK` di guest tanpa sambung ulang manual |
| Mic tanpa pengguna login | Setelah cold boot tanpa login, `mic_hold` lewat vmrun membaca senyap digital (−inf) 50 detik walau APO termuat (`LockForProcess`). Setelah pengguna login, sinyal normal. Uji audio di VM harus menunggu login |
| `--install --endpoint` Cloud III | DLL dan `MicStudioUi.exe` disalin ke `Program Files\MicStudio`; `MicStudio.lnk` dibuat di Start menu semua pengguna (target salinan Program Files, folder kerja dan ikon dari exe itu, deskripsi "MicStudio"). Pemilik folder, kedua berkas, dan shortcut: Administrators; pengguna biasa tidak punya hak tulis. Nama COM dan APO "MicStudio APO". `FileDescription`/`ProductName` kedua exe "MicStudio". Health check `[]`, crash 0 |
| Gain +12 dB A/B (setelah login) | hidup −43,1/−42,7/−43,2/−43,3, mati −55,2/−55,2/−55,1/−55,3 dBFS: 12,1 dB rata-rata. Crash 0, `pending` 0 |
| Pasang ulang berkas sama | `--uninstall` menghapus shortcut; `--install` lagi: DLL dan jendela "used as is", shortcut dibuat lagi |
| Windows Search "MicStudio" | Shortcut "MicStudio" muncul di Apps. Tetapi hasil teratas adalah `MicStudioUi.exe`, dan `MicStudio.exe` serta `MicStudioApoHarness.exe` juga muncul: indeks Windows Search memuat salinan lepas di `C:\Users\Public\ms` (folder di bawah `C:\Users` diindeks). Salinan di Program Files tidak diindeks. Pada pengguna sungguhan, folder unduhan berisi `MicStudio.exe` dan `MicStudioUi.exe` akan menimbulkan entri yang sama |
| Buka lewat shortcut | Proses `C:\Program Files\MicStudio\MicStudioUi.exe`, judul "MicStudio", kartu perangkat "Microphone (HyperX Cloud III)", Effects on |
| Preset Flat | Ukuran jendela tetap 1040×680 saat berganti Voice Boost, Flat, Broadcast, Flat (UI Automation). Di host, build lama mengecil 1300→1125 px saat Flat, build baru tetap 1300 px |
| `--uninstall` | Shortcut dihapus ("Start menu shortcut removed."), `FxProperties` kedua mic identik dengan sebelum pemasangan, data hanya `backups`, DLL dan `MicStudioUi.exe` tetap di Program Files (D37), crash 0 |

Sebab preset Flat mengecilkan jendela: Flat tidak punya band, jadi baris kartu band (`for` kosong di `HorizontalLayout`) punya lebar maksimum 0 di Slint. Batas itu merambat ke jendela, yang lalu dipaksa ke `min-width` 900 px. Perbaikan: pengisi `horizontal-stretch: 1` saat daftar kartu kosong.

## Cabut-colok berulang dan CPU audiodg (2026-12-04)

VM 2 CPU logis, Cloud III 48 kHz mono, build b686ee4 (APO sama dengan dad2001). Skrip `guest-l2.ps1` (scratchpad, tidak di repo).

**CPU `audiodg`** (persen satu core, waktu CPU proses selama 60 detik stream `mic_hold` terbuka, tiga kali per keadaan, efek mati dan rantai penuh diselang-seling):

| Keadaan | Per run | Rata-rata | Level mic |
| --- | --- | --- | --- |
| Mic Studio tidak terpasang (efek bawaan Windows, Voice Clarity, aktif) | 26,97 / 27,91 / 28,22 | 27,70% | sekitar −150 dBFS (derau ruangan ditekan Voice Clarity) |
| Terpasang, efek mati | 26,22 / 23,33 / 22,48 | 24,01% | −55 dBFS |
| Terpasang, rantai penuh Hemat (HP 80 Hz, RNNoise, gate, EQ 3 band, kompresor, limiter) | 25,33 / 23,64 / 24,14 | 24,37% | −157 dBFS (derau ditekan, gate tertutup: rantai aktif) |

Selisih rantai penuh terhadap efek mati 0,36 poin, lebih kecil dari sebaran antar-run (sekitar ±2 poin). Jadi biaya rantai Hemat tidak terukur di atas derau VM; sebagian besar CPU `audiodg` di VM adalah beban mesin audio dan USB virtual, bukan APO. Dengan Mic Studio terpasang, `audiodg` memakai sekitar 3,7 poin lebih sedikit daripada tanpa Mic Studio, karena Voice Clarity tidak lagi berjalan. Memori kerja `audiodg` 19,3 MB (terpasang) lawan 24,2 MB (tanpa). Sejalan dengan benchmark laptop (0,84% tenggat), tetapi angka final gerbang "CPU < 2% di profil Hemat" tetap diukur di laptop (Lapisan 3). Crash 0, `pending` 0.

**Cabut-colok berulang.** Percobaan pertama memakai `pnputil /restart-device` pada perangkat USB induk, tetapi edisi Windows di VM menolak perintah itu ("This command is not supported on this OS product"); 20 siklus itu tidak sah. Percobaan kedua (`Disable-PnpDevice` pada perangkat USB induk saat stream terbuka) gagal di semua siklus dengan "Generic failure", sebabnya tidak diketahui (VM baru di-boot ulang); juga tidak sah, tetapi crash 0. Pemeriksaan terpisah sesudahnya: menonaktifkan fungsi audio (`MEDIA`) maupun `USB Composite Device` berhasil, endpoint mic hilang dan kembali dalam 1 detik.

Percobaan ketiga, sah, 20 siklus. Tiap siklus: (a) stream `mic_hold` terbuka, sesudah 3 detik perangkat USB induk (`USB Composite Device` Cloud III) dinonaktifkan lalu diaktifkan lagi selagi stream berjalan, seperti headset dicabut di tengah panggilan; (b) sesudah stream selesai, perangkat dinonaktifkan lagi (endpoint diperiksa hilang) lalu diaktifkan; (c) setelah endpoint kembali, stream baru 10 detik diukur.

| Hasil | Nilai |
| --- | --- |
| Nonaktif saat stream terbuka | 20 dari 20 berhasil, `mic_hold` keluar normal (exit 0, tanpa galat) |
| Nonaktif saat diam, endpoint hilang | 20 dari 20 |
| Endpoint kembali | 1 detik di semua siklus |
| Level sesudah kembali (gain +12) | −40,8 … −43,2 dBFS (tanpa efek sekitar −55): efek tetap aktif |
| PID `audiodg` | 4548 sepanjang uji (tidak di-restart) |
| Crash `audiodg` | 0 |
| Guard | `pending` 0, `disabled` false; health check `[]` |

Batas: menonaktifkan perangkat lewat PnP tidak sama dengan cabut fisik (surprise removal). Cabut fisik dengan stream terbuka tetap diuji di PC utama (Lapisan 3).

## Geser titik EQ dengan Mic Studio terpasang (2026-12-04)

UI build dad2001 (`MicStudioUi.exe` rilis) dijalankan di sesi pengguna VM, input mouse dikirim dari dalam guest (`SetCursorPos`/`mouse_event`), layar 1024×768. Skrip `guest-eq.ps1` (scratchpad).

| Langkah | Hasil |
| --- | --- |
| Pilih preset Voice Boost | `active.json` ditulis dengan 3 band EQ preset |
| Geser titik 3,5 kHz (+2,5 dB) ke kiri atas | Kurva, tooltip, dan kartu Band 3 menjadi 1,5 kHz +11,7 dB; subjudul "Preset Voice Boost (edited)."; tombol Reset aktif; `active.json` berisi `freq_hz` 1500, `gain_db` 11,7 dalam 1 detik |
| Reset | EQ kembali ke nilai preset (3,5 kHz +2,5 dB); ambang gate yang diubah sebelumnya (−90 dB) tetap, sesuai rancangan (Reset hanya EQ dan high-pass); tombol Reset kembali nonaktif |
| Efek ke audio | Gate Voice Boost (−50 dB) menutup derau ruangan, jadi level awal tidak bisa dipakai (−69 lalu −92 dBFS). Ambang gate diturunkan lewat slider ke −90 dB. Titik 300 Hz digeser ke 100 Hz +11,9 dB, diukur, lalu Reset, dua kali: −60,2 / −60,1 dBFS (digeser) lawan −63,1 / −62,9 dBFS (Reset). Selisih sekitar 3 dB berulang, jadi perubahan dari UI sampai ke APO. Kecil karena sinyalnya derau ruangan, bukan suara |

Catatan: sesudah diedit, preset Voice Boost di daftar tidak lagi tersorot (preset tidak sama persis dengan bawaan).

## Pelepasan akhir (2026-12-04)

`--uninstall --restart-audio`: exit 0, registry dipulihkan dan COM dihapus, shortcut Start menu dihapus, `install.json`, guard, dan `user\active.json` dihapus, data tersisa hanya `backups`. DLL dan `MicStudioUi.exe` tetap di Program Files (D37). Ekspor `FxProperties` kedua mic (Cloud III dan mic bawaan VM) identik dengan sebelum pemasangan. Crash `audiodg` 0. VM kini tanpa Mic Studio terpasang.

## Paket pemasang Inno Setup (2026-12-04)

`MicStudioSetup-0.1.0.exe` (7,7 MB, Inno Setup 6.7.3, D52) dari `scripts/build-installer.ps1`. Skrip uji `guest-setup.ps1`, `guest-wizard.ps1`, `guest-fail.ps1` (scratchpad). Sebelum uji, sisa berkas tidak terdaftar di `Program Files\MicStudio` dihapus agar pemasangan benar-benar bersih.

| Uji | Hasil |
| --- | --- |
| Pasang diam (`/VERYSILENT`) | exit 0 dalam 14 s; APO pada Cloud III, `already_installed` false, audio direstart. Program Files berisi `MicStudio.exe`, `MicStudioUi.exe`, `MicStudioApo.dll`, `unins000.*`, semua milik Administrators tanpa hak tulis non-admin; `--status`: "DLL permissions: secure", health check `[]`. Shortcut ke `Program Files\MicStudio\MicStudioUi.exe`; entri Apps "MicStudio" 0.1.0 |
| Gain sesudah pasang | efek mati (bawaan) −51,5 dBFS; `active.json` gain +12 ditulis pengguna non-admin: −41,3 dBFS. Crash 0 |
| Pembaruan saat DLL dimuat `audiodg` dan stream terbuka | exit 0 dalam 9 s. DLL lama diganti nama menjadi `.old-<waktu>`, DLL baru disalin, `--install --restart-audio` (`already_installed` true), lalu `.old` terhapus. Stream yang terbuka berakhir dengan `0x88890004` (perangkat tidak valid) karena layanan audio direstart, seperti `--restart-audio`. Sesudahnya gain +12 tetap (−40,6 dBFS), health check `[]`, crash 0 |
| Pelepasan diam | selesai dalam 11 s; `--uninstall --restart-audio` lebih dulu (registry dipulihkan, COM dihapus), lalu berkas dan folder Program Files dihapus tanpa perlu restart Windows; shortcut dan entri Apps hilang; data tersisa `backups`; `FxProperties` kedua mic identik dengan sebelum pasang; crash 0 |
| Wizard pasang | UAC menampilkan "Publisher: Unknown" (paket belum ditandatangani). Wizard diuji lewat Task Scheduler (elevated, tanpa UAC): halaman "Ready to Install" dengan pesan mic default dan restart audio, lalu halaman selesai dengan kotak "Open MicStudio" tercentang; Finish membuka jendela MicStudio (Cloud III, efek mati, preset Flat) |
| Windows Search sesudah pasang | salinan lepas exe uji dipindah dari folder yang diindeks; hasil teratas "MicStudio" adalah aplikasi (ikon MicStudio, aksi Open/Uninstall). `MicStudioApoHarness.exe` masih muncul sebagai berkas uji VM |
| Wizard pelepas | konfirmasi "Remove MicStudio? ... Your backups ... are kept."; jendela MicStudio yang terbuka ditutup otomatis; "MicStudio was successfully removed"; semua bersih, `FxProperties` identik |
| Pelepas gagal, APO masih terdaftar (A) | `MicStudio.exe` diganti program yang selalu gagal: pelepas batal, berkas, entri Apps, dan CLSID tetap ada; diulang dengan exe asli: bersih |
| Pelepas gagal, registrasi sudah dilepas (B) | `--uninstall` manual lebih dulu (CLSID hilang), lalu exe gagal: pelepas lanjut dan menghapus berkas |

Belum diuji: alur UAC biasa (wizard dijalankan dari proses tidak elevated, termasuk "Open MicStudio" sebagai pengguna asli tanpa admin), pemasangan oleh akun admin yang berbeda dari pengguna, dan PC utama.

### Perbaikan setelah review kode PR #6 (2026-12-04)

- Pelepas: bila `MicStudio.exe` hilang dan CLSID APO masih ada, pelepasan dibatalkan (sebelumnya DLL ikut terhapus). Log pelepas pindah ke `{tmp}` milik pelepas.
- Pembaruan yang dibatalkan atau gagal saat menyalin: `DeinitializeSetup` mengembalikan DLL lama ke nama asli bila DLL baru tidak ada.
- `--install` tanpa `--endpoint` memakai endpoint di `install.json` bila CLSID kita masih ada di sana (pembaruan setelah mic default berganti); mic itu dicabut memberi galat yang jelas. Tes: `install::tests::reinstall_uses_recorded_endpoint_not_new_default`, `recorded_endpoint_needs_both_record_and_clsid`.
- RNNoise: tabel window/DCT diisi di `DenoiseFeatures::new`, bukan di thread audio.

Uji di VM (paket bertanda tangan sertifikat uji, skrip `guest-r6.ps1`, Cloud III terpasang, 0 crash audiodg di semua uji):

| Uji | Hasil |
| --- | --- |
| UAC dari proses tidak elevated, sertifikat uji dipercaya di VM | "Verified publisher: IkanAsinn Apps", nama program "MicStudio Setup". Tanpa sertifikat dipercaya: `UnknownError` (penerbit tidak dikenal) |
| Tanda tangan berkas terpasang | MicStudio.exe, MicStudioUi.exe, MicStudioApo.dll, unins000.exe: `Valid`, cap waktu DigiCert |
| Pasang bersih | exit 0, efek mati −52,7 dBFS, gain +12 −40,8 dBFS |
| Pembaruan gagal saat menyalin (MicStudioUi.exe dikunci, Setup memilih Abort) | Percobaan pertama menemukan galat: path tanpa `\`, DLL lama dipindah ke `C:\Program Files\MicStudioMicStudioApo.dll`. Diperbaiki (`AddBackslash`). Ulang: exit 5, "DLL lama dikembalikan", DLL identik (SHA-256), gain tetap berlaku setelah restart audio (−38,1 dBFS) |
| Pembaruan setelah mic default diganti ke mic VMware | Tetap di HyperX (`already_installed: true`), mic lain tidak disentuh, `.old` dihapus, gain −38,5 dBFS |
| Pembaruan saat HyperX dinonaktifkan | `--install` gagal dengan "installed on a microphone that is not connected"; tidak ada yang dipasang di mic lain; setelah HyperX aktif lagi gain −39,0 dBFS. DLL `.old` tertinggal sampai pembaruan berikutnya atau pelepasan |
| Pelepasan dengan MicStudio.exe disembunyikan | Pelepas exit 1, "pelepasan dibatalkan", semua berkas, CLSID, dan entri Apps tetap; APO tetap bekerja (−38,1 dBFS) |
| Pembaruan ke build akhir lalu pelepasan biasa | `.old` dihapus; pelepasan menghapus folder, CLSID, entri Apps, dan CLSID di FxProperties. Sertifikat uji dihapus lagi dari VM |

## UI: tipe dan Q dari kartu, Bandingkan A/B, preset baru (D54, 2026-12-04)

Paket bertanda tangan dipasang diam-diam, lalu `MicStudioUi.exe` dari Program Files dijalankan sebagai pengguna biasa (tidak elevated) dan dikendalikan lewat UI Automation (skrip `guest-ui.ps1`: aksi aksesibel tombol dan kartu, ketik ke kolom nama, gulir daftar). Isi `user\active.json` dibaca setelah tiap langkah; level mic diukur dengan `mic_hold.exe` (derau ruangan, Cloud III).

| Uji | Hasil |
| --- | --- |
| Pilih kartu Band 2 (Peak 300 Hz) | Kartu terpilih menampilkan tombol tipe dan Q; tooltip grafik ikut |
| Tipe: Next, Previous, Next | `active.json`: `peak` -> `low_shelf` -> `peak` -> `low_shelf`; frekuensi, gain, dan Q tetap; kurva berubah bentuk |
| Q: +, +, - | 1,2 -> 1,5 -> 1,9 -> 1,5; tooltip "Low shelf, Q 1.9" |
| Bandingkan A/B: A = Voice Boost (diubah), B = Flat | Subjudul "Comparing: you hear B/A". B (Flat) -54,5 dBFS; A (gate -50 dB) -103 sampai -145 dBFS; tiap tukar langsung tertulis |
| Done saat mendengar B | Flat tetap aktif, tombol kembali ke "Compare A/B" |
| Preset baru, nama kosong | Ditolak: "Enter a name of 1 to 64 characters."; tidak ada berkas |
| Preset baru "Test Preset", lalu nama sama lagi | `LocalAppData\MicStudio\presets\user-1.json` "Test Preset" dan `user-2.json` "Test Preset (2)"; preset aktif mengambil nama itu, Reset nonaktif |
| Jendela ditutup dan dibuka lagi | Kedua preset ada di akhir daftar bertanda "yours"; memilih "Test Preset" menulis isinya ke `active.json` |
| Akhir | Pelepasan bersih (CLSID dan FxProperties hilang), folder preset uji dihapus, 0 crash audiodg |

Catatan: daftar preset tidak menggulir sendiri ke preset terpilih, jadi preset pengguna di akhir daftar baru terlihat setelah digulir.


### Perbaikan setelah review kode kedua (2026-12-04)

Paket tanpa tanda tangan dari build perbaikan, dipasang bersih di VM, lalu diuji dengan cara yang sama (`guest-r6.ps1`, `guest-ui.ps1`).

| Uji | Hasil |
| --- | --- |
| Pasang bersih | exit 0, efek mati −54,1 dBFS, gain +12 −42,2 dBFS |
| Pembaruan saat HyperX dinonaktifkan | `--install` gagal ("installed on a microphone that is not connected"). Pesan Setup (dari log, kotak pesan disembunyikan) kini menyarankan colok mic lalu jalankan Setup lagi, dan menjelaskan bahwa pembaruan tetap di mic yang sama. Setelah HyperX aktif lagi gain −41,4 dBFS |
| Q band Peak 3,5 kHz dinaikkan ke 7,6, lalu tipe Next, Next, Previous, Previous | `active.json`: `low_shelf` q 0,707, `high_shelf` q 0,707, `low_shelf` q 0,707, `peak` q 0,707. Q tinggi tidak terbawa ke shelf |
| Bandingkan A/B aktif (mendengar B = Warm), jendela ditutup (tombol X lewat UI Automation), dibuka lagi dari instance kedua | Header kembali "Compare A/B"; Warm tetap aktif |
| New preset, ketik tanpa Enter, pindah ke Noise and Gate lalu kembali | Kolom nama tertutup, tombol New preset tampil lagi |
| Preset baru bernama panjang | Nama terpotong "..." sebelum tag "yours"; nama aksesibel baris "..., your preset" |
| Akhir | Pelepasan bersih (folder, CLSID, entri Apps, CLSID di FxProperties hilang), folder preset uji dihapus, 0 crash audiodg. Level mic sesudahnya −70 sampai −96 dBFS per detik (derau ruangan, tidak senyap) |

Belum diuji di VM: pesan saat DLL lama gagal dikembalikan (butuh rename yang gagal saat rollback, sulit dipicu) dan A/B saat penulisan gagal (dicakup tes `failed_write_ends_ab_compare`).

## Profil Kualitas DFN3-LL (D58, 2026-12-05)

Paket tanpa tanda tangan `MicStudioSetup-0.1.0.exe` (42,4 MB; berisi `MicStudioDfn.msdfn` 38,96 MB), build belum di-commit dari cabang `dev-ui-tray`. VM 2 CPU logis (Ryzen 5 4600H), Cloud III 48 kHz mono, pengguna login. Skrip `guest-q.ps1` (scratchpad). Konfigurasi uji: gain +12, NS kekuatan 1, tanpa high-pass, gate, kompresor, atau limiter; `active.json` ditulis pengguna non-admin.

| Uji | Hasil |
| --- | --- |
| Pasang diam | exit 0 dalam 15 s. `Program Files\MicStudio` berisi `MicStudioDfn.msdfn` dengan SHA-256 `1114d58b…0e25` (= `MODEL_SHA256`), hak tulis hanya SYSTEM dan Administrators. Log `--install`: "Quality noise model used as is" (salin, izin, dan hash D58 berjalan di Windows). Health check `[]`, "DLL permissions: secure" |
| CPU `audiodg` (persen satu core, 60 s per run, bergantian) | Hemat 25,46 / 23,36 / 22,52 (rata-rata 23,78%); Kualitas 35,20 / 33,75 / 34,86 (rata-rata 34,60%). Selisih 10,8 poin, sejalan dengan 9,6–9,8% di laptop (VM menambah beban). Model benar-benar dimuat dan dipakai: `GetModuleHandleExW` menemukan folder DLL dan hash diterima |
| Memori `audiodg` | Private 7,8–8,0 MB (Hemat) lawan 18,6 MB (Kualitas); working set 21 lawan 32 MB. Tambahan sekitar 10,7 MB sesuai perkiraan model int8 bersama |
| Level keluaran (derau ruangan saja, tanpa bicara) | Hemat −65,6 … −81,8 dBFS, Kualitas −46,3 … −47,1 dBFS (tanpa efek dengan gain +12 sekitar −43). Sejalan dengan evaluasi offline: pada bingkai paling sunyi DFN meredam lebih sedikit daripada RNNoise secara broadband (offline 5–13 dB lawan 12–17 dB), terutama derau frekuensi rendah; konfigurasi uji tanpa high-pass |
| Ganti profil saat stream terbuka (50 s; Kualitas t=10, Hemat t=25, Kualitas t=40) | Level berpindah ke pola Kualitas sekitar 3 s setelah tulis (termasuk memuat model), ke Hemat sekitar 2 s; stream tidak putus (`mic_hold` exit 0, tanpa galat). Diulang sesudah restart audio: sama |
| Berkas model diganti nama, audio direstart, profil Kualitas | CPU 23,46% lawan Hemat 23,22%, private 7,7 MB: tetap RNNoise, audio tetap lewat (−60 dBFS). Model dikembalikan + restart audio: Kualitas aktif lagi |
| Guard, crash, pelepasan | `pending` 0, `disabled` false sepanjang uji; crash `audiodg` 0. Pelepasan diam exit 0, folder Program Files (termasuk model) hilang, data tersisa `backups` |

### Kualitas dari UI, ikon tray abu-abu, cabut-colok (D58, D59, 2026-12-05)

Paket bertanda tangan uji `MicStudioSetup-0.1.0.exe` (44,5 MB) dari commit `0c97a21` (D59). Pemasangan baru (efek mati, preset Flat). Pengguna login di konsol VM. UI digerakkan lewat UI Automation sebagai pengguna biasa (`guest-ui.ps1`, scratchpad). Pengukuran CPU memakai `guest-q.ps1 -Phase measure`, tanpa menulis `active.json`.

| Uji | Hasil |
| --- | --- |
| Pilih profil dari UI | Halaman Noise and Gate: kekuatan NS 100 (slider, RangeValue), tombol "Quality profile" lalu `active.json` `profile=kualitas`; "Eco profile" lalu `profile=hemat`. Teks petunjuk profil tampil utuh. Pilihan Quality tetap setelah proses UI dimatikan dan dibuka ulang (tombol Quality tersorot, `profile=kualitas`) |
| DFN benar-benar aktif dari pilihan UI | CPU `audiodg` 35,41% (Quality) lawan 23,53% (Eco) satu core, private 18,5 lawan 7,9 MB; sama dengan uji `cpu` sebelumnya. Derau ruangan gain 0: Quality −61,1, Eco −104,8 dBFS (pola yang sama dengan sebelumnya) |
| Ikon tray (D59) | Saklar Efek di UI: on = ikon berwarna, off = abu-abu, on lagi = berwarna (tangkapan layar taskbar). Menu tray "Effects on" (keyboard di menu Win32): off lalu on, ikon dan label saklar di jendela ikut berubah, `effects_enabled` di `active.json` sesuai |
| Cabut-colok PnP 5 siklus, profil Quality, UI ditutup | Endpoint hilang lalu kembali dalam 1 s, level sesudah −58,9 … −60,9 dBFS (pola Quality), PID `audiodg` tetap, crash 0, `pending` 0. Sesudahnya CPU 35,69% dan private 18,6 MB: DFN terpasang lagi setelah stream dibuka ulang |
| Cabut-colok saat UI terbuka | Windows menolak menonaktifkan perangkat ("Generic failure") karena meter UI membuka stream; tidak ada crash, audio tetap. Ini perilaku PnP lunak, bukan cabut fisik |
| Pelepasan | exit 0, Program Files hilang, data tersisa `backups`, crash 0 |

### Catatan fallback Quality di UI dan sleep/resume dengan Quality (D60, 2026-12-05)

Paket bertanda tangan uji dari working tree D60 (di atas `e88d447`), pemasangan baru, pengguna login.

| Uji | Hasil |
| --- | --- |
| Catatan fallback di bawah pilihan profil (UI dibuka ulang tiap langkah; berkas diubah oleh admin) | Model utuh: tanpa catatan. Model diganti nama: "Quality is not available on this PC: the noise model file is missing. Reinstall MicStudio to restore it. Eco (RNNoise) is used instead." (warna peringatan, tangkapan layar). Satu byte model diubah: "...the noise model file is damaged or changed. Reinstall...". Model dikembalikan: catatan hilang. Alasan CPU (tanpa AVX2/FMA/F16C) tidak bisa diuji di VM ini; hanya tes portabel |
| Sleep/resume, profil Quality dipilih dari UI, efek dan NS 100 aktif | Sebelum tidur: `audiodg` 35,05% satu core, private 18,6 MB, −60,1 dBFS. Guest masuk S1 dan VMware men-suspend VM (sama dengan 2026-12-03); dilanjutkan dengan `vmrun start`, pengguna login ulang. Stream yang terbuka melewati tidur berhenti dengan `AUDCLNT_E_DEVICE_INVALIDATED` (USB terlepas), crash 0, `pending` 0. Sesudah resume: `profile=kualitas` tetap, UI tetap berjalan dengan saklar "Effects on", stream baru 33,61% satu core, private 18,5 MB, −60,1 dBFS: DFN dimuat lagi di stream baru |
| Pelepasan | exit 0, crash 0 |

Belum diuji: mic selain 48 kHz mono (DFN berjalan di rantai 48 kHz lewat `FormatAdapter`), CPU di laptop (Lapisan 3), kualitas suara saat bicara di `audiodg` (hanya derau ruangan yang diukur), tidur S3/Modern Standby yang sesungguhnya (VM hanya S1 yang menjadi suspend).
