// Nachgestelltes Spiel: erst Fenster ohne Rahmen (blau, "Menü"), ab Sekunde 4 exklusives Vollbild (rot, "Szenario").
// Ab Sekunde 11 wackelt die Maus. Jedes Bild hat eine andere Helligkeit.
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>
#include <shellapi.h>
#include <stdio.h>
BOOLEAN WINAPI D3DKMTCheckExclusiveOwnership(void);
static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) { return DefWindowProcA(h, m, w, l); }
int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    WNDCLASSA c = { .lpfnWndProc = proc, .hInstance = GetModuleHandle(0), .lpszClassName = "spiel" };
    RegisterClassA(&c);
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    HWND win = CreateWindowExA(0, "spiel", "spielfenster", WS_POPUP | WS_VISIBLE, 0, 0, w, h, 0, 0, c.hInstance, 0);
    SetForegroundWindow(win);
    int sync = argc > 1 && !strcmp(argv[1], "sync"), flip = sync || argc > 1 && !strcmp(argv[1], "flip");
    int bits = argc > 2 ? atoi(argv[2]) : 8;
    DXGI_FORMAT form = bits == 16 ? DXGI_FORMAT_R16G16B16A16_FLOAT : bits == 10 ? DXGI_FORMAT_R10G10B10A2_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM;
    DXGI_SWAP_CHAIN_DESC d = { .BufferDesc = { .Width = w, .Height = h, .Format = form }, .SampleDesc = { 1, 0 },
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = flip ? 2 : 1, .OutputWindow = win, .Windowed = TRUE,
        .SwapEffect = flip ? DXGI_SWAP_EFFECT_FLIP_DISCARD : DXGI_SWAP_EFFECT_DISCARD, .Flags = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH };
    IDXGISwapChain *sc; ID3D11Device *dev; ID3D11DeviceContext *ctx; ID3D11RenderTargetView *rt = 0; ID3D11Texture2D *tex;
    HRESULT r = D3D11CreateDeviceAndSwapChain(0, D3D_DRIVER_TYPE_HARDWARE, 0, 0, 0, 0, D3D11_SDK_VERSION, &d, &sc, &dev, 0, &ctx);
    if (FAILED(r)) r = D3D11CreateDeviceAndSwapChain(0, D3D_DRIVER_TYPE_WARP, 0, 0, 0, 0, D3D11_SDK_VERSION, &d, &sc, &dev, 0, &ctx);
    printf("hwnd=%lld %dx%d erzeugt=%08lx\n", (long long)(intptr_t)win, w, h, r);
    if (FAILED(r)) return 1;
    DWORD start = GetTickCount(), n = 0, last = 99; int full = 0;
    for (;;) {
        MSG m; while (PeekMessage(&m, 0, 0, 0, PM_REMOVE)) DispatchMessage(&m);
        DWORD t = GetTickCount() - start;
        if (t > 18000) break;
        if (t > 4000 && !full) {
            full = 1;
            r = IDXGISwapChain_SetFullscreenState(sc, TRUE, 0);
            printf("SetFullscreenState=%08lx\n", r);
            if (rt) { ID3D11RenderTargetView_Release(rt); rt = 0; }
            ID3D11DeviceContext_ClearState(ctx);
            r = IDXGISwapChain_ResizeBuffers(sc, 0, 0, 0, DXGI_FORMAT_UNKNOWN, d.Flags);
            printf("ResizeBuffers=%08lx\n", r);
        }
        if (!rt) {
            IDXGISwapChain_GetBuffer(sc, 0, &IID_ID3D11Texture2D, (void **)&tex);
            ID3D11Device_CreateRenderTargetView(dev, (ID3D11Resource *)tex, 0, &rt);
            ID3D11Texture2D_Release(tex);
        }
        float v = 0.5f + 0.5f * (n % 16) / 15, color[4] = { full ? v : 0, 0, full ? 0 : v, 1 };
        ID3D11DeviceContext_ClearRenderTargetView(ctx, rt, color);
        r = IDXGISwapChain_Present(sc, sync, 0);
        n++;
        if (t > 11000) SetCursorPos(w / 2 + n % 50, h / 2);
        if (t / 1000 != last && (t / 1000 < 8 || t / 1000 % 5 == 0)) {
            last = t / 1000;
            BOOL on = 0; IDXGISwapChain_GetFullscreenState(sc, &on, 0);
            QUERY_USER_NOTIFICATION_STATE q = 0; SHQueryUserNotificationState(&q);
            printf("s=%lu bilder=%lu present=%08lx voll=%d vorne=%d shell=%d exklusiv=%d\n", last, n, r, on, GetForegroundWindow() == win, q, D3DKMTCheckExclusiveOwnership());
            n = 0;
        }
        Sleep(8);
    }
    IDXGISwapChain_SetFullscreenState(sc, FALSE, 0);
    return 0;
}
