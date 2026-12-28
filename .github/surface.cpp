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
static ComPtr<IDCompositionSurface> picture;
static ComPtr<IDCompositionTarget> target;
static ComPtr<IDCompositionVisual> visual;
static void *pixels;
static HANDLE repaint;
using Boost = HRESULT (WINAPI*)(BOOL);
using NextTick = DWORD (WINAPI*)(UINT,const HANDLE*,DWORD);
static Boost boost;
static NextTick tick;

static void verify(HRESULT status, int line) {
    if (FAILED(status)) {
        fprintf(stderr,"HRESULT 0x%08lx mode %d at line %d\n",status,mode,line);
        ExitProcess(4);
    }
}
#define OK(expression) verify((expression), __LINE__)
static void composition_frame() {
    ComPtr<IDXGISurface> surface;
    POINT offset{};
    OK(picture->BeginDraw(nullptr, IID_PPV_ARGS(surface.GetAddressOf()), &offset));
    ComPtr<ID3D11Texture2D> texture;
    OK(surface.As(&texture));
    const auto x=UINT(offset.x), y=UINT(offset.y);
    D3D11_BOX area{x, y, 0, x+width, y+height, 1};
    context->UpdateSubresource(texture.Get(), 0, &area, pixels, width*4, 0);
    texture.Reset();
    surface.Reset();
    OK(picture->EndDraw());
    OK(compositor->Commit());
}
static void composition_init(HWND window) {
    ComPtr<ID3D11Device> device;
    OK(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_WARP,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        nullptr,0,D3D11_SDK_VERSION,device.GetAddressOf(),nullptr,context.GetAddressOf()));
    ComPtr<IDXGIDevice> adapter;
    OK(device.As(&adapter));
    OK(DCompositionCreateDevice(adapter.Get(),IID_PPV_ARGS(compositor.GetAddressOf())));
    OK(compositor->CreateTargetForHwnd(window,TRUE,target.GetAddressOf()));
    OK(compositor->CreateVisual(visual.GetAddressOf()));
    OK(compositor->CreateSurface(width,height,DXGI_FORMAT_B8G8R8A8_UNORM,DXGI_ALPHA_MODE_IGNORE,picture.GetAddressOf()));
    OK(visual->SetContent(picture.Get()));
    OK(target->SetRoot(visual.Get()));
    composition_frame();
    OK(compositor->WaitForCommitCompletion());
}
static DWORD WINAPI observe(void*) {
    while (WaitForSingleObject(repaint,INFINITE)==WAIT_OBJECT_0) {
        const auto answer=tick(0,nullptr,100);
        printf("compositor tick %lu\n",answer);
        fflush(stdout);
    }
    return 0;
}
static auto counter() {
    LARGE_INTEGER at;
    QueryPerformanceCounter(&at);
    return at.QuadPart;
}

static LRESULT CALLBACK procedure(HWND window, UINT msg, WPARAM arg, LPARAM param) {
    if (msg == WM_HOTKEY) {
        const auto start = counter();
        if (mode == 2) OK(DwmEnableMMCSS(TRUE));
        if (mode == 3) OK(boost(TRUE));
        if (mode == 4) SetEvent(repaint);
        if (mode != 6) cloak(window, TRUE);
        if (mode == 1) {
            check(SetWindowPos(window,nullptr,0,0,0,0,SWP_NOACTIVATE | SWP_NOZORDER |
                 SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW) != 0);
        } else {
            ShowWindow(window, mode == 6 ? SW_RESTORE : SW_SHOWNOACTIVATE);
        }
        const auto shown = counter();
        if (mode == 5) composition_frame();
        if (mode < 5 || mode == 7) blit(window);
        const auto copied = counter();
        if (mode != 6) cloak(window, FALSE);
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
        if (mode == 2) OK(DwmEnableMMCSS(FALSE));
        if (mode == 3) OK(boost(FALSE));
        // For mode 7 keep only a concealed surface between requests.
        if (mode == 7) {
            cloak(window, TRUE);
            ShowWindow(window, SW_SHOWNOACTIVATE);
        }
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
    const auto flags = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | (mode == 5 || mode == 6 ? WS_EX_NOREDIRECTIONBITMAP : WS_EX_LAYERED);
    auto window = CreateWindowExW(flags, cls.lpszClassName, L"Surface", WS_POPUP,
        680, 330, width, height, nullptr, nullptr, cls.hInstance, nullptr);
    check(window != nullptr);
    if (mode != 5 && mode != 6) check(SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA) != 0);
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
    if (mode == 5 || mode == 6) composition_init(window);
    if (mode == 3 || mode == 4) {
        const auto dcomp=LoadLibraryExW(L"dcomp.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
        check(dcomp != nullptr);
        boost=reinterpret_cast<Boost>(GetProcAddress(dcomp, "DCompositionBoostCompositorClock"));
        tick=reinterpret_cast<NextTick>(GetProcAddress(dcomp, "DCompositionWaitForCompositorClock"));
        check(boost && tick);
        if (mode == 4) {
            repaint=CreateEventW(nullptr,FALSE,FALSE,nullptr);
            check(repaint && CreateThread(nullptr,0,observe,nullptr,0,nullptr));
        }
    }
    check(RegisterHotKey(window, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F10) != 0);
    MSG message;
    while (GetMessageW(&message, nullptr, 0, 0) > 0) DispatchMessageW(&message);
}
