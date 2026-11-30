# APO Mic Studio di VM (langkah 7, percobaan pertama)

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

Belum: Discord, Teams, Zoom; beberapa aplikasi sekaligus dengan EFX; pemasang/pelepas yang menulis dan menghapus `,7` beserta daftar modenya (sekarang `--uninstall` tidak menghapus `{d3993a3f-…},7`).

## Catatan

- Suara "kurang jernih" yang sempat dilaporkan ternyata karena mic yang dipilih salah, bukan karena APO (konfirmasi pemilik repo).

## Pelajaran

- Audio enhancements yang selalu kembali ke Off adalah tanda efek gagal dibuat, bukan crash.
- Tanpa log, kegagalan di audiodg tidak terlihat sama sekali (fail-open bekerja "terlalu baik"). Log D32 dipertahankan sampai APO stabil.

## Belum

- Ulangi langkah 7 dari snapshot bersih dengan ekspor registry before/during/after.
- E4: beberapa aplikasi sekaligus; `--status` tidak boleh `disabled`.
- WebRTC (Edge), Discord, Teams, Zoom.
