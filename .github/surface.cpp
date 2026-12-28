#define _WIN32_WINNT 0x0A00
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dwmapi.h>
#include <dxgi1_2.h>
#include <d3d11.h>
#include <dcomp.h>
#include <wrl/client.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>

static constexpr int width = 560, height = 420;
static HDC frame;
static int mode;

static void check(bool ok) {
    if (!ok) {
        fprintf(stderr, "Surface error %lu\n", GetLastError());
        ExitProcess(3);
    }
}

static void cloak(HWND window, BOOL hidden) {
    check(SUCCEEDED(DwmSetWindowAttribute(window, DWMWA_CLOAK, &hidden, sizeof(hidden))));
}

static void blit(HWND window) {
    HDC dest = GetDC(window);
    check(dest && BitBlt(dest, 0, 0, width, height, frame, 0, 0, SRCCOPY));
    check(GdiFlush());
    ReleaseDC(window, dest);
}

// A single GDI-drawn bitmap feeds every route, including DirectComposition.
using Microsoft::WRL::ComPtr;
static ComPtr<ID3D11DeviceContext> context;
static ComPtr<IDCompositionDevice> compositor;
static ComPtr<IDXGISwapChain1> chain;
static ComPtr<IDCompositionTarget> target;
static ComPtr<IDCompositionVisual> visual;
static void *pixels;
static HANDLE repaint;
static volatile LONG ticks;
static bool continuous() { return mode == 3 || mode == 5 || mode == 7; }

static void verify(HRESULT status, int line) {
    if (FAILED(status)) {
        fprintf(stderr,"HRESULT 0x%08lx mode %d at line %d\n",status,mode,line);
        ExitProcess(4);
    }
}
#define OK(expression) verify((expression), __LINE__)
static void present() {
    ComPtr<ID3D11Texture2D> texture;
    OK(chain->GetBuffer(0,IID_PPV_ARGS(texture.GetAddressOf())));
    context->UpdateSubresource(texture.Get(),0,nullptr,pixels,width*4,0);
    const auto hr=chain->Present(0,0);
    OK(hr);
    if (hr!=S_OK) fprintf(stderr,"DXGI status 0x%08lx\n",hr);
}
static void swap_chain(HWND window) {
    ComPtr<IDXGIFactory2> factory;
    OK(CreateDXGIFactory1(IID_PPV_ARGS(factory.GetAddressOf())));
    ComPtr<ID3D11Device> device;
    for (UINT i=0;;++i) {
        ComPtr<IDXGIAdapter1> adapter;
        OK(factory->EnumAdapters1(i, adapter.GetAddressOf()));
        DXGI_ADAPTER_DESC1 desc{};
        OK(adapter->GetDesc1(&desc));
        fprintf(stderr,"adapter %u %ls flags=%u\n",i,desc.Description,desc.Flags);
        const auto hr=D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,device.GetAddressOf(),
            nullptr,context.GetAddressOf());
        if (SUCCEEDED(hr)) break;
        fprintf(stderr,"device rejected 0x%08lx\n",hr);
    }
    DXGI_SWAP_CHAIN_DESC1 info{};
    info.Width=width;
    info.Height=height;
    info.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
    info.SampleDesc.Count=1;
    info.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT;
    info.BufferCount=3;
    info.SwapEffect=DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    if (mode<6) {
        info.AlphaMode=DXGI_ALPHA_MODE_IGNORE;
        info.Scaling=DXGI_SCALING_NONE;
        OK(factory->CreateSwapChainForHwnd(device.Get(),window,&info,nullptr,nullptr,chain.GetAddressOf()));
        OK(factory->MakeWindowAssociation(window,DXGI_MWA_NO_ALT_ENTER));
    } else {
        info.AlphaMode=DXGI_ALPHA_MODE_PREMULTIPLIED;
        info.Scaling=DXGI_SCALING_STRETCH;
        OK(factory->CreateSwapChainForComposition(device.Get(),&info,nullptr,chain.GetAddressOf()));
        ComPtr<IDXGIDevice> adapter;
        OK(device.As(&adapter));
        OK(DCompositionCreateDevice(adapter.Get(),IID_PPV_ARGS(compositor.GetAddressOf())));
        OK(compositor->CreateTargetForHwnd(window,TRUE,target.GetAddressOf()));
        OK(compositor->CreateVisual(visual.GetAddressOf()));
        OK(visual->SetContent(chain.Get()));
        OK(target->SetRoot(visual.Get()));
        OK(compositor->Commit());
        OK(compositor->WaitForCommitCompletion());
    }
}
static auto counter() {
    LARGE_INTEGER at;
    QueryPerformanceCounter(&at);
    return at.QuadPart;
}

// The continuous control deliberately models a hidden GPUI window. Count every tick.
static DWORD WINAPI observe(void* arg) {
    LARGE_INTEGER hz;
    QueryPerformanceFrequency(&hz);
    while (continuous() || WaitForSingleObject(repaint,INFINITE)==WAIT_OBJECT_0) {
        const auto start=counter();
        OK(DwmFlush());
        InterlockedIncrement(&ticks);
        if (continuous()) {
            if (counter()-start<hz.QuadPart/1000) Sleep(16);
            RedrawWindow(static_cast<HWND>(arg),nullptr,nullptr,RDW_INVALIDATE);
        }
    }
    return 0;
}

static LRESULT CALLBACK procedure(HWND window, UINT msg, WPARAM arg, LPARAM param) {
    if (msg == WM_HOTKEY) {
        const auto start = counter();
        if (mode==1) check(SetEvent(repaint)!=0);
        cloak(window, TRUE);
        ShowWindow(window, SW_SHOWNOACTIVATE);
        const auto shown = counter();
        if (mode<4) blit(window);
        else present();
        const auto copied = counter();
        cloak(window, FALSE);
        if (mode==2) check(SetEvent(repaint)!=0);
        SetForegroundWindow(window);
        const auto focused = counter();
        LARGE_INTEGER hz;
        QueryPerformanceFrequency(&hz);
        const auto ms = 1000.0 / hz.QuadPart;
        printf("phase %d %.3f %.3f %.3f %d\n", mode, (shown-start)*ms, (copied-start)*ms,
               (focused-start)*ms, GetForegroundWindow()==window ? 1 : 0);
        fflush(stdout);
        return 0;
    }
    if (msg == WM_KEYDOWN && arg == VK_ESCAPE) {
        ShowWindow(window, SW_HIDE);
        printf("ticks %ld\n",InterlockedCompareExchange(&ticks,0,0));
        fflush(stdout);
        return 0;
    }
    if (msg == WM_ERASEBKGND) return 1;
    if (msg == WM_PAINT) {
        PAINTSTRUCT ps;
        BeginPaint(window, &ps);
        EndPaint(window, &ps);
        return 0;
    }
    return DefWindowProcW(window, msg, arg, param);
}

int main(int argc, char** argv) {
    const auto host = getenv("RUNNER_ENVIRONMENT"), actions = getenv("GITHUB_ACTIONS");
    if (argc != 2 || !host || strcmp(host, "github-hosted") || !actions || strcmp(actions,"true")) return 2;
    mode = atoi(argv[1]);
    check(mode >= 0 && mode <= 7);
    SetProcessDPIAware();
    WNDCLASSW cls{};
    cls.hInstance = GetModuleHandleW(nullptr);
    cls.lpfnWndProc = procedure;
    cls.lpszClassName = L"SurfaceTest";
    check(RegisterClassW(&cls) != 0);
    const auto flags = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | (mode<4 ? WS_EX_LAYERED : mode>=6 ? WS_EX_NOREDIRECTIONBITMAP : 0);
    auto window = CreateWindowExW(flags, cls.lpszClassName, L"Surface", WS_POPUP,
        680, 330, width, height, nullptr, nullptr, cls.hInstance, nullptr);
    check(window != nullptr);
    if (mode<4) check(SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA) != 0);
    BOOL disabled = TRUE;
    check(SUCCEEDED(DwmSetWindowAttribute(window, DWMWA_TRANSITIONS_FORCEDISABLED, &disabled, sizeof(disabled))));
    HDC desktop = GetDC(nullptr);
    frame = CreateCompatibleDC(desktop);
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(info.bmiHeader);
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    auto bitmap=CreateDIBSection(desktop, &info,DIB_RGB_COLORS,&pixels,nullptr,0);
    check(frame && bitmap && SelectObject(frame, bitmap));
    ReleaseDC(nullptr, desktop);
    RECT bounds{0, 0, width, height};
    FillRect(frame, &bounds, static_cast<HBRUSH>(GetStockObject(WHITE_BRUSH)));
    SetTextColor(frame, RGB(18, 18, 18));
    SelectObject(frame, GetStockObject(DEFAULT_GUI_FONT));
    for (int i = 0; i != 13; ++i) {
        constexpr wchar_t label[] = L"First page   Sample text for presentation   https://example.net/history   123456789   12 minutes";
        TextOutW(frame, 10, i*31+12, label, ARRAYSIZE(label)-1);
    }
    check(GdiFlush());
    for (int i=0; i<width*height; ++i) static_cast<DWORD*>(pixels)[i] |= 0xff000000;
    if (mode>=4) swap_chain(window);
    if (mode==1 || mode==2 || continuous()) {
        repaint=CreateEventW(nullptr,FALSE,FALSE,nullptr);
        check(repaint && CreateThread(nullptr,0,observe,window,0,nullptr));
    }
    check(RegisterHotKey(window, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F10) != 0);
    MSG message;
    while (GetMessageW(&message, nullptr, 0, 0) > 0) DispatchMessageW(&message);
}
