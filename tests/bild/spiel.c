// Testspiel: erst "Menü" (blau), ab Sekunde AB (Umgebungsvariable, sonst 5) "Spiel" (rot). Ein heller Streifen springt, damit sich
// wie in einem richtigen Spiel immer viel vom Bild ändert. Endet in Sekunde BIS.
// Bauen: gcc -O1 -o spiel.exe spiel.c -ld3d11 -ld3d12 -ldxgi -lgdi32
//   spiel <flip|blt|zwoelf> <randlos|voll|fenster> <ereignis> <titel>     spiel fremd <voll|teil> <aktiv|passiv|belebt> <sekunden>
// Ereignisse in Sekunde AB: nichts, neufenster-weg, neufenster-da, neufenster-oben (ohne Fokus), neufenster-zu, aufloesung, haengt, neukette, minimiert
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <initguid.h>
#include <windows.h>
#include <d3d11_1.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdio.h>
#include <stdlib.h>
#define OK(x) do { HRESULT r_ = (x); if (FAILED(r_)) { printf("Zeile %d: %08lx\n", __LINE__, r_); ExitProcess(1); } } while (0)
static const char *api, *art, *was, *titel;
static DWORD ab = 5000, bis = 14500;
static volatile HWND win; static volatile LONG neu; static DWORD start; static int W, H;
static int is(const char *a, const char *b) { return !strcmp(a, b); }
static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) { if (m == WM_CLOSE) return 0; return DefWindowProcA(h, m, w, l); }
static HWND window(const char *name, int x, int y, int w, int h, DWORD ex) {
    return CreateWindowExA(ex, "spiel", name, (is(art, "fenster") ? WS_OVERLAPPEDWINDOW : WS_POPUP) | WS_VISIBLE, x, y, w, h, 0, 0, GetModuleHandleA(0), 0);
}
static void front(HWND h) { // Windows lässt ein Programm sein Fenster sonst nicht immer nach vorn holen.
    keybd_event(VK_MENU, 0, 0, 0); SetForegroundWindow(h); keybd_event(VK_MENU, 0, KEYEVENTF_KEYUP, 0);
}

static IDXGIFactory4 *fac; static IDXGISwapChain3 *sc; static IDXGISwapChain *sc0;
static ID3D11Device *d11; static ID3D11DeviceContext *c11;
static ID3D12Device *d12; static ID3D12CommandQueue *queue; static ID3D12CommandAllocator *alloc; static ID3D12GraphicsCommandList *list;
static ID3D12DescriptorHeap *heap; static ID3D12Fence *fence; static HANDLE ev; static UINT64 fv;
static void device(void) {
    OK(CreateDXGIFactory1(&IID_IDXGIFactory4, (void **)&fac));
    if (!is(api, "zwoelf")) { OK(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &d11, NULL, &c11)); return; }
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&d12))) {
        IDXGIAdapter *warp; OK(IDXGIFactory4_EnumWarpAdapter(fac, &IID_IDXGIAdapter, (void **)&warp));
        OK(D3D12CreateDevice((IUnknown *)warp, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&d12)); puts("WARP");
    }
    D3D12_COMMAND_QUEUE_DESC qd = { .Type = D3D12_COMMAND_LIST_TYPE_DIRECT };
    D3D12_DESCRIPTOR_HEAP_DESC hd = { .Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1 };
    OK(ID3D12Device_CreateCommandQueue(d12, &qd, &IID_ID3D12CommandQueue, (void **)&queue));
    OK(ID3D12Device_CreateDescriptorHeap(d12, &hd, &IID_ID3D12DescriptorHeap, (void **)&heap));
    OK(ID3D12Device_CreateCommandAllocator(d12, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12CommandAllocator, (void **)&alloc));
    OK(ID3D12Device_CreateCommandList(d12, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list));
    ID3D12GraphicsCommandList_Close(list);
    OK(ID3D12Device_CreateFence(d12, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence)); ev = CreateEvent(0, 0, 0, 0);
}
static void chain(HWND h) {
    DXGI_SWAP_CHAIN_DESC d = { .BufferDesc = { .Format = DXGI_FORMAT_R8G8B8A8_UNORM }, .SampleDesc = { 1, 0 }, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
        .BufferCount = is(api, "blt") ? 1 : 2, .OutputWindow = h, .Windowed = TRUE, .SwapEffect = is(api, "blt") ? DXGI_SWAP_EFFECT_DISCARD : DXGI_SWAP_EFFECT_FLIP_DISCARD,
        .Flags = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH };
    OK(IDXGIFactory4_CreateSwapChain(fac, d12 ? (IUnknown *)queue : (IUnknown *)d11, &d, &sc0));
    OK(IDXGISwapChain_QueryInterface(sc0, &IID_IDXGISwapChain3, (void **)&sc));
}
static void present(void) { // Fehler melden, sonst sieht ein hängendes Testspiel wie eine hängende Aufnahme aus.
    static HRESULT last; HRESULT r = IDXGISwapChain3_Present(sc, 1, 0);
    if (r != last) { printf("Present=%08lx nach %lu ms\n", r, GetTickCount() - start); last = r; }
}
static void paint(int spiel, DWORD n) {
    n /= 5; // Jedes Bild neu schafft ein Testrechner ohne Grafikkarte nicht, dann läge die Aufnahme weit zurück.
    float dim = 0.2f + 0.3f * (n * 53 % 89) / 89, color[4] = { spiel ? dim : 0, 0, spiel ? 0 : dim, 1 }, bright[4] = { spiel, 0, !spiel, 1 };
    DXGI_SWAP_CHAIN_DESC d; IDXGISwapChain3_GetDesc(sc, &d); int w = d.BufferDesc.Width, x0 = n * 37 % 97 * w / 2 / 97;
    D3D11_RECT bar = { x0, 0, x0 + w / 2, d.BufferDesc.Height };
    if (!d12) {
        ID3D11Texture2D *b; ID3D11RenderTargetView *v;
        OK(IDXGISwapChain3_GetBuffer(sc, 0, &IID_ID3D11Texture2D, (void **)&b)); OK(ID3D11Device_CreateRenderTargetView(d11, (ID3D11Resource *)b, NULL, &v));
        ID3D11DeviceContext_ClearRenderTargetView(c11, v, color);
        ID3D11DeviceContext1 *c1; OK(ID3D11DeviceContext_QueryInterface(c11, &IID_ID3D11DeviceContext1, (void **)&c1));
        ID3D11DeviceContext1_ClearView(c1, (ID3D11View *)v, bright, &bar, 1); ID3D11DeviceContext1_Release(c1); ID3D11RenderTargetView_Release(v); ID3D11Texture2D_Release(b);
        present(); return;
    }
    ID3D12Resource *b; OK(IDXGISwapChain3_GetBuffer(sc, IDXGISwapChain3_GetCurrentBackBufferIndex(sc), &IID_ID3D12Resource, (void **)&b));
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12Device_CreateRenderTargetView(d12, b, NULL, rtv); ID3D12CommandAllocator_Reset(alloc); ID3D12GraphicsCommandList_Reset(list, alloc, NULL);
    D3D12_RESOURCE_BARRIER x = { .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, .Transition = { b, 0, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET } };
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &x); ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, color, 0, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, bright, 1, &bar);
    x.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET; x.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &x); ID3D12GraphicsCommandList_Close(list);
    ID3D12CommandList *l[] = { (ID3D12CommandList *)list }; ID3D12CommandQueue_ExecuteCommandLists(queue, 1, l); present();
    ID3D12CommandQueue_Signal(queue, fence, ++fv); ID3D12Fence_SetEventOnCompletion(fence, fv, ev); WaitForSingleObject(ev, 1000); ID3D12Resource_Release(b);
}
static DWORD WINAPI draw(void *unused) {
    (void)unused; device(); chain(win);
    int full = 0; BOOL state = 0; DWORD n = 0, last = 99; HWND mine = win;
    for (;; n++) {
        DWORD t = GetTickCount() - start; if (t > bis) break;
        int spiel = t > ab;
        if (InterlockedExchange(&neu, 0)) { // neues Fenster, neue Größe oder einfach eine neue Kette
            if (mine != win || is(was, "neukette")) { IDXGISwapChain3_Release(sc); IDXGISwapChain_Release(sc0); if (c11) { ID3D11DeviceContext_ClearState(c11); ID3D11DeviceContext_Flush(c11); } mine = win; chain(win); }
            else OK(IDXGISwapChain3_ResizeBuffers(sc, 0, 0, 0, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH));
        }
        if (is(art, "voll") && spiel && !full) {
            full = 1; printf("SetFullscreenState=%08lx\n", IDXGISwapChain3_SetFullscreenState(sc, TRUE, 0));
            OK(IDXGISwapChain3_ResizeBuffers(sc, 0, 0, 0, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH));
        }
        BOOL on = 0; IDXGISwapChain3_GetFullscreenState(sc, &on, 0);
        if (on != state) { // Nach dem Wechsel braucht die Kette neue Puffer, sonst zeigt das Spiel selbst nichts mehr.
            state = on; printf("voll=%d nach %lu ms\n", on, GetTickCount() - start);
            OK(IDXGISwapChain3_ResizeBuffers(sc, 0, 0, 0, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH));
        }
        paint(spiel, n);
        if (t / 1000 != last) { last = t / 1000; printf("s=%lu bilder=%lu voll=%d\n", last, n, on); }
    }
    IDXGISwapChain3_SetFullscreenState(sc, FALSE, 0); ExitProcess(0);
}
static int fremd(char **a) { // Ein grünes Fenster davor, wie ein anderes Programm.
    art = "fremd"; int voll = is(a[2], "voll");
    HWND h = CreateWindowExA(WS_EX_TOPMOST | (is(a[3], "passiv") ? WS_EX_NOACTIVATE : 0), "gruen", "Fremdes Fenster", WS_POPUP, voll ? 0 : W / 8, voll ? 0 : H / 8, voll ? W : W * 3 / 4, voll ? H : H * 3 / 4, 0, 0, GetModuleHandleA(0), 0);
    ShowWindow(h, is(a[3], "passiv") ? SW_SHOWNOACTIVATE : SW_SHOW); if (!is(a[3], "passiv")) front(h);
    for (DWORD s = GetTickCount(); GetTickCount() - s < (DWORD)atoi(a[4]) * 1000; Sleep(10)) { MSG m; while (PeekMessageA(&m, 0, 0, 0, PM_REMOVE)) DispatchMessageA(&m);
        if (is(a[3], "belebt")) { RECT r = { 0, 0, 40, 40 }; HDC dc = GetDC(h); SetDCBrushColor(dc, GetTickCount() / 100 % 2 ? RGB(0, 200, 0) : RGB(0, 120, 0)); FillRect(dc, &r, GetStockObject(DC_BRUSH)); ReleaseDC(h, dc); } }
    return 0;
}
int main(int n, char **a) {
    setvbuf(stdout, NULL, _IONBF, 0); SetProcessDPIAware(); W = GetSystemMetrics(SM_CXSCREEN); H = GetSystemMetrics(SM_CYSCREEN);
    WNDCLASSA c = { .lpfnWndProc = proc, .hInstance = GetModuleHandleA(0), .lpszClassName = "spiel" }; RegisterClassA(&c);
    c.lpszClassName = "gruen"; c.hbrBackground = CreateSolidBrush(RGB(0, 200, 0)); RegisterClassA(&c);
    if (n < 5) return 2;
    if (getenv("AB")) ab = 1000 * atoi(getenv("AB"));
    if (getenv("BIS")) bis = 1000 * atoi(getenv("BIS"));
    if (is(a[1], "fremd")) return fremd(a);
    api = a[1]; art = a[2]; was = a[3]; titel = a[4]; start = GetTickCount();
    int f = is(art, "fenster");
    win = window(titel, f ? 100 : 0, f ? 80 : 0, f ? 700 : W, f ? 500 : H, 0); front(win);
    printf("hwnd=%lld %dx%d\n", (long long)(intptr_t)win, W, H);
    CreateThread(0, 0, draw, 0, 0, 0);
    for (int done = 0, back = 0;; Sleep(5)) {
        MSG m; while (PeekMessageA(&m, 0, 0, 0, PM_REMOVE)) { TranslateMessage(&m); DispatchMessageA(&m); }
        DWORD t = GetTickCount() - start;
        if (t > ab && !done) {
            done = 1;
            if (!strncmp(was, "neufenster", 10)) {
                int oben = is(was, "neufenster-oben");
                HWND old = win, h = window(titel, 0, 0, W, H, oben ? WS_EX_TOPMOST | WS_EX_NOACTIVATE : 0); printf("neues Fenster=%lld\n", (long long)(intptr_t)h); win = h; front(oben ? old : h); InterlockedExchange(&neu, 1);
                if (is(was, "neufenster-weg")) { Sleep(200); ShowWindow(old, SW_HIDE); } else if (is(was, "neufenster-zu")) { Sleep(300); DestroyWindow(old); }
            } else if (is(was, "neukette")) InterlockedExchange(&neu, 1);
            else if (is(was, "aufloesung")) {
                DEVMODEA d = { .dmSize = sizeof d, .dmFields = DM_PELSWIDTH | DM_PELSHEIGHT, .dmPelsWidth = 800, .dmPelsHeight = 600 };
                printf("ChangeDisplaySettings=%ld\n", ChangeDisplaySettingsA(&d, CDS_FULLSCREEN)); SetWindowPos(win, 0, 0, 0, 800, 600, SWP_NOZORDER); InterlockedExchange(&neu, 1);
            } else if (is(was, "minimiert")) ShowWindow(win, SW_MINIMIZE);
        }
        static int stuck;
        if (t > ab + 1000 && !stuck && !strncmp(was, "haengt", 6)) { // Der Hauptfaden lädt etwas, das Bild malt ein anderer Faden weiter.
            stuck = 1; puts("Hauptfaden antwortet nicht mehr"); Sleep(is(was, "haengt-kurz") ? 6000 : bis); puts("Hauptfaden antwortet wieder");
        }
        if (t > ab + 4000 && !back) { back = 1; if (is(was, "minimiert")) { ShowWindow(win, SW_RESTORE); front(win); } }
    }
}
