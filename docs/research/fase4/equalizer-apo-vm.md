# Fase 4: percobaan Equalizer APO di VM

Tanggal: 2026-11-30. Dijalankan oleh pemilik repo; dianalisis oleh agent.

## Tujuan

Sebelum DLL Mic Studio dipasang, pastikan sebuah APO pihak ketiga bisa memproses mic HyperX Cloud III **tanpa test-signing dan dengan Secure Boot aktif**, lalu catat nilai registry yang ditulisnya. Equalizer APO dipakai sebagai pembanding, bukan contoh SwapAPO. Alasannya: SwapAPO dipasang lewat driver virtual sysvad, yaitu driver kernel yang butuh test-signing, dan keduanya dilarang di proyek ini. Hal ini belum diperiksa ulang.

## Lingkungan

- VMware Workstation Pro 26H1u1 di laptop pemilik repo (Windows 11 Pro).
- Tamu: Windows 11 dengan UEFI, Secure Boot, dan vTPM.
- Cloud III diteruskan lewat USB passthrough (controller USB 3.2).
- Kartu suara virtual VMware tetap ada (`High Definition Audio Device`) untuk mendengar hasil rekaman.
- Equalizer APO 1.4.2, dipasang dengan pengaturan default. *Troubleshooting options* tidak dicentang.
- Menurut Device Selector, APO terpasang di **Microphone (HyperX Cloud III)** dan juga di **Headphones (HyperX Cloud III)**, yaitu endpoint playback. Endpoint playback tidak diekspor, jadi nilai yang ditulis di sana tidak tercatat. Untuk riset ini tidak masalah, karena Mic Studio hanya memakai endpoint capture.

## Hasil

| Pertanyaan | Hasil | Bukti |
| --- | --- | --- |
| Cloud III terlihat sebagai perangkat asli di VM | Ya | Endpoint `{0.0.1.00000000}.{57fa6f1c-586a-4314-9726-cac1db286f11}`, deskripsi `HyperX Cloud III` |
| APO pihak ketiga memproses mic Cloud III tanpa test-signing, dengan Secure Boot aktif | **Ya** | `Preamp: -20 dB` di `config.txt` membuat rekaman Voice Recorder jauh lebih pelan (laporan pemilik repo) |
| SFX berlaku di browser (Edge, WebRTC `getUserMedia` + MediaRecorder, halaman contoh `webrtc.github.io/samples/.../record/`) | **Ya** | `Preamp -20 dB` membuat suara pelan dan `+20 dB` membuatnya keras (laporan pemilik repo) |
| Nilai yang ditulis Equalizer APO | `{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5` (SFX) = `{EACD2258-FCAC-4FF4-B36D-419E924A6D79}`, dan `{d3993a3f-99c2-4402-b5ec-a92a0367664b},5` (REG_MULTI_SZ) = `{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}` (mode pemrosesan Default) | Selisih antara `vm-before-…reg` dan `vm-after-…reg` |
| Efek Windows yang sudah ada sebelumnya | `VocaEffectPack` (`{9e6136e0-57ab-4949-b57a-3627be142855},100`), dengan efek berketerangan "Reduces background noise … using AI". Kemungkinan Voice Clarity Windows 11. Tetap ada setelah Equalizer APO dipasang. | Kedua berkas `.reg` |
| Endpoint lain (mic HD Audio virtual) | Tidak diberi APO | Selisih `.reg` hanya mengubah cache format di bagian `Properties` |

Perubahan lain di bagian `Properties` (format 48 kHz/16 kHz) kemungkinan besar adalah cache format yang diperbarui Windows setelah reboot, bukan tulisan Equalizer APO. Ini belum dipastikan.

## Izin key `FxProperties`

Hasil `Get-Acl` setelah Equalizer APO terpasang, untuk key Cloud III (`{57fa6f1c-…}`, sudah diubah) dan key HD Audio (`{5279508c-…}`, tidak disentuh):

- Pemilik: `NT AUTHORITY\SYSTEM` di kedua key.
- Isi ACL kedua key **identik**. Equalizer APO tidak mengubah kepemilikan maupun izin, dan cukup menulis nilai.
- `BUILTIN\Administrators`: `SetValue, ReadKey`. Hak ini cukup untuk menulis dan menghapus nilai (`RegSetValueEx` dan `RegDeleteValue` sama-sama butuh `KEY_SET_VALUE`), jadi pemasang Mic Studio **tidak perlu mengambil alih kepemilikan**.
- ACE lain: `Audiosrv` dan `AudioEndpointBuilder` (ubah), `TrustedInstaller` (penuh), `ALL APPLICATION PACKAGES` dan dua SID capability (`S-1-15-3-1024-…`) (baca atau `QueryValues, SetValue`), serta `BUILTIN\Users` (`CreateLink, ReadKey`, dan satu ACE `QueryValues, SetValue`).

### `BUILTIN\Users` dapat menulis nilai efek

Detail ACE `BUILTIN\Users` pada `FxProperties` Cloud III:

| Hak | Diwariskan | InheritanceFlags | PropagationFlags | Berlaku untuk key ini |
| --- | --- | --- | --- | --- |
| `CreateLink, ReadKey` | Ya | None | None | Ya |
| `-1610612736` (generik) | Ya | ContainerInherit | InheritOnly | Tidak (subkey saja) |
| `QueryValues, SetValue` | Ya | ContainerInherit | None | **Ya** |

Artinya **pengguna biasa, tanpa admin, bisa menulis dan menghapus nilai di `FxProperties`**. Ini bawaan Windows: ACE-nya diwariskan dari key induk, bukan dibuat oleh Equalizer APO. Konsekuensinya bagi Mic Studio:

- Nilai SFX kita bisa dihapus atau diganti tanpa admin. Health check harus mendeteksinya.
- CLSID Mic Studio yang terdaftar di HKLM bisa ditulis pengguna biasa ke endpoint **lain**, termasuk endpoint playback, sehingga APO kita dimuat di sana. Aturan "registrasi hanya ke satu endpoint" tidak bisa dijamin oleh registry. APO sendiri harus memeriksa endpoint di `Initialize` (`APOInitSystemEffects2` → `IMMDevice`) dan menolak dimuat bila endpoint tidak sama dengan `install.json`.
- Pelepas harus mencari CLSID kita di semua endpoint (capture **dan** render), bukan hanya endpoint yang tercatat.
- Pengguna biasa juga bisa menunjuk CLSID COM lain yang terdaftar. Itu permukaan serangan Windows sendiri dan di luar kendali Mic Studio.

## Registrasi `AudioEngine\AudioProcessingObjects`

Diulang dari snapshot VM bersih: ekspor key sebelum dan sesudah Equalizer APO dipasang. Kali ini hanya **Microphone (HyperX Cloud III)** yang dipilih di Device Selector, dan `config.txt` tidak diubah.

- Selisih `vm-before-equalizerapo-apo-list.reg` dan `vm-after-equalizerapo-apo-list.reg`: Equalizer APO menambah **dua** entri, `{EACD2258-FCAC-4FF4-B36D-419E924A6D79}` (CLSID yang ditulis ke `,5`) dan `{EC1CC9CE-FAED-4822-828A-82A81A6F018F}`. Fungsi CLSID kedua tidak diketahui (kemungkinan varian untuk posisi lain).
- Isi keduanya sama:

  | Nilai | Isi |
  | --- | --- |
  | `FriendlyName` | `EqualizerAPO` |
  | `Copyright` | `Copyright (C) 2015` |
  | `MajorVersion` / `MinorVersion` | 1 / 0 |
  | `Flags` | `0xD` (`INPLACE`, `FRAMESPERSECOND_MUST_MATCH`, `BITSPERSAMPLE_MUST_MATCH`) |
  | `Min/MaxInputConnections`, `Min/MaxOutputConnections` | 1 |
  | `MaxInstances` | `0xFFFFFFFF` |
  | `NumAPOInterfaces` | 1 |
  | `APOInterface0` | `{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}` (`IAudioProcessingObject`) |

- Format ini sama dengan APO bawaan Windows di key yang sama (mis. `WM audio GFX APO`, `cagcapo`).
- Server COM ada di `HKLM\SOFTWARE\Classes\CLSID\{EACD2258-…}` (64-bit; tidak ada di `WOW6432Node`). Ekspor key ini pada percobaan pertama gagal, penyebabnya tidak diketahui; pencarian `reg query /f` pada percobaan kedua menemukannya.
- `vm-search-eacd.txt`: CLSID `{EACD2258-…}` hanya muncul di tiga tempat: entri `AudioProcessingObjects`, key CLSID, dan nilai `,5` di `FxProperties` Cloud III. Endpoint playback tidak tersentuh karena tidak dipilih.

Belum dibuktikan apakah audiodg menolak APO tanpa entri ini. Mic Studio tetap menulisnya (D29) karena itulah cara yang didokumentasikan (`RegisterAPO`) dan yang terbukti bekerja.

## Dampak ke kode

- `windows/app/src/install.rs` saat ini menulis `,7` (EFX), sesuai PLAN. Yang **terbukti** bekerja di Cloud III adalah `,5` (SFX) ditambah daftar mode pemrosesan di `{d3993a3f-…},5`. Belum ada bukti bahwa `,7` bekerja pada mic USB dengan driver kelas bawaan Windows.
- Pemeriksaan "efek asing" di pemasang harus mencakup `,5` (dan `,6`), bukan hanya `,7`/`,15`.
- `VocaEffectPack` ada di endpoint Cloud III. Ini bukan efek pihak ketiga, jadi pemasang tidak boleh menolak karenanya, tetapi kemungkinan pemrosesan ganda dengan noise suppression Mic Studio harus diuji.

## Belum diketahui

- Apakah SFX tetap berlaku di Discord, Teams, dan Zoom, terutama aplikasi yang membuka mic dalam mode RAW atau Communications. Browser (Edge, WebRTC) sudah terbukti; lihat tabel hasil.
- Apakah `,7` (EFX) bisa dipakai di endpoint ini.

## Berkas

- `vm-before-equalizerapo-capture.reg`: sebelum pemasangan (UTF-16, hasil `reg export`).
- `vm-after-equalizerapo-capture.reg`: sesudah pemasangan dan reboot.
- `vm-before-equalizerapo-apo-list.reg`, `vm-after-equalizerapo-apo-list.reg`: `HKLM\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects` sebelum dan sesudah (pemasangan kedua, dari snapshot bersih).
- `vm-search-eacd.txt`: hasil `reg query "HKLM\SOFTWARE" /f "EACD2258" /s` (UTF-16).

ID endpoint di VM berbeda dengan di laptop.
