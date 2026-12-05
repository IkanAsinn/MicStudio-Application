// Harness Lapisan 1 (PLAN.md, "Testing"; DECISIONS D50): memuat DLL APO
// sungguhan (`MicStudioApo.dll`) lewat LoadLibrary dan DllGetClassObject,
// seperti audiodg.exe, TANPA registrasi COM dan tanpa menyentuh registry.
//
// Pemakaian:
//   MicStudioApoHarness.exe <path DLL>            mode salin (aman di mesin mana pun)
//   MicStudioApoHarness.exe <path DLL> --active   mode aktif (HANYA runner CI atau VM)
//   --cycles=N                                      jumlah siklus buka/tutup (bawaan 2000)
//
// Mode salin: endpoint palsu tidak tercatat di install.json mana pun, jadi APO
// menyalin audio apa adanya. Menguji COM (factory, agregasi, QueryInterface,
// hitungan objek), negosiasi format, LockForProcess/APOProcess/Unlock untuk
// semua format dan ukuran buffer, buffer diam, dan ribuan siklus. Tidak
// menulis berkas apa pun (log jejak rilis hanya ditulis bila berkasnya ada).
//
// Mode aktif: menulis install.json untuk endpoint palsu dan active.json uji di
// `<ProgramData>\MicStudio` (menolak bila ada tanda pemasangan: install.json,
// active.json, guard, user), menjalankan rantai DSP lewat jalur COM lengkap,
// lalu menghapus hanya yang dibuatnya (folder `backups` sisa pelepasan tidak
// disentuh).
//
// Keluaran: satu baris "OK"/"GAGAL" per skenario, ringkasan, exit code 0 bila
// semua lolos.
#include <windows.h>
#include <audioenginebaseapo.h>
#include <audiomediatype.h>
#include <mmdeviceapi.h>
#include <psapi.h>
#include <shlobj.h>

#include <cctype>
#include <cmath>
#include <cstdarg>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <string>
#include <vector>

namespace fs = std::filesystem;

namespace {

// Sama dengan windows/apo/src/clsid.rs dan shim/clsid.h (dicek tes Rust
// `clsid::tests::clsid_matches_cpp_header`).
// {c064b6b4-c9ee-4cd9-8158-1fe81d17868a}
const GUID kClsidRelease = {0xc064b6b4, 0xc9ee, 0x4cd9, {0x81, 0x58, 0x1f, 0xe8, 0x1d, 0x17, 0x86, 0x8a}};
// {af48a6dc-0ba6-45d0-9b8c-9fece79a99b3}
const GUID kClsidDebug = {0xaf48a6dc, 0x0ba6, 0x45d0, {0x9b, 0x8c, 0x9f, 0xec, 0xe7, 0x9a, 0x99, 0xb3}};
const char* const kClsidReleaseStr = "{c064b6b4-c9ee-4cd9-8158-1fe81d17868a}";
const char* const kClsidDebugStr = "{af48a6dc-0ba6-45d0-9b8c-9fece79a99b3}";

// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT dan _PCM (ksmedia.h), ditulis langsung agar
// tidak butuh INITGUID.
const GUID kSubtypeFloat = {0x00000003, 0x0000, 0x0010, {0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71}};
const GUID kSubtypePcm = {0x00000001, 0x0000, 0x0010, {0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71}};

// Endpoint palsu milik harness, dan endpoint lain (bukan milik kita).
const wchar_t* const kOurEndpoint = L"{0.0.1.00000000}.{4d1c0de0-0000-4000-8000-0000000000a1}";
const wchar_t* const kOtherEndpoint = L"{0.0.1.00000000}.{4d1c0de0-0000-4000-8000-0000000000b2}";

const UINT32 kRates[] = {8000, 11025, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000};

int g_pass = 0;
int g_cycles = 2000;
int g_fail = 0;

void Report(bool ok, const std::string& name, const std::string& detail = "") {
    (ok ? g_pass : g_fail)++;
    std::printf("%s %s%s%s\n", ok ? "OK   " : "GAGAL", name.c_str(), detail.empty() ? "" : " : ", detail.c_str());
    std::fflush(stdout);
}

std::string Fmt(const char* f, ...) {
    char b[512];
    va_list ap;
    va_start(ap, f);
    vsnprintf(b, sizeof(b), f, ap);
    va_end(ap);
    return b;
}

// ---------------------------------------------------------------------------
// IMMDevice dan IMMDeviceCollection palsu: shim hanya memanggil GetCount,
// Item, dan GetId (APOInitSystemEffects2.pDeviceCollection, item terakhir).

class FakeDevice : public IMMDevice {
public:
    explicit FakeDevice(const wchar_t* id) : m_id(id) {}
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == __uuidof(IUnknown) || riid == __uuidof(IMMDevice)) {
            *ppv = static_cast<IMMDevice*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return InterlockedIncrement(&m_ref); }
    STDMETHODIMP_(ULONG) Release() override { return InterlockedDecrement(&m_ref); }  // milik harness
    STDMETHODIMP Activate(REFIID, DWORD, PROPVARIANT*, void**) override { return E_NOTIMPL; }
    STDMETHODIMP OpenPropertyStore(DWORD, IPropertyStore**) override { return E_NOTIMPL; }
    STDMETHODIMP GetId(LPWSTR* out) override {
        if (!out) return E_POINTER;
        const size_t n = (m_id.size() + 1) * sizeof(wchar_t);
        *out = static_cast<LPWSTR>(CoTaskMemAlloc(n));
        if (!*out) return E_OUTOFMEMORY;
        std::memcpy(*out, m_id.c_str(), n);
        return S_OK;
    }
    STDMETHODIMP GetState(DWORD* s) override {
        if (!s) return E_POINTER;
        *s = DEVICE_STATE_ACTIVE;
        return S_OK;
    }
    LONG Refs() const { return m_ref; }

private:
    std::wstring m_id;
    LONG m_ref = 1;
};

class FakeCollection : public IMMDeviceCollection {
public:
    explicit FakeCollection(FakeDevice* d) : m_dev(d) {}
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == __uuidof(IUnknown) || riid == __uuidof(IMMDeviceCollection)) {
            *ppv = static_cast<IMMDeviceCollection*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return InterlockedIncrement(&m_ref); }
    STDMETHODIMP_(ULONG) Release() override { return InterlockedDecrement(&m_ref); }
    STDMETHODIMP GetCount(UINT* c) override {
        if (!c) return E_POINTER;
        *c = 1;
        return S_OK;
    }
    STDMETHODIMP Item(UINT i, IMMDevice** d) override {
        if (!d) return E_POINTER;
        *d = nullptr;
        if (i != 0) return E_INVALIDARG;
        m_dev->AddRef();
        *d = m_dev;
        return S_OK;
    }

private:
    FakeDevice* m_dev;
    LONG m_ref = 1;
};

// Objek luar untuk agregasi COM (audiodg selalu mengagregasi, D33).
class Outer : public IUnknown {
public:
    IUnknown* inner = nullptr;
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == __uuidof(IUnknown)) {
            *ppv = static_cast<IUnknown*>(this);
            AddRef();
            return S_OK;
        }
        return inner ? inner->QueryInterface(riid, ppv) : E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return InterlockedIncrement(&m_ref); }
    STDMETHODIMP_(ULONG) Release() override {
        const LONG r = InterlockedDecrement(&m_ref);
        if (r == 0 && inner) {
            IUnknown* i = inner;
            inner = nullptr;
            i->Release();  // IUnknown non-delegasi: menghapus objek dalam
        }
        return static_cast<ULONG>(r);
    }

private:
    LONG m_ref = 1;
};

// ---------------------------------------------------------------------------
// DLL

typedef HRESULT(STDAPICALLTYPE* PfnGetClassObject)(REFCLSID, REFIID, void**);
typedef HRESULT(STDAPICALLTYPE* PfnCanUnload)();

struct Dll {
    HMODULE mod = nullptr;
    PfnGetClassObject getClassObject = nullptr;
    PfnCanUnload canUnload = nullptr;
    IClassFactory* factory = nullptr;
    GUID clsid = {};
    bool debug = false;
};

Dll g_dll;

IAudioMediaType* MakeType(const GUID& sub, UINT32 rate, UINT32 ch, UINT32 container = 4, UINT32 bits = 32) {
    UNCOMPRESSEDAUDIOFORMAT f = {};
    f.guidFormatType = sub;
    f.dwSamplesPerFrame = ch;
    f.dwBytesPerSampleContainer = container;
    f.dwValidBitsPerSample = bits;
    f.fFramesPerSecond = static_cast<float>(rate);
    f.dwChannelMask = 0;
    IAudioMediaType* t = nullptr;
    if (FAILED(CreateAudioMediaTypeFromUncompressedAudioFormat(&f, &t))) return nullptr;
    return t;
}

// Satu instance APO yang sedang dipakai.
struct Apo {
    IAudioProcessingObject* apo = nullptr;
    IAudioProcessingObjectRT* rt = nullptr;
    IAudioProcessingObjectConfiguration* cfg = nullptr;
    IAudioMediaType* type = nullptr;
    UINT32 rate = 0, ch = 0, maxFrames = 0;
    std::vector<float> in, out;
    bool locked = false;

    ~Apo() { Close(); }
    void Close() {
        if (locked && cfg) cfg->UnlockForProcess();
        locked = false;
        if (type) type->Release();
        if (cfg) cfg->Release();
        if (rt) rt->Release();
        if (apo) apo->Release();
        type = nullptr;
        cfg = nullptr;
        rt = nullptr;
        apo = nullptr;
    }
};

HRESULT InitApo(IAudioProcessingObject* apo, const wchar_t* endpoint) {
    FakeDevice dev(endpoint);
    FakeCollection col(&dev);
    APOInitSystemEffects2 init = {};
    init.APOInit.cbSize = sizeof(init);
    init.APOInit.clsid = g_dll.clsid;
    init.pDeviceCollection = &col;
    // Shim tidak menyimpan koleksi; objek di stack aman setelah kembali.
    return apo->Initialize(sizeof(init), reinterpret_cast<BYTE*>(&init));
}

// Buat, Initialize, negosiasi format, LockForProcess. "" = sukses.
std::string Open(Apo& a, UINT32 rate, UINT32 ch, const wchar_t* endpoint) {
    a.rate = rate;
    a.ch = ch;
    a.maxFrames = rate / 10;  // 100 ms, lebih besar dari periode audiodg
    HRESULT hr = g_dll.factory->CreateInstance(nullptr, __uuidof(IAudioProcessingObject),
                                               reinterpret_cast<void**>(&a.apo));
    if (FAILED(hr)) return Fmt("CreateInstance hr=0x%08lX", hr);
    if (FAILED(hr = a.apo->QueryInterface(__uuidof(IAudioProcessingObjectRT), reinterpret_cast<void**>(&a.rt))))
        return Fmt("QI RT hr=0x%08lX", hr);
    if (FAILED(hr = a.apo->QueryInterface(__uuidof(IAudioProcessingObjectConfiguration),
                                          reinterpret_cast<void**>(&a.cfg))))
        return Fmt("QI Configuration hr=0x%08lX", hr);
    if (FAILED(hr = InitApo(a.apo, endpoint))) return Fmt("Initialize hr=0x%08lX", hr);
    a.type = MakeType(kSubtypeFloat, rate, ch);
    if (!a.type) return "CreateAudioMediaType gagal";
    IAudioMediaType* sup = nullptr;
    hr = a.apo->IsInputFormatSupported(a.type, a.type, &sup);
    if (sup) sup->Release();
    if (hr != S_OK) return Fmt("IsInputFormatSupported hr=0x%08lX", hr);
    sup = nullptr;
    hr = a.apo->IsOutputFormatSupported(a.type, a.type, &sup);
    if (sup) sup->Release();
    if (hr != S_OK) return Fmt("IsOutputFormatSupported hr=0x%08lX", hr);
    a.in.assign(static_cast<size_t>(a.maxFrames) * ch, 0.0f);
    a.out.assign(static_cast<size_t>(a.maxFrames) * ch, 0.0f);
    APO_CONNECTION_DESCRIPTOR di = {APO_CONNECTION_BUFFER_TYPE_ALLOCATED, reinterpret_cast<UINT_PTR>(a.in.data()),
                                    a.maxFrames, a.type, APO_CONNECTION_DESCRIPTOR_SIGNATURE};
    APO_CONNECTION_DESCRIPTOR dout = {APO_CONNECTION_BUFFER_TYPE_ALLOCATED, reinterpret_cast<UINT_PTR>(a.out.data()),
                                      a.maxFrames, a.type, APO_CONNECTION_DESCRIPTOR_SIGNATURE};
    APO_CONNECTION_DESCRIPTOR* pi = &di;
    APO_CONNECTION_DESCRIPTOR* po = &dout;
    if (FAILED(hr = a.cfg->LockForProcess(1, &pi, 1, &po))) return Fmt("LockForProcess hr=0x%08lX", hr);
    a.locked = true;
    return "";
}

// Satu panggilan APOProcess. `inplace`: masukan dan keluaran buffer yang sama.
// Mengembalikan flag keluaran.
APO_BUFFER_FLAGS Process(Apo& a, const float* src, UINT32 frames, float* dst, bool inplace, bool silent = false) {
    const size_t n = static_cast<size_t>(frames) * a.ch;
    std::memcpy(a.in.data(), src, n * sizeof(float));
    float* outBuf = inplace ? a.in.data() : a.out.data();
    APO_CONNECTION_PROPERTY pin = {reinterpret_cast<UINT_PTR>(a.in.data()), frames,
                                   silent ? BUFFER_SILENT : BUFFER_VALID, APO_CONNECTION_PROPERTY_SIGNATURE};
    APO_CONNECTION_PROPERTY pout = {reinterpret_cast<UINT_PTR>(outBuf), 0, BUFFER_INVALID,
                                    APO_CONNECTION_PROPERTY_SIGNATURE};
    APO_CONNECTION_PROPERTY* ppin = &pin;
    APO_CONNECTION_PROPERTY* ppout = &pout;
    a.rt->APOProcess(1, &ppin, 1, &ppout);
    std::memcpy(dst, outBuf, n * sizeof(float));
    return pout.u32ValidFrameCount == frames ? pout.u32BufferFlags : BUFFER_INVALID;
}

// Sinyal uji: sinus 440 Hz (amplitudo 0,1) dengan fase berbeda per kanal dan
// derau kecil deterministik, agar penggabungan kanal ikut teruji.
std::vector<float> Signal(UINT32 rate, UINT32 ch, size_t frames, UINT32 seed) {
    std::vector<float> v(frames * ch);
    UINT32 s = seed * 2654435761u | 1u;
    for (size_t i = 0; i < frames; ++i) {
        const double t = static_cast<double>(i) / rate;
        for (UINT32 c = 0; c < ch; ++c) {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            const double noise = (static_cast<double>(s) / 4294967295.0 - 0.5) * 0.002;
            v[i * ch + c] = static_cast<float>(0.1 * std::sin(2.0 * 3.14159265358979 * 440.0 * t + 0.3 * c) + noise);
        }
    }
    return v;
}

// Alirkan `x` lewat APO dengan ukuran panggilan berubah-ubah.
std::vector<float> Run(Apo& a, const std::vector<float>& x, bool inplaceAlternate, bool* flagsOk) {
    const UINT32 sizes[] = {a.rate / 100, 1, 7, 480, a.maxFrames, 333, a.rate / 100, 1024};
    std::vector<float> y(x.size());
    size_t frames = x.size() / a.ch, off = 0;
    int k = 0;
    bool ok = true;
    while (off < frames) {
        UINT32 n = sizes[k % (sizeof(sizes) / sizeof(sizes[0]))];
        if (n > a.maxFrames) n = a.maxFrames;
        if (n > frames - off) n = static_cast<UINT32>(frames - off);
        const bool inplace = inplaceAlternate ? (k % 2 == 0) : true;
        if (Process(a, &x[off * a.ch], n, &y[off * a.ch], inplace) != BUFFER_VALID) ok = false;
        off += n;
        ++k;
    }
    if (flagsOk) *flagsOk = ok;
    return y;
}

double MonoRms(const std::vector<float>& v, UINT32 ch, size_t from, size_t to) {
    double sum = 0;
    for (size_t i = from; i < to; ++i) {
        double m = 0;
        for (UINT32 c = 0; c < ch; ++c) m += v[i * ch + c];
        m /= ch;
        sum += m * m;
    }
    return std::sqrt(sum / static_cast<double>(to > from ? to - from : 1));
}

double Db(double r) { return 20.0 * std::log10(r > 1e-12 ? r : 1e-12); }

bool AllFinite(const std::vector<float>& v) {
    for (float f : v)
        if (!std::isfinite(f)) return false;
    return true;
}

bool ChannelsEqual(const std::vector<float>& v, UINT32 ch) {
    for (size_t i = 0; i + ch <= v.size(); i += ch)
        for (UINT32 c = 1; c < ch; ++c)
            if (v[i + c] != v[i]) return false;
    return true;
}

std::string FormatName(UINT32 rate, UINT32 ch) { return Fmt("%u Hz x%u", rate, ch); }

struct Format {
    UINT32 rate, ch;
};

std::vector<Format> ProcessFormats() {
    std::vector<Format> f;
    for (UINT32 r : kRates) {
        f.push_back({r, 1});
        f.push_back({r, 2});
    }
    f.push_back({48000, 4});
    f.push_back({16000, 8});
    f.push_back({96000, 16});
    return f;
}

SIZE_T PrivateBytes() {
    PROCESS_MEMORY_COUNTERS_EX pmc = {};
    pmc.cb = sizeof(pmc);
    if (!GetProcessMemoryInfo(GetCurrentProcess(), reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc), sizeof(pmc)))
        return 0;
    return pmc.PrivateUsage;
}

// ---------------------------------------------------------------------------
// Skenario umum (kedua mode)

void TestCom() {
    // CLSID lain ditolak.
    IClassFactory* f = nullptr;
    const GUID other = {0x12345678, 0, 0, {0, 0, 0, 0, 0, 0, 0, 1}};
    HRESULT hr = g_dll.getClassObject(other, __uuidof(IClassFactory), reinterpret_cast<void**>(&f));
    Report(hr == CLASS_E_CLASSNOTAVAILABLE && !f, "com: CLSID lain ditolak", Fmt("hr=0x%08lX", hr));

    // Semua antarmuka APO tersedia dari satu objek.
    IUnknown* u = nullptr;
    hr = g_dll.factory->CreateInstance(nullptr, __uuidof(IUnknown), reinterpret_cast<void**>(&u));
    bool ok = SUCCEEDED(hr) && u;
    const IID iids[] = {__uuidof(IAudioProcessingObject), __uuidof(IAudioProcessingObjectRT),
                        __uuidof(IAudioProcessingObjectConfiguration), __uuidof(IAudioSystemEffects),
                        __uuidof(IAudioSystemEffects2)};
    for (const IID& iid : iids) {
        IUnknown* p = nullptr;
        if (!u || FAILED(u->QueryInterface(iid, reinterpret_cast<void**>(&p))) || !p) ok = false;
        if (p) p->Release();
    }
    IUnknown* m = nullptr;
    if (u && u->QueryInterface(__uuidof(IMarshal), reinterpret_cast<void**>(&m)) != E_NOINTERFACE) ok = false;
    if (m) m->Release();
    if (u) u->Release();
    Report(ok, "com: QueryInterface antarmuka APO", Fmt("hr=0x%08lX", hr));

    // Agregasi: hanya IUnknown boleh diminta; objek hidup lewat objek luar.
    Outer outer;
    IUnknown* bad = nullptr;
    hr = g_dll.factory->CreateInstance(&outer, __uuidof(IAudioProcessingObject), reinterpret_cast<void**>(&bad));
    Report(hr == CLASS_E_NOAGGREGATION && !bad, "com: agregasi dengan riid bukan IUnknown ditolak",
           Fmt("hr=0x%08lX", hr));
    hr = g_dll.factory->CreateInstance(&outer, __uuidof(IUnknown), reinterpret_cast<void**>(&outer.inner));
    ok = SUCCEEDED(hr) && outer.inner;
    IAudioProcessingObject* apo = nullptr;
    if (ok && FAILED(outer.QueryInterface(__uuidof(IAudioProcessingObject), reinterpret_cast<void**>(&apo)))) ok = false;
    if (apo) {
        // AddRef/Release antarmuka harus sampai ke objek luar.
        IUnknown* back = nullptr;
        apo->QueryInterface(__uuidof(IUnknown), reinterpret_cast<void**>(&back));
        if (back != static_cast<IUnknown*>(&outer)) ok = false;
        if (back) back->Release();
        if (FAILED(InitApo(apo, kOtherEndpoint))) ok = false;
        apo->Release();
    }
    outer.Release();  // hitungan terakhir: objek dalam dihapus
    Report(ok, "com: agregasi (identitas objek luar, Initialize)", Fmt("hr=0x%08lX", hr));

    // Initialize: argumen tidak konsisten ditolak, tanpa data diterima.
    Apo a;
    g_dll.factory->CreateInstance(nullptr, __uuidof(IAudioProcessingObject), reinterpret_cast<void**>(&a.apo));
    BYTE junk[4] = {};
    const HRESULT h1 = a.apo ? a.apo->Initialize(0, junk) : E_FAIL;
    const HRESULT h2 = a.apo ? a.apo->Initialize(sizeof(junk), nullptr) : E_FAIL;
    const HRESULT h3 = a.apo ? a.apo->Initialize(sizeof(junk), junk) : E_FAIL;
    const HRESULT h4 = a.apo ? a.apo->Initialize(0, nullptr) : E_FAIL;
    Report(h1 == E_INVALIDARG && h2 == E_INVALIDARG && h3 == E_INVALIDARG && h4 == S_OK,
           "com: Initialize memeriksa argumen", Fmt("0x%08lX 0x%08lX 0x%08lX 0x%08lX", h1, h2, h3, h4));

    // GetEffectsList kosong; GetLatency tanpa Lock = 0.
    IAudioSystemEffects2* fx = nullptr;
    LPGUID ids = nullptr;
    UINT cnt = 99;
    HNSTIME lat = -1;
    if (a.apo) a.apo->QueryInterface(__uuidof(IAudioSystemEffects2), reinterpret_cast<void**>(&fx));
    const HRESULT h5 = fx ? fx->GetEffectsList(&ids, &cnt, nullptr) : E_FAIL;
    const HRESULT h6 = a.apo ? a.apo->GetLatency(&lat) : E_FAIL;
    if (fx) fx->Release();
    Report(h5 == S_OK && cnt == 0 && !ids && h6 == S_OK && lat == 0, "com: GetEffectsList kosong, GetLatency 0");
}

void TestFormats() {
    Apo a;
    g_dll.factory->CreateInstance(nullptr, __uuidof(IAudioProcessingObject), reinterpret_cast<void**>(&a.apo));
    if (!a.apo || FAILED(InitApo(a.apo, kOtherEndpoint))) {
        Report(false, "format: instance");
        return;
    }
    int good = 0, bad = 0;
    std::string fails;
    auto check = [&](IAudioMediaType* t, bool expect, const std::string& name) {
        if (!t) {
            // Format yang bahkan tidak bisa dibuat SDK tidak relevan.
            return;
        }
        IAudioMediaType* sup = nullptr;
        const HRESULT hr = a.apo->IsInputFormatSupported(t, t, &sup);
        if (sup) sup->Release();
        const bool accepted = hr == S_OK;
        const bool rejectedRight = hr == APOERR_FORMAT_NOT_SUPPORTED;
        if ((expect && accepted) || (!expect && rejectedRight)) {
            ++good;
        } else {
            ++bad;
            fails += Fmt(" [%s hr=0x%08lX]", name.c_str(), hr);
        }
        t->Release();
    };
    for (UINT32 r : kRates)
        for (UINT32 c : {1u, 2u, 3u, 4u, 6u, 8u, 16u}) check(MakeType(kSubtypeFloat, r, c), true, FormatName(r, c));
    for (UINT32 r : {7999u, 47000u, 50000u, 384000u}) check(MakeType(kSubtypeFloat, r, 1), false, FormatName(r, 1));
    check(MakeType(kSubtypeFloat, 48000, 17), false, "48000 Hz x17");
    check(MakeType(kSubtypeFloat, 48000, 32), false, "48000 Hz x32");
    check(MakeType(kSubtypePcm, 48000, 1, 2, 16), false, "pcm16");
    check(MakeType(kSubtypePcm, 48000, 2, 4, 32), false, "pcm32");
    check(MakeType(kSubtypeFloat, 48000, 1, 8, 64), false, "float64");
    Report(bad == 0, "format: IsInputFormatSupported menerima tepat daftar D49",
           Fmt("%d benar, %d salah%s", good, bad, fails.c_str()));
}

// Mode salin: keluaran identik bit dengan masukan untuk semua format, ukuran
// panggilan, dan buffer di tempat atau terpisah; buffer diam tetap diam.
void TestCopyAllFormats(const wchar_t* endpoint, const std::string& label) {
    int ok = 0;
    std::string fails;
    for (const Format& f : ProcessFormats()) {
        Apo a;
        const std::string err = Open(a, f.rate, f.ch, endpoint);
        if (!err.empty()) {
            fails += " [" + FormatName(f.rate, f.ch) + ": " + err + "]";
            continue;
        }
        const auto x = Signal(f.rate, f.ch, f.rate / 2, f.rate + f.ch);
        bool flags = false;
        const auto y = Run(a, x, true, &flags);
        std::vector<float> z(static_cast<size_t>(a.maxFrames) * f.ch, 1.0f);
        std::vector<float> zin(z.size(), 0.5f);  // isi buffer diam tidak terdefinisi
        const APO_BUFFER_FLAGS sf = Process(a, zin.data(), a.maxFrames, z.data(), false, true);
        bool zero = true;
        for (float v : z) zero = zero && v == 0.0f;
        HNSTIME lat = -1;
        a.apo->GetLatency(&lat);
        if (std::memcmp(x.data(), y.data(), x.size() * sizeof(float)) == 0 && flags && sf == BUFFER_SILENT && zero &&
            lat == 0)
            ++ok;
        else
            fails += Fmt(" [%s: identik=%d flag=%d diam=%d/%d lat=%lld]", FormatName(f.rate, f.ch).c_str(),
                         std::memcmp(x.data(), y.data(), x.size() * sizeof(float)) == 0, flags, sf, zero, lat);
    }
    Report(fails.empty(), "salin: " + label + " identik bit di semua format",
           Fmt("%d format%s", ok, fails.c_str()));
}

void TestLockErrors() {
    Apo a;
    const std::string err = Open(a, 48000, 1, kOtherEndpoint);
    if (!err.empty()) {
        Report(false, "lock: buka", err);
        return;
    }
    // Lock kedua tanpa Unlock ditolak kelas basis, tanpa crash.
    APO_CONNECTION_DESCRIPTOR d = {APO_CONNECTION_BUFFER_TYPE_ALLOCATED, reinterpret_cast<UINT_PTR>(a.in.data()),
                                   a.maxFrames, a.type, APO_CONNECTION_DESCRIPTOR_SIGNATURE};
    APO_CONNECTION_DESCRIPTOR* p = &d;
    const HRESULT hr = a.cfg->LockForProcess(1, &p, 1, &p);
    // APOProcess dengan argumen kosong tidak menyentuh apa pun.
    a.rt->APOProcess(0, nullptr, 0, nullptr);
    APO_CONNECTION_PROPERTY* none = nullptr;
    a.rt->APOProcess(1, &none, 1, &none);
    const HRESULT r1 = a.apo->Reset();
    const HRESULT u1 = a.cfg->UnlockForProcess();
    a.locked = false;
    const HRESULT u2 = a.cfg->UnlockForProcess();
    Report(FAILED(hr) && r1 == S_OK && u1 == S_OK && FAILED(u2), "lock: Lock ganda dan Unlock ganda ditolak",
           Fmt("lock2=0x%08lX unlock=0x%08lX unlock2=0x%08lX", hr, u1, u2));
}

// Ribuan siklus buat/Initialize/Lock/proses/Unlock/lepas: tidak bocor dan DLL
// boleh dibongkar sesudahnya.
void TestCycles(int n, const wchar_t* endpoint, const std::string& label) {
    const auto formats = ProcessFormats();
    SIZE_T base = 0, mid = 0;
    int fails = 0;
    std::string first;
    // `kWarmup` siklus pertama hanya memanaskan heap; memori diukur sesudahnya.
    constexpr int kWarmup = 2000;
    for (int i = 0; i < n + kWarmup; ++i) {
        const Format& f = formats[i % formats.size()];
        Apo a;
        const std::string err = Open(a, f.rate, f.ch, endpoint);
        if (!err.empty()) {
            if (fails++ == 0) first = FormatName(f.rate, f.ch) + ": " + err;
            continue;
        }
        const auto x = Signal(f.rate, f.ch, f.rate / 100 * 3, i);
        std::vector<float> y(x.size());
        for (int k = 0; k < 3; ++k)
            Process(a, &x[static_cast<size_t>(k) * (f.rate / 100) * f.ch], f.rate / 100,
                    &y[static_cast<size_t>(k) * (f.rate / 100) * f.ch], k % 2 == 0);
        if (!AllFinite(y) && fails++ == 0) first = "keluaran bukan bilangan";
        a.Close();
        if (i == kWarmup - 1) base = PrivateBytes();
        if (i == kWarmup + n / 2 - 1) mid = PrivateBytes();
    }
    // Heap yang sudah hangat tidak boleh terus tumbuh (kebocoran per siklus).
    // Uji di host: 5.000 sampai 100.000 siklus tumbuh 1,4-2,9 MB total,
    // mendatar (fragmentasi). Satu pengukuran saja berisik: di CI, kode yang
    // sama memberi -1,04 sampai +1,13 MB (lonjakan heap sekali waktu). Kebocoran
    // per siklus menumbuhkan KEDUA paruh; lonjakan sekali hanya satu paruh. Batas
    // 0,5 MB per paruh tetap menangkap kebocoran >= ~512 byte per siklus.
    const SIZE_T end = PrivateBytes();
    const auto mb = [](SIZE_T from, SIZE_T to) {
        return (static_cast<double>(to) - static_cast<double>(from)) / (1024.0 * 1024.0);
    };
    const double grow1 = base && mid ? mb(base, mid) : 0, grow2 = mid ? mb(mid, end) : 0;
    const bool leak = grow1 >= 0.5 && grow2 >= 0.5;
    const HRESULT unload = g_dll.canUnload();
    Report(fails == 0 && !leak && unload == S_OK, Fmt("siklus: %d kali %s (+%d pemanasan)", n, label.c_str(), kWarmup),
           Fmt("gagal=%d %s; memori sesudah pemanasan %+.2f MB (paruh %+.2f / %+.2f); DllCanUnloadNow=0x%08lX", fails,
               first.c_str(), grow1 + grow2, grow1, grow2, unload));
}

// ---------------------------------------------------------------------------
// Mode aktif

fs::path DataDir() {
    PWSTR w = nullptr;
    fs::path p;
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_ProgramData, KF_FLAG_DEFAULT, nullptr, &w)) && w)
        p = fs::path(w) / L"MicStudio";
    CoTaskMemFree(w);
    return p;
}

// Konfigurasi aktif ada di subfolder user (D42; ffi::active_path).
fs::path ActivePath(const fs::path& dir) { return dir / L"user" / L"active.json"; }

std::string ActiveJson(bool effects, int gainDb) {
    return Fmt("{\"format\":\"micstudio-active\",\"version\":1,\"effects_enabled\":%s,\"profile\":\"hemat\","
               "\"preset\":{\"format\":\"micstudio-preset\",\"version\":1,\"name\":\"harness\",\"gain_db\":%d,"
               "\"high_pass\":{\"enabled\":false},\"noise\":{\"enabled\":false},\"gate\":{\"enabled\":false},"
               "\"eq\":[],\"compressor\":{\"enabled\":false},\"limiter\":{\"enabled\":false}}}",
               effects ? "true" : "false", gainDb);
}

bool WriteFile(const fs::path& p, const std::string& s) {
    std::ofstream o(p, std::ios::binary | std::ios::trunc);
    o.write(s.data(), static_cast<std::streamsize>(s.size()));
    return o.good();
}

std::string ReadFile(const fs::path& p) {
    std::ifstream i(p, std::ios::binary);
    return std::string((std::istreambuf_iterator<char>(i)), std::istreambuf_iterator<char>());
}

// Ukur penguatan (dB) mono keluaran terhadap mono masukan, setengah akhir.
double GainDb(const std::vector<float>& x, const std::vector<float>& y, UINT32 ch) {
    const size_t n = x.size() / ch;
    return Db(MonoRms(y, ch, n / 2, n)) - Db(MonoRms(x, ch, n / 2, n));
}

void TestActiveGain(const fs::path& dir) {
    WriteFile(ActivePath(dir), ActiveJson(true, 12));
    std::string fails;
    int ok = 0;
    double lo = 99, hi = -99;
    for (const Format& f : ProcessFormats()) {
        Apo a;
        const std::string err = Open(a, f.rate, f.ch, kOurEndpoint);
        if (!err.empty()) {
            fails += " [" + FormatName(f.rate, f.ch) + ": " + err + "]";
            continue;
        }
        const auto x = Signal(f.rate, f.ch, f.rate, f.rate * 3 + f.ch);
        bool flags = false;
        const auto y = Run(a, x, true, &flags);
        const double g = GainDb(x, y, f.ch);
        HNSTIME lat = -1;
        a.apo->GetLatency(&lat);
        const bool good = flags && std::fabs(g - 12.0) < 0.5 && AllFinite(y) && (f.ch == 1 || ChannelsEqual(y, f.ch)) &&
                          lat > 0 && lat < 2000000;  // < 200 ms
        lo = g < lo ? g : lo;
        hi = g > hi ? g : hi;
        if (good)
            ++ok;
        else
            fails += Fmt(" [%s: %.2f dB flag=%d kanal-sama=%d lat=%lld]", FormatName(f.rate, f.ch).c_str(), g, flags,
                         f.ch == 1 || ChannelsEqual(y, f.ch), lat);
    }
    Report(fails.empty(), "aktif: gain +12 dB di semua format (kanal disalin, latensi dilaporkan)",
           Fmt("%d format, %.2f..%.2f dB%s", ok, lo, hi, fails.c_str()));
}

// Konfigurasi hilang, rusak, atau efek mati: tidak ada penguatan (fail-open).
void TestActiveFailOpen(const fs::path& dir) {
    struct Case {
        const char* name;
        std::string content;  // kosong = berkas dihapus
    };
    const Case cases[] = {{"hilang", ""},
                          {"rusak", "{rusak"},
                          {"gain di luar rentang", ActiveJson(true, 400)},
                          {"efek mati", ActiveJson(false, 12)}};
    for (const Case& c : cases) {
        std::error_code ec;
        fs::remove(ActivePath(dir), ec);
        if (!c.content.empty()) WriteFile(ActivePath(dir), c.content);
        std::string fails;
        for (const Format& f : {Format{48000, 1}, Format{44100, 2}, Format{16000, 1}, Format{96000, 2}}) {
            Apo a;
            const std::string err = Open(a, f.rate, f.ch, kOurEndpoint);
            if (!err.empty()) {
                fails += " [" + FormatName(f.rate, f.ch) + ": " + err + "]";
                continue;
            }
            const auto x = Signal(f.rate, f.ch, f.rate, 7);
            const auto y = Run(a, x, true, nullptr);
            const double g = GainDb(x, y, f.ch);
            if (std::fabs(g) > 0.5 || !AllFinite(y)) fails += Fmt(" [%s: %.2f dB]", FormatName(f.rate, f.ch).c_str(), g);
        }
        Report(fails.empty(), Fmt("aktif: konfigurasi %s -> audio lewat tanpa penguatan", c.name), fails);
    }
    WriteFile(ActivePath(dir), ActiveJson(true, 12));
}

// Endpoint lain (CLSID kita ditulis pengguna biasa ke mic lain): salin persis.
void TestActiveOtherEndpoint(const fs::path& dir) {
    WriteFile(ActivePath(dir), ActiveJson(true, 12));
    TestCopyAllFormats(kOtherEndpoint, "endpoint lain");
}

void TestActiveNonFinite(const fs::path& dir) {
    WriteFile(ActivePath(dir), ActiveJson(true, 12));
    std::string fails;
    for (const Format& f : {Format{48000, 1}, Format{44100, 2}, Format{96000, 4}}) {
        Apo a;
        const std::string err = Open(a, f.rate, f.ch, kOurEndpoint);
        if (!err.empty()) {
            fails += " [" + err + "]";
            continue;
        }
        auto x = Signal(f.rate, f.ch, f.rate / 2, 3);
        for (size_t i = 0; i < x.size(); i += 97) x[i] = (i / 97) % 3 == 0 ? NAN : ((i / 97) % 3 == 1 ? INFINITY : -INFINITY);
        const auto y = Run(a, x, true, nullptr);
        // Sesudah masukan kembali normal, rantai pulih.
        const auto x2 = Signal(f.rate, f.ch, f.rate, 4);
        const auto y2 = Run(a, x2, true, nullptr);
        const double g = GainDb(x2, y2, f.ch);
        if (!AllFinite(y) || !AllFinite(y2) || std::fabs(g - 12.0) > 0.5)
            fails += Fmt(" [%s: finite=%d/%d pulih %.2f dB]", FormatName(f.rate, f.ch).c_str(), AllFinite(y),
                         AllFinite(y2), g);
    }
    Report(fails.empty(), "aktif: NaN/Inf tidak pernah keluar, rantai pulih", fails);
}

// active.json diubah saat stream terbuka: diterapkan tanpa membuka ulang (D34).
void TestActiveReload(const fs::path& dir) {
    WriteFile(ActivePath(dir), ActiveJson(true, 12));
    std::string out;
    bool ok = true;
    for (const Format& f : {Format{48000, 1}, Format{44100, 2}}) {
        Apo a;
        const std::string err = Open(a, f.rate, f.ch, kOurEndpoint);
        if (!err.empty()) {
            Report(false, "aktif: ubah konfigurasi saat stream terbuka", err);
            return;
        }
        double g[3];
        const char* steps[3] = {"+12", "mati", "+12"};
        for (int s = 0; s < 3; ++s) {
            if (s == 1) WriteFile(ActivePath(dir), ActiveJson(false, 12));
            if (s == 2) WriteFile(ActivePath(dir), ActiveJson(true, 12));
            if (s > 0) Sleep(1500);  // > interval pantau 500 ms
            const auto x = Signal(f.rate, f.ch, f.rate, 10 + s);
            const auto y = Run(a, x, true, nullptr);
            g[s] = GainDb(x, y, f.ch);
            out += Fmt(" %s %s=%.2f", FormatName(f.rate, f.ch).c_str(), steps[s], g[s]);
        }
        ok = ok && std::fabs(g[0] - 12) < 0.5 && std::fabs(g[1]) < 0.5 && std::fabs(g[2] - 12) < 0.5;
    }
    Report(ok, "aktif: ubah konfigurasi saat stream terbuka", out);
}

void TestActiveGuard(const fs::path& dir) {
    const std::string g = ReadFile(dir / "guard" / "apo-guard.json");
    std::string compact;
    for (char c : g)
        if (!isspace(static_cast<unsigned char>(c))) compact += c;
    const bool ok = compact.find("\"pending\":0") != std::string::npos &&
                    compact.find("\"disabled\":false") != std::string::npos;
    Report(ok, "aktif: penanda inisialisasi kembali 0 setelah semua stream ditutup bersih", compact);
}

int RunActive() {
    const fs::path dir = DataDir();
    if (dir.empty()) {
        Report(false, "aktif: folder ProgramData tidak diketahui");
        return 2;
    }
    // Jangan pernah menyentuh pemasangan sungguhan: tolak bila ada tanda
    // pemasangan. Folder `backups` sisa pelepasan boleh ada dan tidak disentuh.
    std::error_code ec;
    for (const wchar_t* item : {L"install.json", L"active.json", L"guard", L"user"}) {
        if (fs::exists(dir / item, ec) || fs::is_symlink(dir / item, ec)) {
            std::printf("MENOLAK mode aktif: %ls ada (Mic Studio terpasang?). Mode aktif hanya untuk runner CI "
                        "atau VM tanpa pemasangan.\n",
                        (dir / item).c_str());
            return 2;
        }
    }
    if (fs::is_symlink(dir, ec)) {
        std::printf("MENOLAK mode aktif: %ls adalah tautan\n", dir.c_str());
        return 2;
    }
    const bool createdDir = !fs::exists(dir, ec);
    fs::create_directories(dir / "guard", ec);
    if (!ec) fs::create_directories(dir / "user", ec);
    const std::string install =
        Fmt("{\"format\":\"micstudio-install\",\"version\":3,\"endpoint_id\":\"%ls\",\"clsid\":\"%s\","
            "\"created_modes\":true}",
            kOurEndpoint, g_dll.debug ? kClsidDebugStr : kClsidReleaseStr);
    auto cleanup = [&]() {
        std::error_code e;
        fs::remove(dir / "install.json", e);
        fs::remove(ActivePath(dir), e);
        fs::remove_all(dir / "guard", e);
        fs::remove_all(dir / "user", e);
        if (createdDir) fs::remove(dir, e);  // hanya bila kosong dan dibuat harness
        return !fs::exists(dir / "install.json") && !fs::exists(ActivePath(dir)) && !fs::exists(dir / "guard") &&
               !fs::exists(dir / "user") &&
               (!createdDir || !fs::exists(dir));
    };
    if (ec || !WriteFile(dir / "install.json", install)) {
        Report(false, "aktif: menyiapkan folder data", ec.message());
        cleanup();
        return 2;
    }
    std::printf("mode aktif: folder data uji %ls (%s)\n", dir.c_str(), createdDir ? "dibuat harness" : "sudah ada");
    TestActiveGain(dir);
    TestActiveFailOpen(dir);
    TestActiveOtherEndpoint(dir);
    TestActiveNonFinite(dir);
    TestActiveReload(dir);
    TestCycles(g_cycles, kOurEndpoint, "dengan rantai aktif");
    TestActiveGuard(dir);
    Report(cleanup(), "aktif: berkas uji dihapus, isi lain folder data tidak disentuh");
    return 0;
}

}  // namespace

int wmain(int argc, wchar_t** argv) {
    if (argc < 2) {
        std::printf("pemakaian: MicStudioApoHarness.exe <MicStudioApo.dll> [--active] [--cycles=N]\n");
        return 2;
    }
    bool active = false;
    for (int i = 2; i < argc; ++i) {
        if (std::wcscmp(argv[i], L"--active") == 0) active = true;
        if (std::wcsncmp(argv[i], L"--cycles=", 9) == 0) g_cycles = _wtoi(argv[i] + 9) > 0 ? _wtoi(argv[i] + 9) : 2000;
    }
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    // Jalur lengkap: DLL dimuat dari path yang diberikan, bukan dari registry.
    g_dll.mod = LoadLibraryExW(argv[1], nullptr, LOAD_WITH_ALTERED_SEARCH_PATH);
    if (!g_dll.mod) {
        std::printf("GAGAL memuat %ls (error %lu)\n", argv[1], GetLastError());
        return 2;
    }
    g_dll.getClassObject = reinterpret_cast<PfnGetClassObject>(GetProcAddress(g_dll.mod, "DllGetClassObject"));
    g_dll.canUnload = reinterpret_cast<PfnCanUnload>(GetProcAddress(g_dll.mod, "DllCanUnloadNow"));
    const bool noRegister = GetProcAddress(g_dll.mod, "DllRegisterServer") == nullptr;
    Report(g_dll.getClassObject && g_dll.canUnload && noRegister,
           "dll: ekspor DllGetClassObject/DllCanUnloadNow, tanpa DllRegisterServer");
    if (!g_dll.getClassObject || !g_dll.canUnload) return 2;
    for (const GUID* c : {&kClsidRelease, &kClsidDebug}) {
        if (SUCCEEDED(g_dll.getClassObject(*c, __uuidof(IClassFactory), reinterpret_cast<void**>(&g_dll.factory)))) {
            g_dll.clsid = *c;
            g_dll.debug = c == &kClsidDebug;
            break;
        }
    }
    Report(g_dll.factory != nullptr, "dll: class factory", g_dll.debug ? "CLSID debug" : "CLSID rilis");
    if (!g_dll.factory) return 2;

    TestCom();
    TestFormats();
    TestCopyAllFormats(kOtherEndpoint, "mode salin");
    TestLockErrors();
    TestCycles(g_cycles, kOtherEndpoint, "mode salin");
    // Mode aktif yang diminta tapi tidak berjalan (ditolak) bukan "lolos".
    const int activeRc = active ? RunActive() : 0;

    std::printf("\nringkasan: %d lolos, %d gagal (mode %s)\n", g_pass, g_fail,
                !active ? "salin" : (activeRc == 0 ? "salin + aktif" : "salin; aktif TIDAK berjalan"));
    if (activeRc != 0) return activeRc;
    return g_fail == 0 ? 0 : 1;
}
