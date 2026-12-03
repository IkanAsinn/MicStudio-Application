// Implementasi CMicStudioApo. BELUM DIUJI DI WINDOWS.
// Lihat MicStudioApo.h untuk referensi dokumentasi.
#include "MicStudioApo.h"

#include <shlobj.h>

#include <cstdarg>
#include <cstdio>
#include <new>
#include <cstdint>
#include <cstring>
#include <cwchar>
#include <string>

namespace {
// Folder data `<ProgramData>\\MicStudio` dalam UTF-8. API yang sama dipakai
// aplikasi (windows/app/src/paths.rs), jadi keduanya selalu sepakat; tidak
// dari variabel lingkungan. Gagal = false, dan APO menyalin audio apa adanya.
// https://learn.microsoft.com/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath
bool WideToUtf8(const wchar_t* w, std::string& out) {
    if (!w) return false;
    try {
        const int len = static_cast<int>(wcslen(w));
        if (len == 0 || len > 1024) return false;
        int n = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, w, len, nullptr, 0, nullptr, nullptr);
        if (n <= 0) return false;
        out.assign(static_cast<size_t>(n), '\0');
        return WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, w, len, out.data(), n, nullptr, nullptr) == n;
    } catch (...) {
        return false;
    }
}

// Id endpoint tempat APO dimuat. Menurut dokumentasi APOInitSystemEffects2,
// item terakhir pDeviceCollection adalah IMMDevice endpoint. Gagal = false.
// https://learn.microsoft.com/windows/win32/api/audioenginebaseapo/ns-audioenginebaseapo-apoinitsystemeffects2
bool EndpointIdUtf8(UINT32 cbDataSize, const BYTE* pbyData, std::string& out) {
    if (!pbyData || cbDataSize != sizeof(APOInitSystemEffects2)) return false;
    const auto* init = reinterpret_cast<const APOInitSystemEffects2*>(pbyData);
    if (init->APOInit.cbSize != sizeof(APOInitSystemEffects2) || !init->pDeviceCollection) return false;
    UINT count = 0;
    if (FAILED(init->pDeviceCollection->GetCount(&count)) || count == 0) return false;
    IMMDevice* dev = nullptr;
    if (FAILED(init->pDeviceCollection->Item(count - 1, &dev)) || !dev) return false;
    LPWSTR id = nullptr;
    const HRESULT hr = dev->GetId(&id);
    dev->Release();
    bool ok = SUCCEEDED(hr) && WideToUtf8(id, out);
    CoTaskMemFree(id);
    return ok;
}

// Ringkasan format untuk log: subtipe (float/pcm/lain), byte kontainer, bit
// valid, kanal, rate.
void DescribeFormat(IAudioMediaType* t, char* buf, size_t n) {
    UNCOMPRESSEDAUDIOFORMAT f = {};
    if (!t || FAILED(t->GetUncompressedAudioFormat(&f))) {
        snprintf(buf, n, "?");
        return;
    }
    const char* sub = f.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT ? "float"
                      : f.guidFormatType == KSDATAFORMAT_SUBTYPE_PCM      ? "pcm"
                                                                          : "lain";
    snprintf(buf, n, "%s/%lub/%luv/%luch/%.0fHz", sub, f.dwBytesPerSampleContainer, f.dwValidBitsPerSample,
             f.dwSamplesPerFrame, static_cast<double>(f.fFramesPerSecond));
}

bool DataDirUtf8(std::string& out) {
    PWSTR wide = nullptr;
    HRESULT hr = SHGetKnownFolderPath(FOLDERID_ProgramData, KF_FLAG_DEFAULT, nullptr, &wide);
    bool ok = false;
    // Pengecualian (bad_alloc) tidak boleh menembus batas COM.
    try {
    if (SUCCEEDED(hr) && wide) {
        std::wstring w(wide);
        w += L"\\MicStudio";
        int n = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, w.c_str(), static_cast<int>(w.size()),
                                    nullptr, 0, nullptr, nullptr);
        if (n > 0) {
            out.assign(static_cast<size_t>(n), '\0');
            ok = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, w.c_str(), static_cast<int>(w.size()),
                                     out.data(), n, nullptr, nullptr) == n;
        }
    }
    } catch (...) {
        ok = false;
    }
    CoTaskMemFree(wide);
    return ok;
}

// Format yang didukung: float32, 1-16 kanal, rate dari daftar Rust
// (`msapo_format_supported`, D49). Rantai berjalan mono 48 kHz; format lain
// disesuaikan di Rust. Format di luar daftar ditolak di
// IsInputFormatSupported, jadi audiodg tidak memuat efek ini dan audio tetap
// mengalir tanpa diproses (terbukti di VM untuk stereo 44,1 kHz sebelum D49).
//
// Frame diam tambahan (di luar latensi) yang dialirkan lewat rantai sebelum
// buffer diam diteruskan tanpa proses: 100 ms, cukup untuk flush NS (8 frame
// RNNoise = 80 ms) dan pelepasan gate/kompresor.
constexpr UINT32 SilenceFlushFrames(UINT32 rate) { return rate / 10; }
}  // namespace

void ApoTrace(const char* fmt, ...) {
    constexpr LONGLONG kMaxBytes = 64 * 1024;
    char line[512];
    const int head = snprintf(line, sizeof(line), "%llu pid=%lu tid=%lu ", GetTickCount64(), GetCurrentProcessId(),
                              GetCurrentThreadId());
    if (head < 0) return;
    va_list ap;
    va_start(ap, fmt);
    const int body = vsnprintf(line + head, sizeof(line) - head - 2, fmt, ap);
    va_end(ap);
    if (body < 0) return;
    size_t len = strnlen(line, sizeof(line) - 2);
    line[len++] = '\r';
    line[len++] = '\n';
    PWSTR base = nullptr;
    if (FAILED(SHGetKnownFolderPath(FOLDERID_ProgramData, KF_FLAG_DEFAULT, nullptr, &base)) || !base) {
        CoTaskMemFree(base);
        return;
    }
    wchar_t path[MAX_PATH];
    const int pn = swprintf(path, MAX_PATH, L"%s\\MicStudio\\guard\\apo-trace.log", base);
    CoTaskMemFree(base);
    if (pn <= 0) return;
    // Folder `guard` dibuat pemasang; tidak dibuat di sini. Link tidak diikuti.
    // Build rilis hanya menulis bila berkas log sudah ada (diaktifkan admin
    // dengan membuat berkas kosong; pelepas menghapusnya bersama folder
    // `guard`). Build debug selalu menulis.
    constexpr DWORD kDisposition = MICSTUDIO_SHIM_DEBUG_CLSID ? OPEN_ALWAYS : OPEN_EXISTING;
    HANDLE f = CreateFileW(path, FILE_APPEND_DATA, FILE_SHARE_READ, nullptr, kDisposition,
                           FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    if (f == INVALID_HANDLE_VALUE) return;
    LARGE_INTEGER size = {};
    if (GetFileSizeEx(f, &size) && size.QuadPart + static_cast<LONGLONG>(len) <= kMaxBytes) {
        DWORD written = 0;
        WriteFile(f, line, static_cast<DWORD>(len), &written, nullptr);
    }
    CloseHandle(f);
}

const CRegAPOProperties<1> CMicStudioApo::sm_RegProperties(
    CLSID_MicStudioApo, MICSTUDIO_APO_FRIENDLY_NAME, L"Hak cipta pemilik repo",
    1, 0, __uuidof(IAudioProcessingObject),
    // Flag 0xF: format masuk dan keluar sama, proses di tempat. Nilai ini juga
    // ditulis pemasang ke AudioEngine\AudioProcessingObjects (APO_FLAGS di
    // windows/app/src/win/platform.rs; dicek tes apo_registry_matches_shim).
    // Equalizer APO memakai 0xD karena bisa mengubah jumlah kanal.
    // https://learn.microsoft.com/windows/win32/api/audioenginebaseapo/ne-audioenginebaseapo-apo_flag
    static_cast<APO_FLAG>(APO_FLAG_SAMPLESPERFRAME_MUST_MATCH | APO_FLAG_FRAMESPERSECOND_MUST_MATCH |
                          APO_FLAG_BITSPERSAMPLE_MUST_MATCH | APO_FLAG_INPLACE));

CMicStudioApo::CMicStudioApo(IUnknown* outer) : CBaseAudioProcessingObject(sm_RegProperties) {
    m_inner.self = this;
    // Objek luar tidak di-AddRef (aturan agregasi COM: ia pemilik kita).
    m_outer = outer ? outer : static_cast<IUnknown*>(&m_inner);
    // Objek hidup mencegah DLL dibongkar (DllCanUnloadNow).
    InterlockedIncrement(&g_objects);
}

CMicStudioApo::~CMicStudioApo() {
    if (m_rust) {
        msapo_close(m_rust, 0);
        m_rust = nullptr;
    }
    InterlockedDecrement(&g_objects);
}

// IUnknown delegasi (dipakai lewat semua antarmuka APO).
STDMETHODIMP_(ULONG) CMicStudioApo::AddRef() { return m_outer->AddRef(); }
STDMETHODIMP_(ULONG) CMicStudioApo::Release() { return m_outer->Release(); }
STDMETHODIMP CMicStudioApo::QueryInterface(REFIID riid, void** ppv) { return m_outer->QueryInterface(riid, ppv); }

// IUnknown non-delegasi: identitas dan hitungan referensi objek ini.
STDMETHODIMP_(ULONG) CMicStudioApo::InnerUnknown::AddRef() {
    return static_cast<ULONG>(InterlockedIncrement(&self->m_refCount));
}

STDMETHODIMP_(ULONG) CMicStudioApo::InnerUnknown::Release() {
    const LONG r = InterlockedDecrement(&self->m_refCount);
    if (r == 0) delete self;
    return static_cast<ULONG>(r);
}

STDMETHODIMP CMicStudioApo::InnerUnknown::QueryInterface(REFIID riid, void** ppv) {
    if (!ppv) return E_POINTER;
    *ppv = nullptr;
    if (riid == __uuidof(IUnknown)) {
        // Saat agregasi, IUnknown yang dikembalikan harus yang non-delegasi.
        *ppv = static_cast<IUnknown*>(this);
        AddRef();
        return S_OK;
    }
    if (riid == __uuidof(IAudioProcessingObject)) {
        *ppv = static_cast<IAudioProcessingObject*>(self);
    } else if (riid == __uuidof(IAudioProcessingObjectRT)) {
        *ppv = static_cast<IAudioProcessingObjectRT*>(self);
    } else if (riid == __uuidof(IAudioProcessingObjectConfiguration)) {
        *ppv = static_cast<IAudioProcessingObjectConfiguration*>(self);
    } else if (riid == __uuidof(IAudioSystemEffects) || riid == __uuidof(IAudioSystemEffects2)) {
        *ppv = static_cast<IAudioSystemEffects2*>(self);
    } else {
        // Tidak dicatat: audiodg menanyakan puluhan antarmuka opsional untuk
        // setiap instance (IMarshal dll.; uji VM), dan log cepat penuh.
        return E_NOINTERFACE;
    }
    // Antarmuka APO mendelegasi: AddRef sampai ke objek luar bila diagregasi.
    reinterpret_cast<IUnknown*>(*ppv)->AddRef();
    return S_OK;
}

STDMETHODIMP CMicStudioApo::Initialize(UINT32 cbDataSize, BYTE* pbyData) {
    // Tolak DLL Rust dengan ABI lain: lebih aman tidak dimuat sama sekali.
    ApoTrace("Initialize cb=%u (sizeof APOInitSystemEffects2=%u)", cbDataSize,
             static_cast<unsigned>(sizeof(APOInitSystemEffects2)));
    if (msapo_abi_version() != MSAPO_ABI_VERSION) {
        ApoTrace("Initialize E_FAIL: ABI Rust berbeda");
        return E_FAIL;
    }
    // Catat endpoint tempat APO dimuat. Pengguna biasa bisa menulis CLSID kita
    // ke FxProperties endpoint lain (riset Fase 4); msapo_open membandingkan
    // id ini dengan install.json dan menolak endpoint lain (audio disalin).
    // Gagal membaca id = tetap lanjut tanpa efek (fail-open), bukan E_FAIL.
    //
    // CBaseAudioProcessingObject::Initialize TIDAK dipanggil. Contoh SwapAPO
    // Microsoft (audio/sysvad/APO/SwapAPO/swapaposfx.cpp) juga tidak memanggilnya:
    // ia memeriksa cbDataSize sendiri (APOInitSystemEffects/2/3) lalu mengisi
    // m_bIsInitialized. Uji VM pertama: dengan pemanggilan basis, Windows
    // terus mengembalikan "Audio enhancements" ke Off (efek gagal dimuat);
    // dugaan penyebabnya adalah basis menolak ukuran APOInitSystemEffects2.
    // BELUM DIUJI DI WINDOWS.
    if ((pbyData == nullptr) != (cbDataSize == 0)) return E_INVALIDARG;
    // Ukuran lain (mis. APOInitSystemEffects3 di Windows baru) tetap diterima:
    // id endpoint hanya dibaca dari APOInitSystemEffects2; tanpa id, msapo_open
    // tidak dipanggil dan audio disalin apa adanya (fail-open).
    if (pbyData != nullptr && cbDataSize < sizeof(APOInitBaseStruct)) return E_INVALIDARG;
    m_endpointUtf8.clear();
    if (!EndpointIdUtf8(cbDataSize, pbyData, m_endpointUtf8)) m_endpointUtf8.clear();
    ApoTrace("Initialize S_OK endpoint=%s", m_endpointUtf8.empty() ? "(tidak diketahui)" : m_endpointUtf8.c_str());
    m_bIsInitialized = true;
    return S_OK;
}

STDMETHODIMP CMicStudioApo::IsInputFormatSupported(IAudioMediaType* pOppositeFormat,
                                                    IAudioMediaType* pRequestedInputFormat,
                                                    IAudioMediaType** ppSupportedInputFormat) {
    if (!pRequestedInputFormat || !ppSupportedInputFormat) return E_POINTER;
    *ppSupportedInputFormat = nullptr;
    UNCOMPRESSEDAUDIOFORMAT f = {};
    HRESULT hr = pRequestedInputFormat->GetUncompressedAudioFormat(&f);
    if (FAILED(hr)) {
        ApoTrace("IsInputFormatSupported GetUncompressedAudioFormat hr=0x%08lX", hr);
        return hr;
    }
    char req[96], opp[96];
    DescribeFormat(pRequestedInputFormat, req, sizeof(req));
    DescribeFormat(pOppositeFormat, opp, sizeof(opp));
    const bool ok = f.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && f.dwBytesPerSampleContainer == 4 &&
                    f.fFramesPerSecond >= 1.0f && f.fFramesPerSecond <= 192000.0f &&
                    f.fFramesPerSecond == static_cast<float>(static_cast<UINT32>(f.fFramesPerSecond)) &&
                    msapo_format_supported(static_cast<UINT32>(f.fFramesPerSecond), f.dwSamplesPerFrame) == 1;
    if (ok) {
        hr = CBaseAudioProcessingObject::IsInputFormatSupported(pOppositeFormat, pRequestedInputFormat,
                                                                ppSupportedInputFormat);
        ApoTrace("IsInputFormatSupported req=%s opp=%s -> basis hr=0x%08lX", req, opp, hr);
        return hr;
    }
    ApoTrace("IsInputFormatSupported req=%s opp=%s -> APOERR_FORMAT_NOT_SUPPORTED", req, opp);
    return APOERR_FORMAT_NOT_SUPPORTED;
}

STDMETHODIMP CMicStudioApo::IsOutputFormatSupported(IAudioMediaType* pOppositeFormat,
                                                     IAudioMediaType* pRequestedOutputFormat,
                                                     IAudioMediaType** ppSupportedOutputFormat) {
    // Hanya mencatat; keputusan tetap milik kelas basis.
    const HRESULT hr = CBaseAudioProcessingObject::IsOutputFormatSupported(pOppositeFormat, pRequestedOutputFormat,
                                                                           ppSupportedOutputFormat);
    char req[96], opp[96];
    DescribeFormat(pRequestedOutputFormat, req, sizeof(req));
    DescribeFormat(pOppositeFormat, opp, sizeof(opp));
    ApoTrace("IsOutputFormatSupported req=%s opp=%s -> basis hr=0x%08lX", req, opp, hr);
    return hr;
}

STDMETHODIMP CMicStudioApo::LockForProcess(UINT32 nIn, APO_CONNECTION_DESCRIPTOR** ppIn, UINT32 nOut,
                                           APO_CONNECTION_DESCRIPTOR** ppOut) {
    HRESULT hr = CBaseAudioProcessingObject::LockForProcess(nIn, ppIn, nOut, ppOut);
    if (FAILED(hr)) {
        ApoTrace("LockForProcess basis gagal hr=0x%08lX nIn=%u nOut=%u", hr, nIn, nOut);
        return hr;
    }
    UNCOMPRESSEDAUDIOFORMAT f = {};
    if (nIn == 1 && ppIn && ppIn[0] && ppIn[0]->pFormat &&
        SUCCEEDED(ppIn[0]->pFormat->GetUncompressedAudioFormat(&f))) {
        m_channels = f.dwSamplesPerFrame;
        m_sampleRate = static_cast<UINT32>(f.fFramesPerSecond);
        // Alokasi di sini (bukan di thread audio). Null = salin apa adanya.
        if (m_rust) {
            msapo_close(m_rust, 0);
            m_rust = nullptr;
        }
        m_silentFrames = 0;
        // std::string dialokasikan di sini, bukan di thread audio.
        std::string dir;
        if (!m_endpointUtf8.empty() && DataDirUtf8(dir)) {
            m_rust = msapo_open(m_sampleRate, m_channels, reinterpret_cast<const uint8_t*>(dir.data()),
                                dir.size(), reinterpret_cast<const uint8_t*>(m_endpointUtf8.data()),
                                m_endpointUtf8.size());
        }
        ApoTrace("LockForProcess S_OK ch=%u rate=%u rust=%s", m_channels, m_sampleRate,
                 m_rust ? "aktif" : "null (salin apa adanya)");
    } else {
        ApoTrace("LockForProcess S_OK tanpa format masuk (nIn=%u)", nIn);
    }
    return S_OK;
}

STDMETHODIMP CMicStudioApo::UnlockForProcess() {
    ApoTrace("UnlockForProcess");
    if (m_rust) {
        msapo_close(m_rust, 1);  // penutupan bersih: penanda inisialisasi kembali 0
        m_rust = nullptr;
    }
    return CBaseAudioProcessingObject::UnlockForProcess();
}

STDMETHODIMP_(void) CMicStudioApo::APOProcess(UINT32 nIn, APO_CONNECTION_PROPERTY** ppIn, UINT32 nOut,
                                              APO_CONNECTION_PROPERTY** ppOut) {
    if (nIn < 1 || nOut < 1 || !ppIn || !ppOut || !ppIn[0] || !ppOut[0]) return;
    APO_CONNECTION_PROPERTY* in = ppIn[0];
    APO_CONNECTION_PROPERTY* out = ppOut[0];
    const UINT32 frames = in->u32ValidFrameCount;
    const float* src = reinterpret_cast<const float*>(in->pBuffer);
    float* dst = reinterpret_cast<float*>(out->pBuffer);

    const size_t bytes = static_cast<size_t>(frames) * m_channels * sizeof(float);
    APO_BUFFER_FLAGS flags = in->u32BufferFlags;
    if (in->u32BufferFlags == BUFFER_SILENT) {
        // Isi buffer diam tidak terdefinisi: anggap nol. Di awal masa diam,
        // nol dialirkan lewat rantai agar sisa audio sebelumnya (tunda, state
        // NS dan gate) keluar sebagai ekor yang meluruh, bukan diputar saat
        // audio kembali. Setelah ekor habis, buffer diam diteruskan apa adanya
        // tanpa diproses (hemat daya, flag diam tetap terlihat di hilir).
        std::memset(dst, 0, bytes);
        const UINT32 flushFrames = (m_rust ? msapo_latency_frames(m_rust) : 0) + SilenceFlushFrames(m_sampleRate);
        if (m_rust != nullptr && m_silentFrames < flushFrames &&
            msapo_process(m_rust, dst, dst, frames) == MSAPO_OK) {
            flags = BUFFER_VALID;  // ekor nyata, bukan diam
        }
        m_silentFrames = (m_silentFrames > UINT32_MAX - frames) ? UINT32_MAX : m_silentFrames + frames;
    } else {
        m_silentFrames = 0;
        if (m_rust == nullptr || msapo_process(m_rust, src, dst, frames) < 0) {
            // Fail-open: salin apa adanya.
            if (dst != src) std::memcpy(dst, src, bytes);
        }
    }
    out->u32ValidFrameCount = frames;
    out->u32BufferFlags = flags;
}

STDMETHODIMP CMicStudioApo::Reset() {
    if (m_rust) msapo_reset(m_rust);
    m_silentFrames = 0;
    return CBaseAudioProcessingObject::Reset();
}

STDMETHODIMP CMicStudioApo::GetLatency(HNSTIME* pTime) {
    if (!pTime) return E_POINTER;
    const UINT32 f = m_rust ? msapo_latency_frames(m_rust) : 0;
    *pTime = (m_sampleRate > 0) ? static_cast<HNSTIME>(f) * 10000000LL / m_sampleRate : 0;
    return S_OK;
}

STDMETHODIMP CMicStudioApo::GetEffectsList(LPGUID* ppEffectsIds, UINT* pcEffects, HANDLE /*Event*/) {
    // TODO(windows): laporkan AUDIO_EFFECT_TYPE_NOISE_SUPPRESSION dkk. hanya bila aktif,
    // lewat CoTaskMemAlloc. Daftar kosong untuk sementara (paling aman).
    // https://learn.microsoft.com/windows/win32/api/audioenginebaseapo/nf-audioenginebaseapo-iaudiosystemeffects2-geteffectslist
    ApoTrace("GetEffectsList");
    if (!ppEffectsIds || !pcEffects) return E_POINTER;
    *ppEffectsIds = nullptr;
    *pcEffects = 0;
    return S_OK;
}
