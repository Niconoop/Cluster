// Ported and adapted from WestPlay's `crates/plugin/src/mod_mount.rs` (GPL-3.0-or-later, versions <= 2.4.1).
// Modified for Cluster by Niconoop (2026).

#include "mod_mount.h"
#include "game_image.h"
#include "logging.h"

#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <sstream>
#include <string>

namespace cluster::modmount
{
	namespace
	{
		std::atomic<bool> g_mounted{ false };

		const char* kMount =
			"48 89 54 24 10 53 48 81 ec 90 01 00 00 4c 8b 0d ?? ?? ?? ?? 48 8b d9 41 80 39 00 74 ?? 48 8b 41 08 "
			"4c 8d 05 ?? ?? ?? ?? 48 8d 4c 24 50 48 89 44 24 20 33 d2 e8 ?? ?? ?? ?? 48 8b 43 10 48 8d 15 "
			"?? ?? ?? ?? 8b 0b 4c 8d 8c 24 a8 01 00 00 48 85 c0 c7 44 24 40 ff ff ff ff 4c 8d 44 24 58";
		const char* kPool =
			"48 83 ec 48 48 63 d1 48 3b 15 ?? ?? ?? ?? 73 10 48 8b 05 ?? ?? ?? ?? 48 8b 04 d0 48 83 c4 48 c3 "
			"48 8d 0d ?? ?? ?? ?? e8 ?? ?? ?? ?? 48 89 44 24 30 4c 8d 0d ?? ?? ?? ?? 48 89 54 24 28 48 8d 05 "
			"?? ?? ?? ?? ba ?? ?? 00 00 48 89 44 24 20";
		const char kIndexLog[] = "[ufs] %s pool: %Iu packs, %Iu files, %Iu dirs";
		const uint8_t kIndexReads[3][4] = { { 0xe8, 0, 0, 0 }, { 0x38, 0x01, 0, 0 }, { 0x60, 0x01, 0, 0 } };
		const char kNoIndexSign[] = "[ufs] disabling pool lookup";

		constexpr uint32_t kKindArchive = 3;
		constexpr uint32_t kPoolMod = 2;
		constexpr int32_t kPriority = 99999;

		struct Request
		{
			uint32_t kind;
			uint32_t pool;
			const char* path;
			const char* name;
			uint8_t flagA;
			int32_t priority;
			uint8_t flagB;
			uint32_t extra;
		};
		static_assert(offsetof(Request, path) == 0x08, "request layout");
		static_assert(offsetof(Request, name) == 0x10, "request layout");
		static_assert(offsetof(Request, flagA) == 0x18, "request layout");
		static_assert(offsetof(Request, priority) == 0x1C, "request layout");
		static_assert(offsetof(Request, flagB) == 0x20, "request layout");
		static_assert(offsetof(Request, extra) == 0x24, "request layout");

		using MountFn = void* (__fastcall*)(const Request*);
		using PoolFn = void* (__fastcall*)(int32_t);
		using IndexFn = void(__fastcall*)(void*);

		Pattern parse(const char* text)
		{
			Pattern out;
			std::istringstream in(text);
			std::string token;
			while (in >> token) out.push_back(token[0] == '?' ? -1 : static_cast<int>(std::stoul(token, nullptr, 16)));
			return out;
		}

		struct Found { uintptr_t mount = 0, pool = 0, index = 0; };

		bool locate(const GameImage& image, Found& found)
		{
			const auto mount = image.uniqueMasked(parse(kMount));
			if (!mount) return false;
			found.mount = *mount;
			const auto indexLog = image.constant(kIndexLog, sizeof(kIndexLog));
			if (!indexLog && !image.constant(kNoIndexSign, sizeof(kNoIndexSign) - 1)) return true;
			if (!indexLog) return false;
			const auto pool = image.uniqueMasked(parse(kPool));
			if (!pool) return false;
			const auto load = image.uniqueLoad(*indexLog);
			if (!load) return false;
			const auto index = image.functionStart(*load);
			if (!index) return false;
			const uint8_t* start = image.bytesAt(*index, 0x60);
			if (!start) return false;
			for (const auto& read : kIndexReads) {
				bool any = false;
				for (size_t i = 0; i + 4 <= 0x60 && !any; ++i) any = std::memcmp(start + i, read, 4) == 0;
				if (!any) return false;
			}
			found.pool = *pool;
			found.index = *index;
			return true;
		}

		const char* gamePath(const std::wstring& path)
		{
			const int len = WideCharToMultiByte(CP_UTF8, 0, path.c_str(), -1, nullptr, 0, nullptr, nullptr);
			if (len <= 0) return nullptr;
			char* out = new char[len];
			WideCharToMultiByte(CP_UTF8, 0, path.c_str(), -1, out, len, nullptr, nullptr);
			std::replace(out, out + len, '\\', '/');
			return out;
		}

		bool callMount(uintptr_t at, const Request* request, void** device)
		{
			__try {
				*device = reinterpret_cast<MountFn>(at)(request);
				return true;
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {
				return false;
			}
		}

		int callIndex(uintptr_t poolAt, uintptr_t indexAt)
		{
			__try {
				void* pool = reinterpret_cast<PoolFn>(poolAt)(static_cast<int32_t>(kPoolMod));
				if (!pool) return 0;
				reinterpret_cast<IndexFn>(indexAt)(pool);
				return 1;
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {
				return -1;
			}
		}
	}

	bool mount(const std::wstring& path)
	{
		if (path.empty() || GetFileAttributesW(path.c_str()) == INVALID_FILE_ATTRIBUTES) {
			CL_WARN("mod mount: %ls existiert nicht", path.c_str());
			return false;
		}

		wchar_t mutexName[96];
		swprintf_s(mutexName, L"Local\\Cluster.ModMounted.%lu", GetCurrentProcessId());
		HANDLE mutex = CreateMutexW(nullptr, FALSE, mutexName);
		if (!mutex || GetLastError() == ERROR_ALREADY_EXISTS) {
			CL_LOG("mod mount: cluster.scs bereits in diesem Spielprozess eingebunden");
			g_mounted.store(true);
			return true;
		}

		const auto image = GameImage::ofGame();
		Found found;
		if (!image || !locate(*image, found)) {
			CL_WARN("mod mount: Spiel-Mount-Signatur nicht gefunden (andere Spielversion?)");
			return false;
		}

		const char* text = gamePath(path);
		if (!text) return false;
		Request req{};
		req.kind = kKindArchive;
		req.pool = kPoolMod;
		req.path = text;
		req.name = nullptr;
		req.priority = kPriority;

		void* device = nullptr;
		if (!callMount(found.mount, &req, &device) || !device) {
			CL_ERROR("mod mount: Einbinden von %s fehlgeschlagen", text);
			return false;
		}
		CL_LOG("mod mount: %s erfolgreich eingebunden (device %p)", text, device);
		g_mounted.store(true);

		if (found.pool) {
			const int indexed = callIndex(found.pool, found.index);
			if (indexed == 1) CL_LOG("mod mount: Mod-Pool-Index neu aufgebaut");
			else CL_WARN("mod mount: Mod-Pool-Index konnte nicht neu aufgebaut werden (%d)", indexed);
		}
		return true;
	}

	bool mounted() { return g_mounted.load(); }
}
