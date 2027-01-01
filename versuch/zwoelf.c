// Wie elf.c, aber mit DirectX 12: erst Fenster ohne Rahmen (blau), ab Sekunde 4 Vollbild (rot).
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <initguid.h>
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <stdio.h>
BOOLEAN WINAPI D3DKMTCheckExclusiveOwnership(void);
#define OK(x) do { HRESULT r_ = (x); if (FAILED(r_)) { printf("Zeile %d: %08lx\n", __LINE__, r_); return 1; } } while (0)
static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) { return DefWindowProcA(h, m, w, l); }
int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    WNDCLASSA c = { .lpfnWndProc = proc, .hInstance = GetModuleHandle(0), .lpszClassName = "spiel" };
    RegisterClassA(&c);
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    HWND win = CreateWindowExA(0, "spiel", "spielfenster", WS_POPUP | WS_VISIBLE, 0, 0, w, h, 0, 0, c.hInstance, 0);
    SetForegroundWindow(win);
    IDXGIFactory4 *fac; ID3D12Device *dev; ID3D12CommandQueue *queue; IDXGISwapChain1 *sc1; IDXGISwapChain3 *sc;
    OK(CreateDXGIFactory1(&IID_IDXGIFactory4, (void **)&fac));
    HRESULT r = D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev);
    if (FAILED(r)) { IDXGIAdapter *warp; OK(IDXGIFactory4_EnumWarpAdapter(fac, &IID_IDXGIAdapter, (void **)&warp)); OK(D3D12CreateDevice((IUnknown *)warp, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)); puts("WARP"); }
    D3D12_COMMAND_QUEUE_DESC qd = { .Type = D3D12_COMMAND_LIST_TYPE_DIRECT };
    OK(ID3D12Device_CreateCommandQueue(dev, &qd, &IID_ID3D12CommandQueue, (void **)&queue));
    DXGI_SWAP_CHAIN_DESC1 d = { .Width = w, .Height = h, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = { 1, 0 }, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT,
        .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD, .Flags = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH };
    OK(IDXGIFactory4_CreateSwapChainForHwnd(fac, (IUnknown *)queue, win, &d, NULL, NULL, &sc1));
    OK(IDXGISwapChain1_QueryInterface(sc1, &IID_IDXGISwapChain3, (void **)&sc));
    D3D12_DESCRIPTOR_HEAP_DESC hd = { .Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1 };
    ID3D12DescriptorHeap *heap; OK(ID3D12Device_CreateDescriptorHeap(dev, &hd, &IID_ID3D12DescriptorHeap, (void **)&heap));
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    ID3D12CommandAllocator *alloc; OK(ID3D12Device_CreateCommandAllocator(dev, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12CommandAllocator, (void **)&alloc));
    ID3D12GraphicsCommandList *list; OK(ID3D12Device_CreateCommandList(dev, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list));
    ID3D12GraphicsCommandList_Close(list);
    ID3D12Fence *fence; OK(ID3D12Device_CreateFence(dev, 0, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void **)&fence));
    HANDLE ev = CreateEvent(0, 0, 0, 0); UINT64 v = 0;
    DWORD start = GetTickCount(), n = 0, last = 99; int full = 0;
    printf("hwnd=%lld %dx%d\n", (long long)(intptr_t)win, w, h);
    for (;;) {
        MSG m; while (PeekMessage(&m, 0, 0, 0, PM_REMOVE)) DispatchMessage(&m);
        DWORD t = GetTickCount() - start;
        if (t > 11000) break;
        if (t > 4000 && !full) {
            full = 1;
            printf("SetFullscreenState=%08lx\n", IDXGISwapChain3_SetFullscreenState(sc, TRUE, 0));
            OK(IDXGISwapChain3_ResizeBuffers(sc, 0, 0, 0, DXGI_FORMAT_UNKNOWN, d.Flags));
        }
        ID3D12Resource *buf; OK(IDXGISwapChain3_GetBuffer(sc, IDXGISwapChain3_GetCurrentBackBufferIndex(sc), &IID_ID3D12Resource, (void **)&buf));
        ID3D12Device_CreateRenderTargetView(dev, buf, NULL, rtv);
        ID3D12CommandAllocator_Reset(alloc); ID3D12GraphicsCommandList_Reset(list, alloc, NULL);
        D3D12_RESOURCE_BARRIER b = { .Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, .Transition = { buf, 0, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET } };
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
        float x = 0.5f + 0.5f * (n % 16) / 15, color[4] = { full ? x : 0, 0, full ? 0 : x, 1 };
        ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, color, 0, NULL);
        b.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET; b.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
        ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
        ID3D12GraphicsCommandList_Close(list);
        ID3D12CommandList *lists[] = { (ID3D12CommandList *)list };
        ID3D12CommandQueue_ExecuteCommandLists(queue, 1, lists);
        IDXGISwapChain3_Present(sc, 1, 0);
        ID3D12CommandQueue_Signal(queue, fence, ++v); ID3D12Fence_SetEventOnCompletion(fence, v, ev); WaitForSingleObject(ev, 1000);
        ID3D12Resource_Release(buf); n++;
        if (t / 1000 != last) {
            last = t / 1000;
            BOOL on = 0; IDXGISwapChain3_GetFullscreenState(sc, &on, 0);
            printf("s=%lu bilder=%lu voll=%d vorne=%d exklusiv=%d\n", last, n, on, GetForegroundWindow() == win, D3DKMTCheckExclusiveOwnership());
            n = 0;
        }
    }
    IDXGISwapChain3_SetFullscreenState(sc, FALSE, 0);
    return 0;
}
