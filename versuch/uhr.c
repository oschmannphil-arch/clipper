// Zeigt in jedem Bild die Zeit als 16 helle oder dunkle Streifen, dazu n Fäden, die den PC auslasten.
#define COBJMACROS
#define INITGUID
#include <windows.h>
#include <d3d11_1.h>
#include <dxgi1_4.h>
#include <stdio.h>
#include <stdlib.h>
#define OK(x) do { HRESULT r_ = (x); if (FAILED(r_)) { printf("Zeile %d: %08lx\n", __LINE__, r_); return 1; } } while (0)
static DWORD WINAPI hog(void *u) { (void)u; volatile double x = 1; for (;;) x = x * 1.0000001; }
int main(int n, char **a) {
    setvbuf(stdout, NULL, _IONBF, 0); SetProcessDPIAware();
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN); (void)n;
    WNDCLASSA c = { .lpfnWndProc = DefWindowProcA, .hInstance = GetModuleHandleA(0), .lpszClassName = "uhr" }; RegisterClassA(&c);
    HWND win = CreateWindowExA(WS_EX_TOPMOST, "uhr", "uhr", WS_POPUP | WS_VISIBLE, 0, 0, w, h, 0, 0, c.hInstance, 0);
    DXGI_SWAP_CHAIN_DESC d = { .BufferDesc = { .Format = DXGI_FORMAT_R8G8B8A8_UNORM }, .SampleDesc = { 1, 0 }, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
        .BufferCount = 2, .OutputWindow = win, .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD };
    IDXGISwapChain *sc; ID3D11Device *dev; ID3D11DeviceContext *ctx; ID3D11DeviceContext1 *c1;
    OK(D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &d, &sc, &dev, NULL, &ctx));
    OK(ID3D11DeviceContext_QueryInterface(ctx, &IID_ID3D11DeviceContext1, (void **)&c1));
    for (int i = atoi(a[1]); i--;) CreateThread(0, 0, hog, 0, 0, 0);
    printf("%lld\n", (long long)(intptr_t)win);
    LARGE_INTEGER f, t; QueryPerformanceFrequency(&f);
    for (unsigned k = 0;; k++) {
        MSG m; while (PeekMessageA(&m, 0, 0, 0, PM_REMOVE)) DispatchMessageA(&m);
        ID3D11Texture2D *b; ID3D11RenderTargetView *v;
        OK(IDXGISwapChain_GetBuffer(sc, 0, &IID_ID3D11Texture2D, (void **)&b)); OK(ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)b, NULL, &v));
        QueryPerformanceCounter(&t); unsigned ms = (unsigned)(t.QuadPart * 1000 / f.QuadPart) & 0xffff;
        float black[4] = { 0, 0, 0, 1 }, white[4] = { 1, 1, 1, 1 };
        ID3D11DeviceContext_ClearRenderTargetView(ctx, v, black);
        D3D11_RECT r[16]; int count = 0;
        for (int i = 0; i < 16; i++) if (ms >> i & 1) r[count++] = (D3D11_RECT){ i * w / 16, 0, (i + 1) * w / 16, h };
        if (count) ID3D11DeviceContext1_ClearView(c1, (ID3D11View *)v, white, r, count);
        ID3D11RenderTargetView_Release(v); ID3D11Texture2D_Release(b); IDXGISwapChain_Present(sc, 1, 0);
    }
}
