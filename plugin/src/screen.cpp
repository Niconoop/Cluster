#include "screen.h"
#include "cluster_core.h"
#include "input.h"
#include "logging.h"
#include "menu.h"

#include <MinHook/MinHook.h>
#include <d3d11.h>
#include <dxgi.h>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <mutex>
#include <vector>

namespace cluster::screen
{
	namespace
	{
		constexpr uint32_t kDashWidth = 1280;
		constexpr uint32_t kDashFrameHeight = 480;
		constexpr uint32_t kDashTextureBaseHeight = 760;
		constexpr uint32_t kMaxDashLayouts = 8;
		constexpr uint64_t kPruneEvery = 300;
		constexpr uint64_t kTransparent = ~0ull;

		struct DashScreen
		{
			ID3D11Texture2D* texture = nullptr;
			uint32_t height = 0;
			bool rgba = false;
			uint64_t version = 0;
		};

		bool g_initialized = false;
		std::mutex g_mutex;
		std::vector<DashScreen> g_dashScreens;
		ID3D11DeviceContext* g_context = nullptr;
		std::vector<uint8_t> g_frameBgra;
		std::vector<uint8_t> g_scratch;
		uint64_t g_frameId = 0;
		uint32_t g_frameW = 0;
		uint32_t g_frameH = 0;
		uint64_t g_presents = 0;
		std::atomic<HWND> g_window{ nullptr };

		using CreateTexture2D_t = HRESULT(STDMETHODCALLTYPE*)(ID3D11Device*, const D3D11_TEXTURE2D_DESC*, const D3D11_SUBRESOURCE_DATA*, ID3D11Texture2D**);
		using Present_t = HRESULT(STDMETHODCALLTYPE*)(IDXGISwapChain*, UINT, UINT);

		CreateTexture2D_t g_origCreateTexture2D = nullptr;
		Present_t g_origPresent = nullptr;
		void* g_createTexture2DAddr = nullptr;
		void* g_presentAddr = nullptr;

		bool isDashTexture(const D3D11_TEXTURE2D_DESC& d)
		{
			return d.Width == kDashWidth
				&& d.Height >= kDashTextureBaseHeight
				&& d.Height < kDashTextureBaseHeight + kMaxDashLayouts
				&& d.MipLevels == 1
				&& d.ArraySize == 1
				&& d.SampleDesc.Count == 1
				&& (d.Format == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB || d.Format == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
		}

		HRESULT STDMETHODCALLTYPE hookedCreateTexture2D(
			ID3D11Device* device,
			const D3D11_TEXTURE2D_DESC* desc,
			const D3D11_SUBRESOURCE_DATA* initial,
			ID3D11Texture2D** texture)
		{
			if (!desc || !texture || !isDashTexture(*desc)) {
				return g_origCreateTexture2D(device, desc, initial, texture);
			}

			D3D11_TEXTURE2D_DESC live = *desc;
			live.Usage = D3D11_USAGE_DEFAULT;
			live.CPUAccessFlags = 0;
			live.BindFlags = D3D11_BIND_SHADER_RESOURCE;
			live.MiscFlags = 0;

			HRESULT hr = g_origCreateTexture2D(device, &live, initial, texture);
			if (FAILED(hr)) {
				CL_WARN("screen: Dash-Textur %ux%u konnte nicht beschreibbar erstellt werden (0x%08X)", desc->Width, desc->Height, hr);
				return g_origCreateTexture2D(device, desc, initial, texture);
			}
			if (*texture) {
				std::lock_guard<std::mutex> lock(g_mutex);
				if (!g_context) device->GetImmediateContext(&g_context);
				DashScreen s;
				s.texture = *texture;
				s.texture->AddRef();
				s.height = desc->Height;
				s.rgba = (desc->Format == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
				g_dashScreens.push_back(s);
				CL_LOG("screen: Dash-Textur %ux%u erkannt (%zu aktiv)", desc->Width, desc->Height, g_dashScreens.size());
			}
			return hr;
		}

		void pruneLocked()
		{
			g_dashScreens.erase(std::remove_if(g_dashScreens.begin(), g_dashScreens.end(), [](DashScreen& s) {
				s.texture->AddRef();
				if (s.texture->Release() > 1) return false;
				s.texture->Release();
				CL_LOG("screen: ungenutzte Dash-Textur freigegeben");
				return true;
			}), g_dashScreens.end());
		}

		void uploadDash()
		{
			const size_t expectedBytes = static_cast<size_t>(kDashWidth) * kDashFrameHeight * 4;
			if (g_frameBgra.size() < expectedBytes) g_frameBgra.resize(expectedBytes);

			uint32_t w = 0, h = 0;
			if (cluster_core_take_frame(&g_frameId, g_frameBgra.data(), g_frameBgra.size(), &w, &h)) {
				g_frameW = w;
				g_frameH = h;
			}

			std::unique_lock<std::mutex> lock(g_mutex, std::try_to_lock);
			if (!lock.owns_lock()) return;
			if (++g_presents % kPruneEvery == 0) pruneLocked();

			const bool present = !g_dashScreens.empty() && g_context != nullptr;
			cluster_core_set_dash_present(present ? 1 : 0);
			if (!present) return;

			const bool enabled = cluster_core_is_enabled() != 0;
			const bool haveFrame = g_frameId != 0 && g_frameW == kDashWidth && g_frameH == kDashFrameHeight;
			const bool show = enabled && haveFrame;
			const UINT pitch = kDashWidth * 4;

			for (DashScreen& s : g_dashScreens) {
				if (show ? (s.version == g_frameId) : (s.version == kTransparent)) continue;

				if (show) {
					if (!s.rgba) {
						if (s.version == 0 || s.version == kTransparent) {
							g_scratch.resize(static_cast<size_t>(pitch) * s.height);
							uint8_t* dst = g_scratch.data();
							std::memcpy(dst, g_frameBgra.data(), static_cast<size_t>(pitch) * kDashFrameHeight);
							const uint8_t* lastRow = dst + static_cast<size_t>(kDashFrameHeight - 1) * pitch;
							for (uint32_t y = kDashFrameHeight; y < s.height; ++y) {
								std::memcpy(dst + static_cast<size_t>(y) * pitch, lastRow, pitch);
							}
							g_context->UpdateSubresource(s.texture, 0, nullptr, dst, pitch, 0);
						} else {
							const D3D11_BOX box{ 0, 0, 0, kDashWidth, kDashFrameHeight, 1 };
							g_context->UpdateSubresource(s.texture, 0, &box, g_frameBgra.data(), pitch, 0);
						}
					} else {
						g_scratch.resize(static_cast<size_t>(pitch) * s.height);
						uint8_t* dst = g_scratch.data();
						const size_t pxCount = static_cast<size_t>(kDashWidth) * kDashFrameHeight;
						for (size_t i = 0; i < pxCount; ++i) {
							dst[i * 4 + 0] = g_frameBgra[i * 4 + 2];
							dst[i * 4 + 1] = g_frameBgra[i * 4 + 1];
							dst[i * 4 + 2] = g_frameBgra[i * 4 + 0];
							dst[i * 4 + 3] = 255;
						}
						const uint8_t* lastRow = dst + static_cast<size_t>(kDashFrameHeight - 1) * pitch;
						for (uint32_t y = kDashFrameHeight; y < s.height; ++y) {
							std::memcpy(dst + static_cast<size_t>(y) * pitch, lastRow, pitch);
						}
						g_context->UpdateSubresource(s.texture, 0, nullptr, dst, pitch, 0);
					}
					s.version = g_frameId;
				} else {
					g_scratch.assign(static_cast<size_t>(pitch) * s.height, 0);
					g_context->UpdateSubresource(s.texture, 0, nullptr, g_scratch.data(), pitch, 0);
					s.version = kTransparent;
				}
			}
		}

		HRESULT STDMETHODCALLTYPE hookedPresent(IDXGISwapChain* swapChain, UINT sync, UINT flags)
		{
			DXGI_SWAP_CHAIN_DESC desc{};
			const bool hasDesc = SUCCEEDED(swapChain->GetDesc(&desc));
			if (hasDesc && desc.OutputWindow && !g_window.load(std::memory_order_relaxed)) {
				g_window.store(desc.OutputWindow, std::memory_order_relaxed);
			}
			const bool foreground = hasDesc && desc.OutputWindow && (GetForegroundWindow() == desc.OutputWindow);

			__try {
				uploadDash();
				cluster::input::onFrame(desc.OutputWindow, foreground);
				if (hasDesc) cluster::menu::onPresent(swapChain, desc, foreground);
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {}

			return g_origPresent(swapChain, sync, flags);
		}
	}

	bool init()
	{
		if (g_initialized) return true;

		WNDCLASSEXW wc{ sizeof(wc) };
		wc.lpfnWndProc = DefWindowProcW;
		wc.hInstance = GetModuleHandleW(nullptr);
		wc.lpszClassName = L"ClusterDummyDX11Window";
		RegisterClassExW(&wc);
		HWND dummy = CreateWindowExW(0, wc.lpszClassName, L"", WS_OVERLAPPED, 0, 0, 16, 16, nullptr, nullptr, wc.hInstance, nullptr);

		DXGI_SWAP_CHAIN_DESC desc{};
		desc.BufferCount = 1;
		desc.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
		desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
		desc.OutputWindow = dummy;
		desc.SampleDesc.Count = 1;
		desc.Windowed = TRUE;

		IDXGISwapChain* swapChain = nullptr;
		ID3D11Device* device = nullptr;
		ID3D11DeviceContext* context = nullptr;
		const HRESULT hr = D3D11CreateDeviceAndSwapChain(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, 0, nullptr, 0,
			D3D11_SDK_VERSION, &desc, &swapChain, &device, nullptr, &context);
		if (FAILED(hr)) {
			CL_ERROR("screen: D3D11CreateDeviceAndSwapChain fehlgeschlagen (0x%08X)", hr);
			if (dummy) DestroyWindow(dummy);
			return false;
		}

		g_presentAddr = (*reinterpret_cast<void***>(swapChain))[8];
		g_createTexture2DAddr = (*reinterpret_cast<void***>(device))[5];
		context->Release();
		device->Release();
		swapChain->Release();
		if (dummy) DestroyWindow(dummy);

		const bool ok =
			MH_CreateHook(g_createTexture2DAddr, reinterpret_cast<LPVOID>(&hookedCreateTexture2D), reinterpret_cast<LPVOID*>(&g_origCreateTexture2D)) == MH_OK
			&& MH_EnableHook(g_createTexture2DAddr) == MH_OK
			&& MH_CreateHook(g_presentAddr, reinterpret_cast<LPVOID>(&hookedPresent), reinterpret_cast<LPVOID*>(&g_origPresent)) == MH_OK
			&& MH_EnableHook(g_presentAddr) == MH_OK;

		if (!ok) {
			CL_ERROR("screen: D3D11-Hooks fehlgeschlagen");
			return false;
		}
		g_initialized = true;
		CL_LOG("screen: D3D11-Hooks aktiv (CreateTexture2D & Present)");
		return true;
	}

	void shutdown()
	{
		if (!g_initialized) return;
		cluster_core_set_dash_present(0);
		for (void* at : { g_presentAddr, g_createTexture2DAddr }) {
			if (at) {
				MH_DisableHook(at);
				MH_RemoveHook(at);
			}
		}
		g_presentAddr = g_createTexture2DAddr = nullptr;
		Sleep(50);

		cluster::menu::shutdown();

		std::lock_guard<std::mutex> lock(g_mutex);
		for (DashScreen& s : g_dashScreens) s.texture->Release();
		g_dashScreens.clear();
		if (g_context) { g_context->Release(); g_context = nullptr; }
		g_frameBgra.clear();
		g_scratch.clear();
		g_initialized = false;
	}

	HWND gameWindow() { return g_window.load(std::memory_order_relaxed); }
}
