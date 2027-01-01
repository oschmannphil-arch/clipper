// Fragt Windows wie ffmpegs ddagrab nach dem Bild und misst, was wirklich darin ist.
#define COBJMACROS
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_5.h>
#include <stdio.h>
typedef DPI_AWARENESS_CONTEXT (WINAPI *Dpi)(DPI_AWARENESS_CONTEXT);
int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    ((Dpi)GetProcAddress(GetModuleHandleA("user32"), "SetThreadDpiAwarenessContext"))(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    ID3D11Device *dev; ID3D11DeviceContext *ctx; IDXGIDevice *dx; IDXGIAdapter *ad; IDXGIOutput *out; IDXGIOutput5 *o5;
    HRESULT r = D3D11CreateDevice(0, D3D_DRIVER_TYPE_HARDWARE, 0, 0, 0, 0, D3D11_SDK_VERSION, &dev, 0, &ctx);
    if (FAILED(r)) return printf("Geraet %08lx\n", r), 1;
    ID3D11Device_QueryInterface(dev, &IID_IDXGIDevice, (void **)&dx);
    IDXGIDevice_GetAdapter(dx, &ad);
    if (FAILED(r = IDXGIAdapter_EnumOutputs(ad, 0, &out))) return printf("Ausgang %08lx\n", r), 1;
    IDXGIOutput_QueryInterface(out, &IID_IDXGIOutput5, (void **)&o5);
    DXGI_FORMAT all[] = { DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM };
    struct { const char *name; DXGI_FORMAT *list; int count; } ways[] = { { "nur 8 Bit", all + 2, 1 }, { "10 oder 8", all + 1, 2 }, { "alle", all, 3 } };
    for (int i = 0; i < 3; i++) {
        IDXGIOutputDuplication *dup = 0; DWORD end = GetTickCount() + 2500; int n = 0, black = 0, fails = 0, fmt = -1; unsigned lo = ~0u, hi = 0; HRESULT bad = 0;
        DXGI_OUTDUPL_DESC dd = { 0 };
        while (GetTickCount() < end) {
            if (!dup) {
                r = IDXGIOutput5_DuplicateOutput1(o5, (IUnknown *)dev, 0, ways[i].count, ways[i].list, &dup);
                if (FAILED(r)) { bad = r; fails++; dup = 0; Sleep(50); continue; }
                IDXGIOutputDuplication_GetDesc(dup, &dd);
            }
            DXGI_OUTDUPL_FRAME_INFO info; IDXGIResource *res;
            r = IDXGIOutputDuplication_AcquireNextFrame(dup, 100, &info, &res);
            if (r == DXGI_ERROR_WAIT_TIMEOUT) continue;
            if (FAILED(r)) { bad = r; fails++; IDXGIOutputDuplication_Release(dup); dup = 0; continue; }
            if (info.LastPresentTime.QuadPart) {
                ID3D11Texture2D *tex, *copy; D3D11_TEXTURE2D_DESC td; D3D11_MAPPED_SUBRESOURCE map;
                IDXGIResource_QueryInterface(res, &IID_ID3D11Texture2D, (void **)&tex);
                ID3D11Texture2D_GetDesc(tex, &td); fmt = td.Format;
                td.Usage = D3D11_USAGE_STAGING; td.BindFlags = 0; td.MiscFlags = 0; td.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
                if (SUCCEEDED(ID3D11Device_CreateTexture2D(dev, &td, 0, &copy))) {
                    ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)copy, (ID3D11Resource *)tex);
                    if (SUCCEEDED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)copy, 0, D3D11_MAP_READ, 0, &map))) {
                        unsigned v = *(unsigned *)((char *)map.pData + map.RowPitch * (td.Height / 3) + (td.Width / 3) * (fmt == DXGI_FORMAT_R16G16B16A16_FLOAT ? 8 : 4));
                        v &= fmt == DXGI_FORMAT_R10G10B10A2_UNORM ? 0x3fffffff : fmt == DXGI_FORMAT_B8G8R8A8_UNORM ? 0xffffff : ~0u;
                        n++; black += !v; if (v < lo) lo = v; if (v > hi) hi = v;
                        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)copy, 0);
                    }
                    ID3D11Texture2D_Release(copy);
                }
                ID3D11Texture2D_Release(tex);
            }
            IDXGIResource_Release(res);
            IDXGIOutputDuplication_ReleaseFrame(dup);
        }
        printf("  %-10s Bilder=%d schwarz=%d Format=%d Modus=%d Punkt=%08x..%08x Fehler=%d zuletzt=%08lx\n", ways[i].name, n, black, fmt, dd.ModeDesc.Format, lo, hi, fails, bad);
        if (dup) IDXGIOutputDuplication_Release(dup);
        Sleep(300);
    }
    return 0;
}
