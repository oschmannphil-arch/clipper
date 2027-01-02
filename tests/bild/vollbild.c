// Spielt für tests/e2e.mjs ein Spiel, dessen Fenster sich nicht aufnehmen lässt: im exklusiven Vollbild, oder mit `randlos`
// als Fenster über den ganzen Bildschirm. Es zeigt Rot in wechselnder Helligkeit.
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>

static LRESULT CALLBACK proc(HWND window, UINT message, WPARAM w, LPARAM l) { return DefWindowProcA(window, message, w, l); }

int main(int count, char **args) {
    BOOL borderless = count > 2 && !strcmp(args[1], "randlos");
    WNDCLASSA class = { .lpfnWndProc = proc, .hInstance = GetModuleHandleA(NULL), .lpszClassName = "vollbild" };
    RegisterClassA(&class);
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    HWND window = CreateWindowExA(0, "vollbild", args[count - 1], WS_POPUP | WS_VISIBLE, 0, 0, w, h, NULL, NULL, class.hInstance, NULL);
    DXGI_SWAP_CHAIN_DESC wish = {
        .BufferDesc = { .Width = w, .Height = h, .Format = DXGI_FORMAT_R8G8B8A8_UNORM }, .SampleDesc = { 1, 0 },
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = borderless ? 2 : 1, .OutputWindow = window, .Windowed = TRUE,
        .SwapEffect = borderless ? DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL : DXGI_SWAP_EFFECT_DISCARD,
    };
    IDXGISwapChain *chain;
    ID3D11Device *device;
    ID3D11DeviceContext *context;
    if (FAILED(D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &wish, &chain, &device, NULL, &context))) return 1;
    for (int i = 0;; i++) {
        MSG message;
        while (PeekMessageA(&message, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&message);
        BOOL full = FALSE;
        IDXGISwapChain_GetFullscreenState(chain, &full, NULL);
        // Das geht nur, solange das Fenster vorn ist.
        if (!borderless && !full && GetForegroundWindow() == window && SUCCEEDED(IDXGISwapChain_SetFullscreenState(chain, TRUE, NULL)))
            IDXGISwapChain_ResizeBuffers(chain, 0, 0, 0, DXGI_FORMAT_UNKNOWN, 0);
        ID3D11Texture2D *buffer;
        ID3D11RenderTargetView *view;
        if (SUCCEEDED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&buffer))) {
            if (SUCCEEDED(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)buffer, NULL, &view))) {
                float color[] = { 0.5f + i % 16 / 32.0f, 0, 0, 1 };
                ID3D11DeviceContext_ClearRenderTargetView(context, view, color);
                ID3D11RenderTargetView_Release(view);
            }
            ID3D11Texture2D_Release(buffer);
        }
        IDXGISwapChain_Present(chain, 1, 0);
        Sleep(5);
    }
}
