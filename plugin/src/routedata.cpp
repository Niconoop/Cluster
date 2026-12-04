#include "routedata.h"
#include "logging.h"
#include "memory_safety.h"
#include "telemetry.h"
#include "traffic.h"

#include <windows.h>

#include <cmath>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

namespace cluster::routedata
{
	namespace
	{
		std::unique_ptr<RouteDataBuffer> g_data;
		std::mutex g_mutex;

		uint32_t g_sequence = 0;
		uintptr_t g_baseCtrlAddress = 0;
		uint32_t g_gpsManagerOffset = 0;
		bool g_patternsFound = false;

		std::vector<uint8_t> parsePattern(const std::string& s)
		{
			std::vector<uint8_t> out;
			size_t i = 0;
			while (i < s.size()) {
				while (i < s.size() && (s[i] == ' ' || s[i] == '\t')) ++i;
				if (i >= s.size()) break;
				std::string tok;
				while (i < s.size() && s[i] != ' ') tok.push_back(s[i++]);
				if (tok.empty()) continue;
				if (tok == "??" || tok == "?") out.push_back(0xFF);
				else {
					try { out.push_back(static_cast<uint8_t>(std::stoul(tok, nullptr, 16))); }
					catch (...) { out.push_back(0); }
				}
			}
			return out;
		}

		uintptr_t getModuleBase(uint64_t& size)
		{
			const HMODULE h = GetModuleHandleA(nullptr);
			if (!h) return 0;
			const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(h);
			if (dos->e_magic != IMAGE_DOS_SIGNATURE) return 0;
			const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(reinterpret_cast<const uint8_t*>(h) + dos->e_lfanew);
			if (nt->Signature != IMAGE_NT_SIGNATURE) return 0;
			size = nt->OptionalHeader.SizeOfImage;
			return reinterpret_cast<uintptr_t>(h);
		}

		uintptr_t patternScan(uintptr_t base, uint64_t size, const std::vector<uint8_t>& pat)
		{
			if (pat.empty() || size < pat.size()) return 0;
			for (uint64_t i = 0; i <= size - pat.size(); ++i) {
				bool ok = true;
				for (size_t j = 0; j < pat.size(); ++j) {
					if (pat[j] == 0xFF) continue;
					if (reinterpret_cast<const uint8_t*>(base)[i + j] != pat[j]) { ok = false; break; }
				}
				if (ok) return base + i;
			}
			return 0;
		}

		bool scanSignatures()
		{
			if (g_patternsFound) return true;
			static uint64_t s_lastAttempt = 0;
			const uint64_t now = GetTickCount64();
			if (s_lastAttempt != 0 && (now - s_lastAttempt) < 2000) return false;
			s_lastAttempt = now;

			uint64_t modSize = 0;
			const uintptr_t modBase = getModuleBase(modSize);
			if (!modBase) return false;

			uintptr_t fromTraffic = cluster::traffic::getBaseCtrlAddress();
			if (fromTraffic) {
				g_baseCtrlAddress = fromTraffic;
			} else {
				const std::vector<std::string> patterns = {
					"48 8b 0d ? ? ? ? e8 ? ? ? ? c6 86 b8 02 00 00 01",
					"48 8b 0d ? ? ? ? e8 ? ? ? ? c6 86 78 02 00 00 01",
					"48 8b 15 ? ? ? ? 48 8b ? 48 8b 41 ? 48 8b 92"
				};
				uintptr_t hit = 0;
				for (const auto& p : patterns) {
					hit = patternScan(modBase, modSize, parsePattern(p));
					if (hit) break;
				}
				if (!hit) return false;
				int32_t disp = 0;
				if (!cluster::mem::readSafe(hit + 3, &disp, sizeof(disp))) return false;
				g_baseCtrlAddress = hit + 7 + disp;
			}

			const std::vector<std::string> gpsPatterns = {
				"48 8d 88 ? ? ? ? 48 85 c9 74 ? 48 8b 01 48 8d 54",
				"48 8d 88 ? ? ? ? 48 85 c9 74"
			};
			for (const auto& gp : gpsPatterns) {
				const uintptr_t gpsHit = patternScan(modBase, modSize, parsePattern(gp));
				if (gpsHit) {
					uint32_t off = 0;
					if (cluster::mem::readSafe(gpsHit + 3, &off, sizeof(off)) && off != 0) {
						g_gpsManagerOffset = off;
						break;
					}
				}
			}
			if (g_gpsManagerOffset == 0) g_gpsManagerOffset = 0x4128;

			CL_LOG("route: signatures ready (base_ctrl=0x%llx, gps_offset=0x%x)",
				static_cast<unsigned long long>(g_baseCtrlAddress), g_gpsManagerOffset);
			g_patternsFound = true;
			return true;
		}

		void clearWaypoints(uint32_t hookActive, uint32_t hookError)
		{
			std::lock_guard<std::mutex> lock(g_mutex);
			if (!g_data) return;
			if (g_data->count > 0) {
				g_data->count = 0;
				g_data->sequence = ++g_sequence;
			}
			g_data->hookActive = hookActive;
			g_data->hookError = hookError;
		}

		void readRoute()
		{
			if (!g_patternsFound && !scanSignatures()) {
				clearWaypoints(0, 1);
				return;
			}

			uintptr_t baseCtrlInst = 0;
			if (!cluster::mem::readSafe(g_baseCtrlAddress, &baseCtrlInst, sizeof(baseCtrlInst)) ||
				!cluster::mem::isCanonicalUserPtr(baseCtrlInst, 0x1000)) {
				return;
			}

			const uintptr_t gpsMgrAddr = baseCtrlInst + g_gpsManagerOffset;
			uintptr_t routeTask = 0;
			if (!cluster::mem::readSafe(gpsMgrAddr + 0x28, &routeTask, sizeof(routeTask)) ||
				!cluster::mem::isCanonicalUserPtr(routeTask, 0x100)) {
				clearWaypoints(0, 2);
				return;
			}

			uintptr_t vtable = 0;
			if (!cluster::mem::readSafe(routeTask, &vtable, sizeof(vtable)) ||
				!cluster::mem::isCanonicalUserPtr(vtable, sizeof(void*))) {
				clearWaypoints(0, 2);
				return;
			}

			uintptr_t itemsPtr = 0;
			uint64_t itemCount = 0;
			if (!cluster::mem::readSafe(routeTask + 0x58, &itemsPtr, sizeof(itemsPtr)) ||
				!cluster::mem::readSafe(routeTask + 0x60, &itemCount, sizeof(itemCount)) ||
				!itemsPtr || !cluster::mem::isCanonicalUserPtr(itemsPtr, sizeof(void*))) {
				clearWaypoints(0, 3);
				return;
			}

			if (itemCount == 0 || itemCount > 20000) {
				clearWaypoints(1, 0);
				return;
			}

			const uint32_t maxWp = kMaxWaypoints;
			const uint32_t outTarget = static_cast<uint32_t>(itemCount <= maxWp ? itemCount : maxWp);
			const double step = (itemCount <= maxWp) ? 1.0 : (static_cast<double>(itemCount - 1) / static_cast<double>(outTarget - 1));

			static Waypoint tempWaypoints[kMaxWaypoints];
			uint32_t validCount = 0;

			for (uint32_t outIdx = 0; outIdx < outTarget && validCount < maxWp; ++outIdx) {
				const uint64_t srcIdx = (itemCount <= maxWp) ? outIdx : static_cast<uint64_t>(outIdx * step);
				const uintptr_t itemAddr = itemsPtr + static_cast<uintptr_t>(srcIdx) * 0x20;
				uintptr_t nodePtr = 0;
				if (!cluster::mem::readSafe(itemAddr, &nodePtr, sizeof(nodePtr)) ||
					!cluster::mem::isCanonicalUserPtr(nodePtr, 3 * sizeof(int32_t))) continue;

				int32_t coords[3] = { 0, 0, 0 };
				if (!cluster::mem::readSafe(nodePtr, coords, sizeof(coords))) continue;

				const float wx = static_cast<float>(coords[0]) / 256.0f;
				const float wy = static_cast<float>(coords[1]) / 256.0f;
				const float wz = static_cast<float>(coords[2]) / 256.0f;
				if (!std::isfinite(wx) || !std::isfinite(wz) || std::fabs(wx) > 250000.0f || std::fabs(wz) > 250000.0f) continue;

				tempWaypoints[validCount++] = Waypoint{ wx, wy, wz };
			}

			{
				std::lock_guard<std::mutex> lock(g_mutex);
				if (!g_data) return;
				g_data->count = validCount;
				if (validCount > 0) std::memcpy(g_data->waypoints, tempWaypoints, validCount * sizeof(Waypoint));
				g_data->sequence = ++g_sequence;
				g_data->hookActive = 1;
				g_data->hookError = 0;
			}
		}
	}

	bool init()
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		g_data = std::make_unique<RouteDataBuffer>();
		std::memset(g_data.get(), 0, sizeof(RouteDataBuffer));
		g_data->magic = kMagic;
		g_data->structVersion = kStructVersion;
		g_data->gameId = cluster::telemetry::gameId();
		g_data->flags = 1;
		return true;
	}

	void poll()
	{
		if (!g_data) return;
		if (const auto* m = cluster::telemetry::map()) {
			std::lock_guard<std::mutex> lock(g_mutex);
			if (g_data) {
				g_data->routeDistance = m->truck_f.routeDistance;
				g_data->routeTime = m->truck_f.routeTime;
				g_data->speedLimit = m->truck_f.speedLimit;
				g_data->timestampMs = GetTickCount64();
				g_data->gameId = cluster::telemetry::gameId();
			}
		}
		readRoute();
	}

	void shutdown()
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		g_data.reset();
	}

	void copySnapshot(std::vector<uint8_t>& out)
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		if (!g_data) {
			out.clear();
			return;
		}
		const size_t bytes = 68 + static_cast<size_t>(g_data->count) * sizeof(Waypoint);
		out.resize(bytes);
		std::memcpy(out.data(), g_data.get(), bytes);
	}
}
