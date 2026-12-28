// Throwaway #224. Require an actual D3D11 hardware device. No software fallback.
#include <windows.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <cstdio>
#ifdef RALLY
#include "Rally.hpp"
#endif
using Microsoft::WRL::ComPtr;

#ifdef STANDALONE
constexpr int left = 300, lifetime = 100000;
#else
constexpr int left = 32, lifetime = 4250;
extern "C" __declspec(dllexport)
#endif
HRESULT Hardware(int* presented, int* occluded, int* advances, int* resets)
{
    *presented = *occluded = *advances = *resets = 0;
    HWND hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE, L"STATIC", L"Trial 224",
        WS_POPUP | WS_VISIBLE, left, 220, 192, 128, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    if (!hwnd) return HRESULT_FROM_WIN32(GetLastError());
    struct Cleanup { HWND window; ~Cleanup() { DestroyWindow(window); } } cleanup{hwnd};
    DXGI_SWAP_CHAIN_DESC desc{};
    desc.BufferDesc.Width = 192;
    desc.BufferDesc.Height = 128;
    desc.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = 2;
    desc.OutputWindow = hwnd;
    desc.Windowed = TRUE;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    ComPtr<IDXGISwapChain> swap;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    HRESULT hr = D3D11CreateDeviceAndSwapChain(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, 0,
        nullptr, 0, D3D11_SDK_VERSION, &desc, &swap, &device, nullptr, &context);
    if (FAILED(hr)) return hr;
    ComPtr<ID3D11Texture2D> buffer;
    hr = swap->GetBuffer(0, IID_PPV_ARGS(&buffer));
    if (FAILED(hr)) return hr;
    ComPtr<ID3D11RenderTargetView> view;
    hr = device->CreateRenderTargetView(buffer.Get(), nullptr, &view);
    if (FAILED(hr)) return hr;
    DXGI_FRAME_STATISTICS last{};
#ifdef RALLY
    Rally rally;
#endif
    bool valid = false;
    auto end = GetTickCount64() + lifetime;
    while (GetTickCount64() < end) {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
#ifdef RALLY
            if (msg.hwnd == hwnd && msg.message == WM_MOUSEMOVE) rally.move(LOWORD(msg.lParam));
#endif
            DispatchMessageW(&msg);
        }
        if (!IsWindow(hwnd)) break;
#ifdef RALLY
        rally.draw(context.Get(),buffer.Get());
#else
        float color[] = {0.08f, 0.25f + (*presented % 120) / 400.f, 0.45f, 1.f};
        context->ClearRenderTargetView(view.Get(), color);
#endif
        hr = swap->Present(0, 0);
        if (FAILED(hr)) return hr;
        if (hr == S_OK) ++*presented;
        else if (hr == DXGI_STATUS_OCCLUDED) ++*occluded;
        DXGI_FRAME_STATISTICS stats{};
        HRESULT status = swap->GetFrameStatistics(&stats);
        if (status == S_OK) {
            if (valid && stats.PresentCount > last.PresentCount &&
                stats.PresentRefreshCount > last.PresentRefreshCount) ++*advances;
            valid = true;
            last = stats;
        } else {
            valid = false;
            if (status != DXGI_ERROR_FRAME_STATISTICS_DISJOINT) return status;
            ++*resets;
        }
        Sleep(16);
    }
#ifdef RALLY
    std::printf("Rally returns=%d manual=%d\n",rally.hits,int(rally.manual));
#endif
    return hr;
}

#ifdef STANDALONE
// Ordinary desktop process. No IPC, tracing or custom security descriptor.
int main()
{
    int presented, occluded, advances, resets;
    HRESULT hr = Hardware(&presented, &occluded, &advances, &resets);
    std::printf("Standalone hr=%08lX presents=%d occluded=%d displayAdvances=%d resets=%d\n",
        static_cast<unsigned long>(hr), presented, occluded, advances, resets);
    return FAILED(hr) || advances < 2 ? 1 : 0;
}
#endif
