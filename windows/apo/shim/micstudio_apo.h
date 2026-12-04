// C ABI dari crate Rust `micstudio-apo` (windows/apo/src/ffi.rs).
// BELUM DIUJI DI WINDOWS. Harus sinkron dengan ffi.rs.
#pragma once
#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define MSAPO_ABI_VERSION 3u
#define MSAPO_OK 0
#define MSAPO_PASSTHROUGH 1
#define MSAPO_E_INVALID (-1)
#define MSAPO_E_PANIC (-2)

typedef struct MsApo MsApo;

uint32_t msapo_abi_version(void);
// 1 = pustaka Rust dibangun dengan profil debug (CLSID debug), 0 = rilis.
int32_t msapo_is_debug_clsid(void);
// dir_utf8: folder data (UTF-8), mis. "C:\\ProgramData\\MicStudio".
// endpoint_utf8: id endpoint dari IMMDevice::GetId (UTF-8). Null bila bukan
// endpoint yang tercatat di install.json; shim lalu menyalin audio apa adanya.
MsApo* msapo_open(uint32_t sample_rate, uint32_t channels, const uint8_t* dir_utf8, size_t dir_len,
                  const uint8_t* endpoint_utf8, size_t endpoint_len);
MsApo* msapo_create(uint32_t sample_rate, uint32_t channels, const uint8_t* config, size_t len);
void msapo_close(MsApo* h, int32_t clean);
// Thread audio: tanpa alokasi, tanpa lock. input == output diizinkan.
int32_t msapo_process(const MsApo* h, const float* input, float* output, uint32_t frames);
int32_t msapo_apply_config(const MsApo* h, const uint8_t* bytes, size_t len);
void msapo_set_effects_enabled(const MsApo* h, int32_t enabled);
void msapo_reset(const MsApo* h);
uint32_t msapo_latency_frames(const MsApo* h);
int32_t msapo_is_poisoned(const MsApo* h);
// 1 = format perangkat bisa diproses (mono/multikanal, rate yang didukung; D49).
int32_t msapo_format_supported(uint32_t sample_rate, uint32_t channels);

#ifdef __cplusplus
}
#endif
