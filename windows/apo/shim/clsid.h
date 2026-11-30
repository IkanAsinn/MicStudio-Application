// CLSID APO Mic Studio. BELUM DIUJI DI WINDOWS.
// Harus sama dengan windows/apo/src/clsid.rs (dicek oleh tes Rust).
#pragma once
#include <windows.h>  // DECLSPEC_SELECTANY
#include <guiddef.h>
// Definisi langsung (selectany) agar tidak butuh INITGUID di satu unit kompilasi.
// Pilihan CLSID mengikuti profil pustaka Rust (CMake RUST_PROFILE ->
// MICSTUDIO_DEBUG_CLSID), BUKAN konfigurasi C++ (_DEBUG), agar sama dengan
// clsid::current() di Rust. DllGetClassObject memeriksa keduanya saat runtime.

#ifdef MICSTUDIO_DEBUG_CLSID
#define MICSTUDIO_SHIM_DEBUG_CLSID 1
// {af48a6dc-0ba6-45d0-9b8c-9fece79a99b3}
extern "C" const GUID DECLSPEC_SELECTANY CLSID_MicStudioApo = {0xaf48a6dc, 0x0ba6, 0x45d0, {0x9b, 0x8c, 0x9f, 0xec, 0xe7, 0x9a, 0x99, 0xb3}};
#define MICSTUDIO_APO_FRIENDLY_NAME L"Mic Studio APO (debug)"
#else
#define MICSTUDIO_SHIM_DEBUG_CLSID 0
// {c064b6b4-c9ee-4cd9-8158-1fe81d17868a}
extern "C" const GUID DECLSPEC_SELECTANY CLSID_MicStudioApo = {0xc064b6b4, 0xc9ee, 0x4cd9, {0x81, 0x58, 0x1f, 0xe8, 0x1d, 0x17, 0x86, 0x8a}};
#define MICSTUDIO_APO_FRIENDLY_NAME L"Mic Studio APO"
#endif
