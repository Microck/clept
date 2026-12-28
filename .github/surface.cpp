#define _WIN32_WINNT 0x0A00
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dwmapi.h>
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

static HANDLE repaint;
static volatile LONG ticks;
static void *pixels;

static auto counter() {
    LARGE_INTEGER at;
    QueryPerformanceCounter(&at);
    return at.QuadPart;
}

using Boost = HRESULT (WINAPI*)(BOOL);
using NextTick = DWORD (WINAPI*)(UINT,const HANDLE*,DWORD);
static Boost boost;
static NextTick tick;
static bool active;
static volatile LONG hidden;

// Timing controls in a stand-alone fixture. Measure wake-ups without rendering background frames.
static DWORD WINAPI observe(void*) {
    for (;;) {
        check(WaitForSingleObject(repaint,INFINITE)==WAIT_OBJECT_0);
        const auto start=GetTickCount64();
        do {
            const auto before=GetTickCount64();
            if (mode == 7) check(tick(0,nullptr,5000)==0);
            else check(SUCCEEDED(DwmFlush()));
            InterlockedIncrement(&ticks);
            if (mode==3) break;
            const auto gap = mode==4 ? 160u : mode==5 ? 60u : 0u;
            if (gap) Sleep(gap);
            else if (GetTickCount64()==before) Sleep(1);
            if (GetTickCount64()-start>=2500 || !InterlockedCompareExchange(&hidden,0,0)) break;
        } while (true);
    }
}

static LRESULT CALLBACK procedure(HWND window, UINT msg, WPARAM arg, LPARAM param) {
    if (msg == WM_HOTKEY) {
        const auto start = counter();
        InterlockedExchange(&hidden,0);
        if (!active && (mode==1 || mode==2)) {
            check(SUCCEEDED(boost(TRUE)));
            if (mode==2) check(SUCCEEDED(DwmEnableMMCSS(TRUE)));
            active=true;
        }
        if (active) check(SetTimer(window,1,4000,nullptr)!=0);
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
        printf("phase %d %.3f %.3f %.3f %d\n", mode, (shown-start)*ms, (copied-start)*ms,
               (focused-start)*ms, GetForegroundWindow()==window ? 1 : 0);
        fflush(stdout);
        return 0;
    }
    if (msg == WM_TIMER && active) {
        KillTimer(window,1);
        check(SUCCEEDED(boost(FALSE)));
        if (mode==2) check(SUCCEEDED(DwmEnableMMCSS(FALSE)));
        active=false;
        return 0;
    }
    if (msg == WM_KEYDOWN && arg == VK_ESCAPE) {
        ShowWindow(window, SW_HIDE);
        InterlockedExchange(&hidden,1);
        if (mode>=3) check(SetEvent(repaint)!=0);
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
    const auto flags = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    auto window = CreateWindowExW(flags, cls.lpszClassName, L"Surface", WS_POPUP,
        680, 330, width, height, nullptr, nullptr, cls.hInstance, nullptr);
    check(window != nullptr);
    check(SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA) != 0);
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
    if (mode==1 || mode==2 || mode==7) {
        const auto dcomp=LoadLibraryExW(L"dcomp.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
        check(dcomp != nullptr);
        boost=reinterpret_cast<Boost>(GetProcAddress(dcomp, "DCompositionBoostCompositorClock"));
        tick=reinterpret_cast<NextTick>(GetProcAddress(dcomp, "DCompositionWaitForCompositorClock"));
        check(boost && tick);
    }
    if (mode>=3) {
        repaint=CreateEventW(nullptr,FALSE,FALSE,nullptr);
        check(repaint && CreateThread(nullptr,0,observe,window,0,nullptr));
    }
    check(RegisterHotKey(window, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F10) != 0);
    MSG message;
    while (GetMessageW(&message, nullptr, 0, 0) > 0) DispatchMessageW(&message);
}
