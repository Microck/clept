#define _WIN32_WINNT 0x0A00
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>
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
static void* pixels;
static int mode;

static void check(bool ok, int line) {
    if (!ok) {
        fprintf(stderr, "Surface error %lu mode %d line %d\n", GetLastError(), mode, line);
        ExitProcess(3);
    }
}
#define CHECK(expr) check((expr), __LINE__)

static void verify(HRESULT status, int line) {
    if (FAILED(status)) {
        fprintf(stderr, "HRESULT 0x%08lx mode %d line %d\n", status, mode, line);
        ExitProcess(4);
    }
}
#define OK(expr) verify((expr), __LINE__)

static void cloak(HWND window, BOOL hidden) {
    OK(DwmSetWindowAttribute(window, DWMWA_CLOAK, &hidden, sizeof(hidden)));
}

static void blit(HWND window) {
    HDC dest = GetDC(window);
    CHECK(dest && BitBlt(dest, 0, 0, width, height, frame, 0, 0, SRCCOPY));
    CHECK(GdiFlush());
    ReleaseDC(window, dest);
}

using Microsoft::WRL::ComPtr;
static ComPtr<ID3D11Device> d3d_device;
static ComPtr<ID3D11DeviceContext> d3d_ctx;
static ComPtr<IDXGISwapChain1> swap_chain;
static ComPtr<IDCompositionDevice> comp_device;
static ComPtr<IDCompositionTarget> comp_target;
static ComPtr<IDCompositionVisual> comp_visual;

static bool uses_swapchain() {
    return mode == 2 || mode == 3 || mode == 4 || mode == 7;
}

static void upload_and_present() {
    ComPtr<ID3D11Texture2D> back;
    OK(swap_chain->GetBuffer(0, IID_PPV_ARGS(back.GetAddressOf())));
    d3d_ctx->UpdateSubresource(back.Get(), 0, nullptr, pixels, width * 4, 0);
    OK(swap_chain->Present(0, 0));
}

static void init_swapchain(HWND window) {
    OK(D3D11CreateDevice(
        nullptr, D3D_DRIVER_TYPE_WARP, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        nullptr, 0, D3D11_SDK_VERSION, d3d_device.GetAddressOf(), nullptr, d3d_ctx.GetAddressOf()));
    ComPtr<IDXGIDevice> dxgi_device;
    OK(d3d_device.As(&dxgi_device));
    ComPtr<IDXGIAdapter> adapter;
    OK(dxgi_device->GetAdapter(adapter.GetAddressOf()));
    ComPtr<IDXGIFactory2> factory;
    OK(adapter->GetParent(IID_PPV_ARGS(factory.GetAddressOf())));

    DXGI_SWAP_CHAIN_DESC1 desc{};
    desc.Width = width;
    desc.Height = height;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = 2;
    desc.Scaling = DXGI_SCALING_STRETCH;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    desc.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
    OK(factory->CreateSwapChainForComposition(d3d_device.Get(), &desc, nullptr, swap_chain.GetAddressOf()));

    OK(DCompositionCreateDevice(dxgi_device.Get(), IID_PPV_ARGS(comp_device.GetAddressOf())));
    OK(comp_device->CreateTargetForHwnd(window, TRUE, comp_target.GetAddressOf()));
    OK(comp_device->CreateVisual(comp_visual.GetAddressOf()));
    OK(comp_visual->SetContent(swap_chain.Get()));
    OK(comp_target->SetRoot(comp_visual.Get()));
    // Prime both flip-chain buffers so any Present(0, 0) shows the rendered frame.
    upload_and_present();
    upload_and_present();
    OK(comp_device->Commit());
    OK(comp_device->WaitForCommitCompletion());
}

static auto counter() {
    LARGE_INTEGER at;
    QueryPerformanceCounter(&at);
    return at.QuadPart;
}

static LRESULT CALLBACK procedure(HWND window, UINT msg, WPARAM arg, LPARAM param) {
    if (msg == WM_NCCALCSIZE && (mode == 2 || mode == 3 || mode == 4) && arg == TRUE) {
        return 0;
    }
    if (msg == WM_SHOWWINDOW && arg == TRUE && (mode == 3 || mode == 4 || mode == 7)) {
        if (swap_chain) {
            OK(swap_chain->Present(0, 0));
        }
        return 0;
    }
    if (msg == WM_HOTKEY) {
        const auto start = counter();
        if (mode == 0 || mode == 1) {
            cloak(window, TRUE);
            ShowWindow(window, SW_SHOWNOACTIVATE);
            const auto shown = counter();
            blit(window);
            const auto copied = counter();
            cloak(window, FALSE);
            SetForegroundWindow(window);
            const auto focused = counter();
            LARGE_INTEGER hz;
            QueryPerformanceFrequency(&hz);
            const auto ms = 1000.0 / hz.QuadPart;
            printf("phase %d %.3f %.3f %.3f %d\n", mode, (shown - start) * ms, (copied - start) * ms,
                   (focused - start) * ms, GetForegroundWindow() == window ? 1 : 0);
            fflush(stdout);
            return 0;
        }
        if (uses_swapchain()) {
            ShowWindow(window, SW_RESTORE);
            const auto shown = counter();
            SetForegroundWindow(window);
            const auto focused = counter();
            LARGE_INTEGER hz;
            QueryPerformanceFrequency(&hz);
            const auto ms = 1000.0 / hz.QuadPart;
            printf("phase %d %.3f %.3f %.3f %d\n", mode, (shown - start) * ms, (shown - start) * ms,
                   (focused - start) * ms, GetForegroundWindow() == window ? 1 : 0);
            fflush(stdout);
            return 0;
        }
        if (mode == 5) {
            CHECK(SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA) != 0);
            CHECK(SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) != 0);
            const auto shown = counter();
            SetForegroundWindow(window);
            const auto focused = counter();
            LARGE_INTEGER hz;
            QueryPerformanceFrequency(&hz);
            const auto ms = 1000.0 / hz.QuadPart;
            printf("phase %d %.3f %.3f %.3f %d\n", mode, (shown - start) * ms, (shown - start) * ms,
                   (focused - start) * ms, GetForegroundWindow() == window ? 1 : 0);
            fflush(stdout);
            return 0;
        }
        if (mode == 6) {
            CHECK(SetWindowPos(window, HWND_TOPMOST, 680, 330, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE) != 0);
            const auto shown = counter();
            SetForegroundWindow(window);
            const auto focused = counter();
            LARGE_INTEGER hz;
            QueryPerformanceFrequency(&hz);
            const auto ms = 1000.0 / hz.QuadPart;
            printf("phase %d %.3f %.3f %.3f %d\n", mode, (shown - start) * ms, (shown - start) * ms,
                   (focused - start) * ms, GetForegroundWindow() == window ? 1 : 0);
            fflush(stdout);
            return 0;
        }
        return 0;
    }
    if (msg == WM_KEYDOWN && arg == VK_ESCAPE) {
        if (mode == 5) {
            CHECK(SetLayeredWindowAttributes(window, 0, 0, LWA_ALPHA) != 0);
            CHECK(SetWindowPos(window, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) != 0);
        } else if (mode == 6) {
            CHECK(SetWindowPos(window, nullptr, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) != 0);
        } else {
            ShowWindow(window, SW_HIDE);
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
    if (argc != 2 || !host || strcmp(host, "github-hosted") || !actions || strcmp(actions, "true")) return 2;
    mode = atoi(argv[1]);
    CHECK(mode >= 0 && mode <= 7);
    if (mode == 1 || mode == 4) {
        timeBeginPeriod(1);
    }
    SetProcessDPIAware();
    WNDCLASSW cls{};
    cls.hInstance = GetModuleHandleW(nullptr);
    cls.lpfnWndProc = procedure;
    cls.lpszClassName = L"SurfaceTest";
    CHECK(RegisterClassW(&cls) != 0);

    DWORD ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    DWORD style = WS_POPUP;
    if (mode == 2 || mode == 3 || mode == 4) {
        ex_style |= WS_EX_WINDOWEDGE | WS_EX_NOREDIRECTIONBITMAP;
        style = WS_CAPTION | WS_CLIPSIBLINGS;
    } else if (mode == 7) {
        ex_style |= WS_EX_NOREDIRECTIONBITMAP;
        style = WS_POPUP;
    } else {
        ex_style |= WS_EX_LAYERED;
    }

    int init_x = (mode == 6) ? -32000 : 680;
    int init_y = (mode == 6) ? -32000 : 330;
    auto window = CreateWindowExW(ex_style, cls.lpszClassName, L"Surface", style,
        init_x, init_y, width, height, nullptr, nullptr, cls.hInstance, nullptr);
    CHECK(window != nullptr);

    if (!uses_swapchain()) {
        CHECK(SetLayeredWindowAttributes(window, 0, (mode == 5) ? 0 : 255, LWA_ALPHA) != 0);
    }
    if (mode == 0 || mode == 1 || mode == 5 || mode == 6 || mode == 7) {
        BOOL disabled = TRUE;
        OK(DwmSetWindowAttribute(window, DWMWA_TRANSITIONS_FORCEDISABLED, &disabled, sizeof(disabled)));
    }

    HDC desktop = GetDC(nullptr);
    frame = CreateCompatibleDC(desktop);
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(info.bmiHeader);
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    auto bitmap = CreateDIBSection(desktop, &info, DIB_RGB_COLORS, &pixels, nullptr, 0);
    CHECK(frame && bitmap && SelectObject(frame, bitmap));
    ReleaseDC(nullptr, desktop);

    RECT bounds{0, 0, width, height};
    FillRect(frame, &bounds, static_cast<HBRUSH>(GetStockObject(WHITE_BRUSH)));
    SetTextColor(frame, RGB(18, 18, 18));
    SelectObject(frame, GetStockObject(DEFAULT_GUI_FONT));
    for (int i = 0; i != 13; ++i) {
        constexpr wchar_t label[] = L"First page   Sample text for presentation   https://example.net/history   123456789   12 minutes";
        TextOutW(frame, 10, i * 31 + 12, label, ARRAYSIZE(label) - 1);
    }
    CHECK(GdiFlush());
    // Set opaque alpha for premultiplied DXGI composition swapchain.
    auto* bytes = static_cast<unsigned char*>(pixels);
    for (int i = 0; i < width * height; ++i) {
        bytes[i * 4 + 3] = 255;
    }

    if (uses_swapchain()) {
        init_swapchain(window);
    } else if (mode == 5 || mode == 6) {
        ShowWindow(window, SW_SHOWNOACTIVATE);
        blit(window);
        if (mode == 5) {
            CHECK(SetWindowPos(window, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) != 0);
        }
    }

    CHECK(RegisterHotKey(window, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F10) != 0);
    MSG message;
    while (GetMessageW(&message, nullptr, 0, 0) > 0) {
        DispatchMessageW(&message);
    }
    if (mode == 1 || mode == 4) {
        timeEndPeriod(1);
    }
    return 0;
}
