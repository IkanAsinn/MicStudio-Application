// Kelas COM APO Mic Studio (endpoint effect / EFX pada mic Cloud 3).
//
// BELUM DIUJI DI WINDOWS. Struktur mengikuti contoh resmi Microsoft
// "SwapAPO" (Windows-driver-samples/audio/sysvad/APO/SwapAPO), yang memakai
// CBaseAudioProcessingObject dari baseaudioprocessingobject.h.
// Referensi:
//   https://learn.microsoft.com/windows-hardware/drivers/audio/implementing-audio-processing-objects
//   https://learn.microsoft.com/windows/win32/api/audioenginebaseapo/
//
// Semua DSP ada di Rust (micstudio_apo.h). Kelas ini hanya meneruskan
// panggilan dan selalu fail-open: bila Rust tidak tersedia/menolak, audio
// disalin apa adanya.
#pragma once

#include <windows.h>
#include <audioenginebaseapo.h>
#include <baseaudioprocessingobject.h>  // Windows SDK; terbukti terkompilasi di CI windows-latest.
#include <audioengineextensionapo.h>
#include <mmdeviceapi.h>

#include <string>

#include "clsid.h"
#include "micstudio_apo.h"

// Jumlah objek CMicStudioApo yang hidup dan kunci server (dllmain.cpp).
extern LONG g_objects;
extern LONG g_locks;

// Log diagnosis `<ProgramData>\MicStudio\guard\apo-trace.log` (DECISIONS D32):
// satu baris per panggilan Windows ke APO (bukan thread audio), tanpa data
// audio, maksimal 64 KiB. Gagal menulis diabaikan. Build rilis hanya menulis
// bila berkas sudah ada (D39); build debug selalu. BELUM DIUJI DI WINDOWS.
void ApoTrace(const char* fmt, ...);

class CMicStudioApo
    : public CBaseAudioProcessingObject,
      public IAudioSystemEffects2 {
public:
    // `outer` = IUnknown pengendali bila audiodg meminta agregasi COM, atau
    // null. Uji VM: audiodg SELALU membuat APO lewat agregasi (log
    // "CreateInstance CLASS_E_NOAGGREGATION"), seperti APO berbasis ATL
    // (SwapAPO memakai CComCoClass yang mendukung agregasi).
    // https://learn.microsoft.com/windows/win32/com/aggregation
    explicit CMicStudioApo(IUnknown* outer);
    virtual ~CMicStudioApo();

    // IUnknown non-delegasi: milik pembuat objek (factory, atau objek luar
    // saat agregasi). Hitungan referensi objek ini ada di sini.
    IUnknown* NonDelegatingUnknown() { return &m_inner; }

    // IUnknown yang diwarisi antarmuka APO: selalu diteruskan ke m_outer
    // (objek luar saat agregasi, atau m_inner bila tidak).
    // IUnknown
    STDMETHOD_(ULONG, AddRef)() override;
    STDMETHOD_(ULONG, Release)() override;
    STDMETHOD(QueryInterface)(REFIID riid, void** ppv) override;

    // IAudioProcessingObject
    STDMETHOD(Initialize)(UINT32 cbDataSize, BYTE* pbyData) override;
    STDMETHOD(IsInputFormatSupported)(IAudioMediaType* pOppositeFormat,
                                      IAudioMediaType* pRequestedInputFormat,
                                      IAudioMediaType** ppSupportedInputFormat) override;
    STDMETHOD(IsOutputFormatSupported)(IAudioMediaType* pOppositeFormat,
                                       IAudioMediaType* pRequestedOutputFormat,
                                       IAudioMediaType** ppSupportedOutputFormat) override;

    // IAudioProcessingObjectConfiguration
    STDMETHOD(LockForProcess)(UINT32 u32NumInputConnections,
                              APO_CONNECTION_DESCRIPTOR** ppInputConnections,
                              UINT32 u32NumOutputConnections,
                              APO_CONNECTION_DESCRIPTOR** ppOutputConnections) override;
    STDMETHOD(UnlockForProcess)() override;

    // IAudioProcessingObjectRT (thread audio: tanpa alokasi, tanpa lock)
    STDMETHOD_(void, APOProcess)(UINT32 u32NumInputConnections,
                                 APO_CONNECTION_PROPERTY** ppInputConnections,
                                 UINT32 u32NumOutputConnections,
                                 APO_CONNECTION_PROPERTY** ppOutputConnections) override;
    STDMETHOD_(UINT32, CalcInputFrames)(UINT32 u32OutputFrameCount) override { return u32OutputFrameCount; }
    STDMETHOD_(UINT32, CalcOutputFrames)(UINT32 u32InputFrameCount) override { return u32InputFrameCount; }

    // IAudioProcessingObject
    STDMETHOD(Reset)() override;
    STDMETHOD(GetLatency)(HNSTIME* pTime) override;

    // IAudioSystemEffects2
    STDMETHOD(GetEffectsList)(LPGUID* ppEffectsIds, UINT* pcEffects, HANDLE Event) override;

    static const CRegAPOProperties<1> sm_RegProperties;

private:
    struct InnerUnknown : public IUnknown {
        CMicStudioApo* self = nullptr;
        STDMETHOD(QueryInterface)(REFIID riid, void** ppv) override;
        STDMETHOD_(ULONG, AddRef)() override;
        STDMETHOD_(ULONG, Release)() override;
    };
    InnerUnknown m_inner;
    IUnknown* m_outer = nullptr;
    LONG m_refCount = 1;
    MsApo* m_rust = nullptr;  // null = salin apa adanya
    UINT32 m_channels = 0;
    UINT32 m_sampleRate = 0;
    // Frame diam berturut-turut yang sudah dialirkan lewat rantai (APOProcess).
    UINT32 m_silentFrames = 0;
    // Id endpoint (UTF-8) dari APOInitSystemEffects2, diisi di Initialize.
    // Kosong = tidak diketahui; msapo_open lalu menolak dan audio disalin.
    std::string m_endpointUtf8;
};
