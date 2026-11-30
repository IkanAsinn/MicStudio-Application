// Pintu masuk DLL dan class factory. BELUM DIUJI DI WINDOWS.
// Registrasi COM (DllRegisterServer) sengaja TIDAK disediakan: installer
// aplikasi yang menulis registry secara terkendali (satu endpoint, dengan
// snapshot pre-install sebelumnya). Lihat windows/app.
#include <windows.h>
#include <new>
#include "MicStudioApo.h"

LONG g_locks = 0;
LONG g_objects = 0;

class CClassFactory : public IClassFactory {
public:
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == __uuidof(IUnknown) || riid == __uuidof(IClassFactory)) {
            *ppv = static_cast<IClassFactory*>(this);
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return 2; }
    STDMETHODIMP_(ULONG) Release() override { return 1; }
    STDMETHODIMP CreateInstance(IUnknown* outer, REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        *ppv = nullptr;
        // Agregasi COM: audiodg membuat APO dengan objek luar (terbukti di VM,
        // DECISIONS D33). Aturan COM: saat agregasi hanya IUnknown yang boleh
        // diminta, dan yang dikembalikan adalah IUnknown non-delegasi.
        if (outer && riid != __uuidof(IUnknown)) {
            ApoTrace("CreateInstance agregasi dengan riid bukan IUnknown");
            return CLASS_E_NOAGGREGATION;
        }
        CMicStudioApo* p = new (std::nothrow) CMicStudioApo(outer);
        if (!p) return E_OUTOFMEMORY;
        IUnknown* inner = p->NonDelegatingUnknown();
        HRESULT hr = inner->QueryInterface(riid, ppv);
        ApoTrace("CreateInstance agregasi=%s riid={%08lX-...} hr=0x%08lX", outer ? "ya" : "tidak", riid.Data1, hr);
        inner->Release();  // hitungan awal 1; tinggal referensi milik pemanggil
        return hr;
    }
    STDMETHODIMP LockServer(BOOL lock) override {
        if (lock) InterlockedIncrement(&g_locks); else InterlockedDecrement(&g_locks);
        return S_OK;
    }
};

static CClassFactory g_factory;

BOOL APIENTRY DllMain(HMODULE h, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) DisableThreadLibraryCalls(h);
    return TRUE;
}

STDAPI DllGetClassObject(REFCLSID clsid, REFIID riid, void** ppv) {
    if (!ppv) return E_POINTER;
    *ppv = nullptr;
    if (clsid != CLSID_MicStudioApo) {
        ApoTrace("DllGetClassObject CLSID lain");
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    // DLL dan pustaka Rust harus dari profil yang sama; bila tidak, tolak
    // (audiodg tidak memuat efek, audio tetap mengalir apa adanya).
    if ((msapo_is_debug_clsid() != 0) != (MICSTUDIO_SHIM_DEBUG_CLSID != 0)) {
        ApoTrace("DllGetClassObject profil debug/rilis berbeda");
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    ApoTrace("DllGetClassObject OK");
    return g_factory.QueryInterface(riid, ppv);
}

STDAPI DllCanUnloadNow() {
    // g_objects dinaikkan/diturunkan di konstruktor/destruktor CMicStudioApo.
    return (InterlockedCompareExchange(&g_locks, 0, 0) == 0 &&
            InterlockedCompareExchange(&g_objects, 0, 0) == 0)
               ? S_OK
               : S_FALSE;
}
