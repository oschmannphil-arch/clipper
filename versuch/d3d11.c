// Nur für Messungen auf Testrechnern ohne Grafikkarte: liegt als d3d11.dll neben ffmpeg.exe. ffmpeg verlangt ein Gerät mit
// Video-Unterstützung, das gibt es dort nicht. Diese DLL lässt die Forderung weg und reicht sonst alles an Windows weiter.
#define COBJMACROS
#define INITGUID
#include <windows.h>
#include <d3d11.h>
#include <d3d11_1.h>
#include <stdio.h>
static HMODULE real(void) { static HMODULE m; if (!m) { char p[MAX_PATH]; GetSystemDirectoryA(p, sizeof p); strcat(p, "\\d3d11.dll"); m = LoadLibraryA(p); } return m; }

// Platzhalter für ID3D11VideoDevice und ID3D11VideoContext. ffmpeg fragt beim Anlegen nur, ob es sie gibt.
static HRESULT STDMETHODCALLTYPE stub_query(void *t, REFIID i, void **o) { (void)i; *o = t; return S_OK; }
static ULONG STDMETHODCALLTYPE stub_ref(void *t) { (void)t; return 1; }
static HRESULT STDMETHODCALLTYPE stub_fail(void *t) { (void)t; return E_NOTIMPL; }
static void *stub_table[80], *stub_object[1] = { stub_table };
static void *stub(void) { if (!stub_table[0]) { for (int i = 3; i < 80; i++) stub_table[i] = stub_fail; stub_table[1] = stub_table[2] = stub_ref; stub_table[0] = stub_query; } return stub_object; }

typedef HRESULT (STDMETHODCALLTYPE *Query)(void *, REFIID, void **);
static Query device_query, context_query;
static HRESULT hooked(Query q, void *t, REFIID i, void **o) {
    HRESULT r = q(t, i, o);
    if (FAILED(r) && (IsEqualGUID(i, &IID_ID3D11VideoDevice) || IsEqualGUID(i, &IID_ID3D11VideoContext))) { *o = stub(); fputs("Platzhalter fuer Video\n", stderr); return S_OK; }
    return r;
}
static HRESULT STDMETHODCALLTYPE query_d(void *t, REFIID i, void **o) { return hooked(device_query, t, i, o); }
static HRESULT STDMETHODCALLTYPE query_c(void *t, REFIID i, void **o) { return hooked(context_query, t, i, o); }
static void patch(void *object, Query *old, Query new) {
    void **table = *(void ***)object; DWORD before;
    if (table[0] == (void *)new) return;
    *old = (Query)table[0];
    if (VirtualProtect(table, sizeof(void *), PAGE_READWRITE, &before)) { table[0] = (void *)new; VirtualProtect(table, sizeof(void *), before, &before); }
}
__declspec(dllexport) HRESULT WINAPI D3D11CreateDevice(IDXGIAdapter *a, D3D_DRIVER_TYPE type, HMODULE s, UINT flags, const D3D_FEATURE_LEVEL *l, UINT n, UINT v,
    ID3D11Device **d, D3D_FEATURE_LEVEL *got, ID3D11DeviceContext **c) {
    PFN_D3D11_CREATE_DEVICE f = (PFN_D3D11_CREATE_DEVICE)GetProcAddress(real(), "D3D11CreateDevice");
    HRESULT r = f(a, type, s, flags, l, n, v, d, got, c);
    fprintf(stderr, "D3D11CreateDevice flags=%x: %08lx\n", flags, r);
    if (FAILED(r)) { r = f(a, type, s, flags & ~0x800u, l, n, v, d, got, c); fprintf(stderr, "ohne VIDEO_SUPPORT: %08lx\n", r); }
    if (SUCCEEDED(r) && d && *d) {
        ID3D11DeviceContext *x; ID3D11Device_GetImmediateContext(*d, &x);
        patch(*d, &device_query, query_d); patch(x, &context_query, query_c); ID3D11DeviceContext_Release(x);
    }
    return r;
}
typedef HRESULT (WINAPI *Wrap)(void *, void **);
__declspec(dllexport) HRESULT WINAPI CreateDirect3D11DeviceFromDXGIDevice(void *a, void **b) { return ((Wrap)GetProcAddress(real(), "CreateDirect3D11DeviceFromDXGIDevice"))(a, b); }
__declspec(dllexport) HRESULT WINAPI CreateDirect3D11SurfaceFromDXGISurface(void *a, void **b) { return ((Wrap)GetProcAddress(real(), "CreateDirect3D11SurfaceFromDXGISurface"))(a, b); }
