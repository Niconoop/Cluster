#include "input.h"
#include "cluster_core.h"
#include "logging.h"
#include "menu.h"
#include "telemetry.h"

#define DIRECTINPUT_VERSION 0x0800
#include <dinput.h>
#include <MinHook/MinHook.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstring>
#include <mutex>
#include <optional>
#include <unordered_map>
#include <vector>

namespace cluster::input
{
	namespace
	{
		constexpr size_t kGetDeviceState = 9;
		constexpr size_t kGetDeviceData = 10;
		constexpr DWORD kMaxFormat = 512;
		constexpr size_t kMouseButtons = 3;
		constexpr DWORD kKeyboardState = 256;
		constexpr size_t kEventHead = 8;
		constexpr ULONGLONG kBufferedRecentMs = 500;
		constexpr ULONGLONG kJoyDebounceMs = 180;

		using GetDeviceState_t = HRESULT(STDMETHODCALLTYPE*)(void*, DWORD, void*);
		using GetDeviceData_t = HRESULT(STDMETHODCALLTYPE*)(void*, DWORD, DIDEVICEOBJECTDATA*, DWORD*, DWORD);

		constexpr size_t kSlots = 8;
		std::array<GetDeviceState_t, kSlots> g_origState{};
		std::array<GetDeviceData_t, kSlots> g_origData{};
		std::vector<void*> g_hooked;

		thread_local int t_depth = 0;

		struct MouseLayout
		{
			std::optional<DWORD> x, y, wheel;
			std::array<std::optional<DWORD>, kMouseButtons> buttons{};

			int object(DWORD offset) const
			{
				if (x && *x == offset) return 0;
				if (y && *y == offset) return 1;
				if (wheel && *wheel == offset) return 2;
				for (size_t i = 0; i < kMouseButtons; ++i) {
					if (buttons[i] && *buttons[i] == offset) return 3 + static_cast<int>(i);
				}
				return -1;
			}
		};

		enum class Kind { Mouse, Keyboard, Other };
		struct Device
		{
			Kind kind = Kind::Other;
			MouseLayout layout;
			std::vector<std::optional<DWORD>> joyButtons;
		};

		std::mutex g_mutex;
		std::unordered_map<void*, Device> g_devices;
		std::unordered_map<void*, ULONGLONG> g_bufferedRead;
		std::unordered_map<void*, bool> g_joyDisplayHeld;
		std::unordered_map<void*, bool> g_joyZoomHeld;
		std::atomic<ULONGLONG> g_lastDisplayTrigger{ 0 };
		std::atomic<ULONGLONG> g_lastZoomTrigger{ 0 };

		// Menü-Maus-Akkumulatoren (aus DirectInput8 gespeist)
		std::atomic<LONG> g_mouseX{ 0 };
		std::atomic<LONG> g_mouseY{ 0 };
		std::atomic<LONG> g_wheel{ 0 };
		std::atomic<bool> g_mouseLeft{ false };
		std::atomic<bool> g_mouseRight{ false };

		// Gecachte Spieltasten aus controls.sii
		std::atomic<uint32_t> g_displayVk{ 0 };
		std::atomic<uint32_t> g_displayJoy{ 0 };
		std::atomic<uint32_t> g_zoomVk{ 0 };
		std::atomic<uint32_t> g_zoomJoy{ 0 };
		ULONGLONG g_lastBindingsRefresh = 0;
		bool g_wasDisplayVkDown = false;
		bool g_wasZoomVkDown = false;

		void triggerDisplay()
		{
			const ULONGLONG now = GetTickCount64();
			const ULONGLONG prev = g_lastDisplayTrigger.load(std::memory_order_relaxed);
			if (now - prev < kJoyDebounceMs) return;
			if (g_lastDisplayTrigger.compare_exchange_strong(
					const_cast<ULONGLONG&>(prev), now)) {
				cluster_core_cycle_widget();
			}
		}

		void triggerZoom()
		{
			const ULONGLONG now = GetTickCount64();
			const ULONGLONG prev = g_lastZoomTrigger.load(std::memory_order_relaxed);
			if (now - prev < kJoyDebounceMs) return;
			if (g_lastZoomTrigger.compare_exchange_strong(
					const_cast<ULONGLONG&>(prev), now)) {
				cluster_core_cycle_zoom();
			}
		}

		bool objectAt(void* device, DWORD offset, GUID& type, DWORD& objectType)
		{
			auto* w = static_cast<IDirectInputDevice8W*>(device);
			DIDEVICEOBJECTINSTANCEW iw{};
			iw.dwSize = sizeof(iw);
			if (SUCCEEDED(w->GetObjectInfo(&iw, offset, DIPH_BYOFFSET))) {
				type = iw.guidType;
				objectType = iw.dwType;
				return true;
			}
			auto* a = static_cast<IDirectInputDevice8A*>(device);
			DIDEVICEOBJECTINSTANCEA ia{};
			ia.dwSize = sizeof(ia);
			if (SUCCEEDED(a->GetObjectInfo(&ia, offset, DIPH_BYOFFSET))) {
				type = ia.guidType;
				objectType = ia.dwType;
				return true;
			}
			return false;
		}

		MouseLayout probeMouse(void* device)
		{
			MouseLayout layout;
			std::vector<std::pair<DWORD, DWORD>> buttons;
			for (DWORD offset = 0; offset < kMaxFormat; ++offset) {
				GUID type{};
				DWORD objectType = 0;
				if (!objectAt(device, offset, type, objectType)) continue;
				if (type == GUID_XAxis) layout.x = offset;
				else if (type == GUID_YAxis) layout.y = offset;
				else if (type == GUID_ZAxis) layout.wheel = offset;
				else if (type == GUID_Button || (objectType & 0x0c) != 0) buttons.push_back({ (objectType >> 8) & 0xffff, offset });
			}
			std::sort(buttons.begin(), buttons.end());
			for (size_t i = 0; i < kMouseButtons && i < buttons.size(); ++i) layout.buttons[i] = buttons[i].second;
			return layout;
		}

		std::vector<std::optional<DWORD>> probeJoyButtons(void* device)
		{
			std::vector<std::pair<DWORD, DWORD>> buttons;
			for (DWORD offset = 0; offset < kMaxFormat; ++offset) {
				GUID type{};
				DWORD objectType = 0;
				if (!objectAt(device, offset, type, objectType)) continue;
				if (type == GUID_Button || (objectType & 0x0c) != 0) {
					buttons.push_back({ (objectType >> 8) & 0xffff, offset });
				}
			}
			std::sort(buttons.begin(), buttons.end());
			std::vector<std::optional<DWORD>> out(buttons.size());
			for (size_t i = 0; i < buttons.size(); ++i) out[i] = buttons[i].second;
			CL_LOG("input: controller %p erkannt (%zu Tasten)", device, out.size());
			return out;
		}

		Device deviceOf(void* device)
		{
			{
				std::lock_guard<std::mutex> lock(g_mutex);
				auto it = g_devices.find(device);
				if (it != g_devices.end()) return it->second;
			}
			Device d;
			DIDEVCAPS caps{};
			caps.dwSize = sizeof(caps);
			if (SUCCEEDED(static_cast<IDirectInputDevice8W*>(device)->GetCapabilities(&caps))) {
				switch (caps.dwDevType & 0xff) {
				case DI8DEVTYPE_MOUSE: d.kind = Kind::Mouse; d.layout = probeMouse(device); break;
				case DI8DEVTYPE_KEYBOARD: d.kind = Kind::Keyboard; break;
				default: d.kind = Kind::Other; d.joyButtons = probeJoyButtons(device); break;
				}
			}
			std::lock_guard<std::mutex> lock(g_mutex);
			g_devices[device] = d;
			return d;
		}

		void onState(void* device, DWORD size, uint8_t* state)
		{
			const Device d = deviceOf(device);
			const bool menuCapturing = cluster::menu::isCapturing();

			if (d.kind == Kind::Keyboard) {
				if (menuCapturing) std::memset(state, 0, size);
				return;
			}

			if (d.kind == Kind::Mouse) {
				if (!menuCapturing) return;
				const MouseLayout& l = d.layout;
				auto axis = [&](const std::optional<DWORD>& at) -> LONG {
					if (!at || *at + 4 > size) return 0;
					LONG v = 0;
					std::memcpy(&v, state + *at, 4);
					return v;
				};
				ULONGLONG buffered = 0;
				{
					std::lock_guard<std::mutex> lock(g_mutex);
					auto it = g_bufferedRead.find(device);
					if (it != g_bufferedRead.end()) buffered = it->second;
				}
				if (buffered == 0 || GetTickCount64() - buffered >= kBufferedRecentMs) {
					g_mouseX.fetch_add(axis(l.x), std::memory_order_relaxed);
					g_mouseY.fetch_add(axis(l.y), std::memory_order_relaxed);
					g_wheel.fetch_add(axis(l.wheel), std::memory_order_relaxed);
				}
				if (l.buttons[0] && *l.buttons[0] < size) g_mouseLeft.store((state[*l.buttons[0]] & 0x80) != 0, std::memory_order_relaxed);
				if (l.buttons[1] && *l.buttons[1] < size) g_mouseRight.store((state[*l.buttons[1]] & 0x80) != 0, std::memory_order_relaxed);
				std::memset(state, 0, size);
				return;
			}

			// Gamecontroller / Lenkrad (rein über DirectInput 8 – niemals WinMM joyGetPosEx!)
			if (!menuCapturing && cluster_core_is_enabled() && !cluster::telemetry::paused()) {
				auto checkJoy = [&](uint32_t btn, std::unordered_map<void*, bool>& heldMap, void (*onPress)()) {
					if (btn == 0) return;
					const size_t idx = static_cast<size_t>(btn - 1);
					const DWORD ofs = (idx < d.joyButtons.size() && d.joyButtons[idx]) ? *d.joyButtons[idx] : static_cast<DWORD>(48 + idx);
					if (ofs >= size) return;
					const bool down = (state[ofs] & 0x80) != 0;
					bool fire = false;
					{
						std::lock_guard<std::mutex> lock(g_mutex);
						bool& was = heldMap[device];
						if (down && !was) { was = true; fire = true; }
						else if (!down) { was = false; }
					}
					if (fire) onPress();
				};
				checkJoy(g_displayJoy.load(std::memory_order_relaxed), g_joyDisplayHeld, &triggerDisplay);
				checkJoy(g_zoomJoy.load(std::memory_order_relaxed), g_joyZoomHeld, &triggerZoom);
			}
		}

		void onData(void* device, DWORD objectSize, DIDEVICEOBJECTDATA* data, DWORD* count, DWORD flags)
		{
			if (!count || *count == 0) return;
			const Device d = deviceOf(device);
			const bool peek = (flags & DIGDD_PEEK) != 0;
			const bool menuCapturing = cluster::menu::isCapturing();

			if (d.kind == Kind::Other) {
				if (!peek && !menuCapturing && data && objectSize >= kEventHead && cluster_core_is_enabled() && !cluster::telemetry::paused()) {
					const uint32_t dispBtn = g_displayJoy.load(std::memory_order_relaxed);
					const uint32_t zoomBtn = g_zoomJoy.load(std::memory_order_relaxed);
					if (dispBtn > 0 || zoomBtn > 0) {
						auto ofsOf = [&](uint32_t btn) -> DWORD {
							const size_t idx = static_cast<size_t>(btn - 1);
							return (idx < d.joyButtons.size() && d.joyButtons[idx]) ? *d.joyButtons[idx] : static_cast<DWORD>(48 + idx);
						};
						const DWORD dispOfs = dispBtn > 0 ? ofsOf(dispBtn) : ~0u;
						const DWORD zoomOfs = zoomBtn > 0 ? ofsOf(zoomBtn) : ~0u;
						const uint8_t* raw = reinterpret_cast<const uint8_t*>(data);
						for (DWORD i = 0; i < *count; ++i) {
							uint32_t ofs = 0, val = 0;
							std::memcpy(&ofs, raw + i * objectSize, 4);
							std::memcpy(&val, raw + i * objectSize + 4, 4);
							if ((val & 0x80) == 0) continue;
							if (dispBtn > 0 && ofs == dispOfs) triggerDisplay();
							if (zoomBtn > 0 && ofs == zoomOfs) triggerZoom();
						}
					}
				}
				return;
			}

			if (d.kind == Kind::Mouse && !peek) {
				std::lock_guard<std::mutex> lock(g_mutex);
				g_bufferedRead[device] = GetTickCount64();
			}

			if (!menuCapturing) return;
			if (!data || objectSize < kEventHead) {
				*count = 0;
				return;
			}

			if (d.kind == Kind::Mouse) {
				if (!peek) {
					const MouseLayout& l = d.layout;
					const uint8_t* raw = reinterpret_cast<const uint8_t*>(data);
					for (DWORD i = 0; i < *count; ++i) {
						uint32_t ofs = 0, val = 0;
						std::memcpy(&ofs, raw + i * objectSize, 4);
						std::memcpy(&val, raw + i * objectSize + 4, 4);
						switch (l.object(ofs)) {
						case 0: g_mouseX.fetch_add(static_cast<LONG>(val), std::memory_order_relaxed); break;
						case 1: g_mouseY.fetch_add(static_cast<LONG>(val), std::memory_order_relaxed); break;
						case 2: g_wheel.fetch_add(static_cast<LONG>(val), std::memory_order_relaxed); break;
						case 3: g_mouseLeft.store((val & 0x80) != 0, std::memory_order_relaxed); break;
						case 4: g_mouseRight.store((val & 0x80) != 0, std::memory_order_relaxed); break;
						default: break;
						}
					}
				}
				*count = 0;
				return;
			}

			if (d.kind == Kind::Keyboard) {
				// Loslassen durchlassen, damit Tasten im Spiel nicht hängen bleiben
				DWORD kept = 0;
				uint8_t* raw = reinterpret_cast<uint8_t*>(data);
				for (DWORD i = 0; i < *count; ++i) {
					uint32_t val = 0;
					std::memcpy(&val, raw + i * objectSize + 4, 4);
					if (val & 0x80) continue;
					if (kept != i) std::memmove(raw + kept * objectSize, raw + i * objectSize, objectSize);
					++kept;
				}
				*count = kept;
			}
		}

		template <size_t N>
		HRESULT STDMETHODCALLTYPE stateDetour(void* device, DWORD size, void* data)
		{
			const int depth = t_depth++;
			const HRESULT hr = g_origState[N](device, size, data);
			t_depth = depth;
			if (depth == 0 && SUCCEEDED(hr) && data) {
				__try { onState(device, size, static_cast<uint8_t*>(data)); }
				__except (EXCEPTION_EXECUTE_HANDLER) {}
			}
			return hr;
		}

		template <size_t N>
		HRESULT STDMETHODCALLTYPE dataDetour(void* device, DWORD objectSize, DIDEVICEOBJECTDATA* data, DWORD* count, DWORD flags)
		{
			const int depth = t_depth++;
			const HRESULT hr = g_origData[N](device, objectSize, data, count, flags);
			t_depth = depth;
			if (depth == 0 && SUCCEEDED(hr) && count) {
				__try { onData(device, objectSize, data, count, flags); }
				__except (EXCEPTION_EXECUTE_HANDLER) {}
			}
			return hr;
		}

		constexpr std::array<GetDeviceState_t, kSlots> kStateDetours = {
			&stateDetour<0>, &stateDetour<1>, &stateDetour<2>, &stateDetour<3>,
			&stateDetour<4>, &stateDetour<5>, &stateDetour<6>, &stateDetour<7>
		};
		constexpr std::array<GetDeviceData_t, kSlots> kDataDetours = {
			&dataDetour<0>, &dataDetour<1>, &dataDetour<2>, &dataDetour<3>,
			&dataDetour<4>, &dataDetour<5>, &dataDetour<6>, &dataDetour<7>
		};

		void* vtableEntry(void* object, size_t slot) { return (*static_cast<void***>(object))[slot]; }
	}

	bool init()
	{
		const HINSTANCE instance = GetModuleHandleW(nullptr);
		IDirectInput8W* w = nullptr;
		IDirectInput8A* a = nullptr;
		if (FAILED(DirectInput8Create(instance, DIRECTINPUT_VERSION, IID_IDirectInput8W, reinterpret_cast<void**>(&w), nullptr)) ||
			FAILED(DirectInput8Create(instance, DIRECTINPUT_VERSION, IID_IDirectInput8A, reinterpret_cast<void**>(&a), nullptr))) {
			CL_WARN("input: DirectInput8Create fehlgeschlagen");
			if (w) w->Release();
			if (a) a->Release();
			return false;
		}

		std::vector<void*> states, datas;
		for (const GUID& guid : { GUID_SysMouse, GUID_SysKeyboard }) {
			IDirectInputDevice8W* dw = nullptr;
			IDirectInputDevice8A* da = nullptr;
			if (SUCCEEDED(w->CreateDevice(guid, &dw, nullptr)) && dw) {
				states.push_back(vtableEntry(dw, kGetDeviceState));
				datas.push_back(vtableEntry(dw, kGetDeviceData));
				dw->Release();
			}
			if (SUCCEEDED(a->CreateDevice(guid, &da, nullptr)) && da) {
				states.push_back(vtableEntry(da, kGetDeviceState));
				datas.push_back(vtableEntry(da, kGetDeviceData));
				da->Release();
			}
		}

		// Angeschlossene Lenkräder / Gamecontroller ebenfalls prüfen
		struct EnumCtxW { IDirectInput8W* di; std::vector<void*>* states; std::vector<void*>* datas; };
		struct EnumCtxA { IDirectInput8A* di; std::vector<void*>* states; std::vector<void*>* datas; };
		EnumCtxW ctxW{ w, &states, &datas };
		w->EnumDevices(DI8DEVCLASS_GAMECTRL, [](LPCDIDEVICEINSTANCEW inst, LPVOID ref) -> BOOL {
			auto* c = static_cast<EnumCtxW*>(ref);
			IDirectInputDevice8W* dev = nullptr;
			if (SUCCEEDED(c->di->CreateDevice(inst->guidInstance, &dev, nullptr)) && dev) {
				c->states->push_back(vtableEntry(dev, kGetDeviceState));
				c->datas->push_back(vtableEntry(dev, kGetDeviceData));
				dev->Release();
			}
			return DIENUM_CONTINUE;
		}, &ctxW, DIEDFL_ATTACHEDONLY);

		EnumCtxA ctxA{ a, &states, &datas };
		a->EnumDevices(DI8DEVCLASS_GAMECTRL, [](LPCDIDEVICEINSTANCEA inst, LPVOID ref) -> BOOL {
			auto* c = static_cast<EnumCtxA*>(ref);
			IDirectInputDevice8A* dev = nullptr;
			if (SUCCEEDED(c->di->CreateDevice(inst->guidInstance, &dev, nullptr)) && dev) {
				c->states->push_back(vtableEntry(dev, kGetDeviceState));
				c->datas->push_back(vtableEntry(dev, kGetDeviceData));
				dev->Release();
			}
			return DIENUM_CONTINUE;
		}, &ctxA, DIEDFL_ATTACHEDONLY);

		w->Release();
		a->Release();

		auto hookEach = [](const std::vector<void*>& functions, auto& originals, const auto& detours) {
			std::vector<void*> done;
			for (void* fn : functions) {
				if (std::find(done.begin(), done.end(), fn) != done.end() || done.size() >= kSlots) continue;
				const size_t slot = done.size();
				if (MH_CreateHook(fn, reinterpret_cast<LPVOID>(detours[slot]), reinterpret_cast<LPVOID*>(&originals[slot])) != MH_OK ||
					MH_EnableHook(fn) != MH_OK) {
					CL_WARN("input: DirectInput-Hook fehlgeschlagen (%p)", fn);
					continue;
				}
				done.push_back(fn);
				g_hooked.push_back(fn);
			}
		};
		hookEach(states, g_origState, kStateDetours);
		hookEach(datas, g_origData, kDataDetours);
		CL_LOG("input: %zu DirectInput-8-Funktionen gehookt (Tastatur, Maus & Lenkrad)", g_hooked.size());
		return !g_hooked.empty();
	}

	void shutdown()
	{
		for (void* fn : g_hooked) {
			MH_DisableHook(fn);
			MH_RemoveHook(fn);
		}
		g_hooked.clear();
		std::lock_guard<std::mutex> lock(g_mutex);
		g_devices.clear();
		g_bufferedRead.clear();
		g_joyDisplayHeld.clear();
		g_joyZoomHeld.clear();
	}

	void onFrame(HWND gameWindow, bool foreground)
	{
		const ULONGLONG now = GetTickCount64();
		if (now - g_lastBindingsRefresh >= 3000) {
			g_lastBindingsRefresh = now;
			ClusterBindings b{};
			cluster_core_get_bindings(&b);
			g_displayVk.store(b.display_vk, std::memory_order_relaxed);
			g_displayJoy.store(b.display_joy, std::memory_order_relaxed);
			g_zoomVk.store(b.zoom_vk, std::memory_order_relaxed);
			g_zoomJoy.store(b.zoom_joy, std::memory_order_relaxed);
		}

		const bool active = foreground && (!gameWindow || GetForegroundWindow() == gameWindow)
			&& !cluster::menu::isOpen() && !cluster::telemetry::paused() && cluster_core_is_enabled();

		const uint32_t dvk = g_displayVk.load(std::memory_order_relaxed);
		const bool dDown = active && dvk != 0 && (GetAsyncKeyState(static_cast<int>(dvk)) & 0x8000) != 0;
		if (dDown && !g_wasDisplayVkDown) triggerDisplay();
		g_wasDisplayVkDown = dDown;

		const uint32_t zvk = g_zoomVk.load(std::memory_order_relaxed);
		const bool zDown = active && zvk != 0 && (GetAsyncKeyState(static_cast<int>(zvk)) & 0x8000) != 0;
		if (zDown && !g_wasZoomVkDown) triggerZoom();
		g_wasZoomVkDown = zDown;
	}

	void consumeMenuMouse(LONG& dx, LONG& dy, LONG& wheel, bool& leftDown, bool& rightDown)
	{
		dx = g_mouseX.exchange(0, std::memory_order_relaxed);
		dy = g_mouseY.exchange(0, std::memory_order_relaxed);
		wheel = g_wheel.exchange(0, std::memory_order_relaxed);
		leftDown = g_mouseLeft.load(std::memory_order_relaxed);
		rightDown = g_mouseRight.load(std::memory_order_relaxed);
	}

	void resetMenuMouse()
	{
		g_mouseX.store(0, std::memory_order_relaxed);
		g_mouseY.store(0, std::memory_order_relaxed);
		g_wheel.store(0, std::memory_order_relaxed);
		g_mouseLeft.store(false, std::memory_order_relaxed);
		g_mouseRight.store(false, std::memory_order_relaxed);
	}
}
