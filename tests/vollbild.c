// Spielt für tests/e2e.mjs ein Spiel, das den Bildschirm im exklusiven Vollbild für sich allein hat.
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>

static LRESULT CALLBACK proc(HWND window, UINT message, WPARAM w, LPARAM l) { return DefWindowProcA(window, message, w, l); }

int main(int count, char **args) {
    WNDCLASSA class = { .lpfnWndProc = proc, .hInstance = GetModuleHandleA(NULL), .lpszClassName = "vollbild" };
    RegisterClassA(&class);
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    HWND window = CreateWindowExA(0, "vollbild", args[count - 1], WS_POPUP | WS_VISIBLE, 0, 0, w, h, NULL, NULL, class.hInstance, NULL);
    DXGI_SWAP_CHAIN_DESC wish = {
        .BufferDesc = { .Width = w, .Height = h, .Format = DXGI_FORMAT_R8G8B8A8_UNORM }, .SampleDesc = { 1, 0 },
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 1, .OutputWindow = window, .Windowed = TRUE,
    };
    IDXGISwapChain *chain;
    ID3D11Device *device;
    if (FAILED(D3D11CreateDeviceAndSwapChain(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &wish, &chain, &device, NULL, NULL))) return 1;
    for (;;) {
        MSG message;
        while (PeekMessageA(&message, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&message);
        BOOL full = FALSE;
        IDXGISwapChain_GetFullscreenState(chain, &full, NULL);
        // Das geht nur, solange das Fenster vorn ist.
        if (!full && GetForegroundWindow() == window && SUCCEEDED(IDXGISwapChain_SetFullscreenState(chain, TRUE, NULL)))
            IDXGISwapChain_ResizeBuffers(chain, 0, 0, 0, DXGI_FORMAT_UNKNOWN, 0);
        IDXGISwapChain_Present(chain, 1, 0);
        Sleep(5);
    }
}
