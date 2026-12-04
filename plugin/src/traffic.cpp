#include "traffic.h"
#include "logging.h"
#include "memory_safety.h"
#include "telemetry.h"

#include <TruckersMP/TruckersMP.hxx>

#include <windows.h>
#include <psapi.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <cwctype>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

namespace cluster::traffic
{
	namespace
	{
		std::atomic<uint64_t> g_frameRenderUs{ 0 };
		std::atomic<uint64_t> g_endedRenderUs{ 0 };

		std::unique_ptr<TrafficDataBuffer> g_data;
		std::array<uint8_t, 1920> g_semData{};
		std::mutex g_mutex;

		std::atomic<bool> g_tmpSdkActive{ false };
		std::atomic<uint64_t> g_lastTmpSdkUpdate{ 0 };

		uintptr_t g_baseCtrlAddress = 0;
		uint32_t g_nonAiVehiclesOffset = 0;
		uint32_t g_nearbyKdopOffset = 0;
		uintptr_t g_trafficCtrlAddress = 0;
		uint32_t g_aiVehiclesDataOffset = 0;
		uint32_t g_aiVehiclesSizeOffset = 0;
		bool g_patternsScanned = false;
		bool g_patternsFound = false;

		constexpr int kMaxExtraArrays = 4;
		uint32_t g_extraArrayOffsets[kMaxExtraArrays] = {};
		int g_extraArrayCount = 0;
		uint64_t g_lastProbe = 0;
		constexpr float kNearbyRadius = 900.0f;

		std::atomic<bool> g_mpChecked{ false };
		std::atomic<bool> g_isTmpClient{ false };
		std::atomic<bool> g_isTlmpClient{ false };

		void detectMultiplayerModules()
		{
			if (g_mpChecked.exchange(true)) return;
			HMODULE modules[1024];
			DWORD needed = 0;
			if (!EnumProcessModules(GetCurrentProcess(), modules, sizeof(modules), &needed)) return;
			const DWORD count = std::min<DWORD>(needed / sizeof(HMODULE), 1024);
			for (DWORD i = 0; i < count; ++i) {
				wchar_t file[MAX_PATH];
				if (!GetModuleFileNameW(modules[i], file, MAX_PATH)) continue;
				std::wstring name(file);
				const auto slash = name.find_last_of(L"\\/");
				if (slash != std::wstring::npos) name = name.substr(slash + 1);
				for (wchar_t& c : name) c = static_cast<wchar_t>(towlower(c));
				if (name == L"core_ets2mp.dll" || name == L"core_atsmp.dll") g_isTmpClient.store(true);
				if (name.find(L"truckline") != std::wstring::npos) g_isTlmpClient.store(true);
			}
		}

#pragma pack(push, 1)
		struct quat_t { float w, x, y, z; };
		struct float3_t
		{
			float x, y, z;
			float3_t rotate(const quat_t& r) const
			{
				const float x2 = r.x + r.x, y2 = r.y + r.y, z2 = r.z + r.z;
				const float wx2 = r.w * x2, wy2 = r.w * y2, wz2 = r.w * z2;
				const float xx2 = r.x * x2, xy2 = r.x * y2, xz2 = r.x * z2;
				const float yy2 = r.y * y2, yz2 = r.y * z2, zz2 = r.z * z2;
				return float3_t{
					x * (1.0f - yy2 - zz2) + y * (xy2 - wz2) + z * (xz2 + wy2),
					x * (xy2 + wz2) + y * (1.0f - xx2 - zz2) + z * (yz2 - wx2),
					x * (xz2 - wy2) + y * (yz2 + wx2) + z * (1.0f - xx2 - yy2),
				};
			}
			float3_t operator+(const float3_t& b) const { return float3_t{ x + b.x, y + b.y, z + b.z }; }
		};
		struct placement_t
		{
			float3_t pos;
			int16_t cx, cz;
			quat_t rot;
			float3_t to_global_position() const { return float3_t{ static_cast<float>(cx) * 512.0f + pos.x, pos.y, static_cast<float>(cz) * 512.0f + pos.z }; }
		};
		struct aabox_t { float3_t start, end; };
		struct unit_descriptor_t { const char** p_class_name; void* constructor; void* destructor; unit_descriptor_t* parent_class; char pad[24]; };
		class unit_t
		{
		public:
			uint32_t unk, unk2;
			virtual void destructor() = 0;
			virtual void destroy() = 0;
			virtual void clone() = 0;
			virtual void vfunc_3() = 0;
			virtual void vfunc_4() = 0;
			virtual unit_descriptor_t* get_unit_descriptor() = 0;
			virtual void vfunc_6() = 0;
			virtual void vfunc_7() = 0;
			virtual void pre_save() = 0;
			virtual void post_save() = 0;
			virtual void pre_load() = 0;
			virtual void post_load() = 0;
		};
		class vehicle_shared_u : public unit_t
		{
		public:
			char pad_0010[8];
			aabox_t aabox;
			virtual void vfunc_12() = 0; virtual void vfunc_13() = 0; virtual void vfunc_14() = 0; virtual void vfunc_15() = 0;
			virtual void vfunc_16() = 0; virtual void vfunc_17() = 0; virtual void vfunc_18() = 0; virtual void vfunc_19() = 0;
			virtual void vfunc_20() = 0; virtual void vfunc_21() = 0; virtual void vfunc_22() = 0; virtual void vfunc_23() = 0;
			virtual void vfunc_24() = 0; virtual void vfunc_25() = 0; virtual void vfunc_26() = 0; virtual void vfunc_27() = 0;
			virtual void vfunc_28() = 0;
			virtual void get_interpolated_placement(placement_t*) const = 0;
			virtual void get_interpolated_rotation(quat_t*) const = 0;
			virtual void get_physics_placement(placement_t*) const = 0;
		};
		template <typename T> struct list_dyn_node_t { list_dyn_node_t<T>* next; list_dyn_node_t<T>* prev; T item; };
		template <typename T> struct list_dyn_t { void* vfptr; uint64_t size; list_dyn_node_t<T>* begin; list_dyn_node_t<T>* end; void* a1; void* a2; T empty_item; uint64_t capacity; };
		struct AiActorSlice { placement_t placement; aabox_t box; uintptr_t parent; uintptr_t child; };
		static_assert(sizeof(AiActorSlice) == 72, "AiActorSlice must be 72 bytes");
#pragma pack(pop)
		struct AiSlot16 { uintptr_t ptr; uint64_t meta; };

		std::vector<uintptr_t> g_trailerVtables, g_towingVtables, g_signalVtables;
		constexpr uint32_t kMaxSignalActors = 512;
		uintptr_t g_signalActors[kMaxSignalActors] = {};
		uint32_t g_signalActorCount = 0;

		bool contains(const std::vector<uintptr_t>& v, uintptr_t x) { return std::find(v.begin(), v.end(), x) != v.end(); }
		void learn(std::vector<uintptr_t>& v, uintptr_t x) { if (x && !contains(v, x) && v.size() < 32) v.push_back(x); }

		uintptr_t vtableOf(uintptr_t object)
		{
			uintptr_t vt = 0;
			if (!cluster::mem::readSafe(object, &vt, sizeof(vt)) || !cluster::mem::isCanonicalUserPtr(vt, 8)) return 0;
			return vt;
		}

		bool isSignalActor(uintptr_t actor, uintptr_t vt)
		{
			for (uint32_t i = 0; i < g_signalActorCount; ++i) if (g_signalActors[i] == actor) return true;
			return vt && contains(g_signalVtables, vt) && !contains(g_towingVtables, vt) && !contains(g_trailerVtables, vt);
		}

		bool truckPosition(float& x, float& z)
		{
			const auto* m = cluster::telemetry::map();
			if (!m) return false;
			const double tx = m->truck_dp.coordinateX, tz = m->truck_dp.coordinateZ;
			if (!std::isfinite(tx) || !std::isfinite(tz) || (tx == 0.0 && tz == 0.0)) return false;
			x = static_cast<float>(tx);
			z = static_cast<float>(tz);
			return true;
		}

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
			if (g_patternsScanned) return g_patternsFound;
			g_patternsScanned = true;

			uint64_t modSize = 0;
			const uintptr_t modBase = getModuleBase(modSize);
			if (!modBase) return false;

			const std::vector<std::string> basePatterns = {
				"48 8b 0d ? ? ? ? e8 ? ? ? ? c6 86 b8 02 00 00 01",
				"48 8b 0d ? ? ? ? e8 ? ? ? ? c6 86 78 02 00 00 01",
				"48 8b 15 ? ? ? ? 48 8b ? 48 8b 41 ? 48 8b 92"
			};
			uintptr_t baseHit = 0;
			for (const auto& p : basePatterns) {
				baseHit = patternScan(modBase, modSize, parsePattern(p));
				if (baseHit) break;
			}
			if (!baseHit) return false;
			int32_t baseDisp = 0;
			if (!cluster::mem::readSafe(baseHit + 3, &baseDisp, sizeof(baseDisp))) return false;
			g_baseCtrlAddress = baseHit + 7 + baseDisp;

			const uintptr_t nonAiHit = patternScan(modBase, modSize, parsePattern("f0 0f c1 42 ? 48 8d b9 ? ? ? ? 48 8b 07"));
			if (nonAiHit) {
				uint32_t off = 0;
				if (cluster::mem::readSafe(nonAiHit + 8, &off, sizeof(off))) g_nonAiVehiclesOffset = off;
			}

			const uintptr_t kdopHit = patternScan(modBase, modSize, parsePattern("4c 8d 81 ? ? ? ? 0f 29 ? ? 48 8d 91"));
			if (kdopHit) {
				uint32_t off = 0;
				if (cluster::mem::readSafe(kdopHit + 3, &off, sizeof(off))) g_nearbyKdopOffset = off;
			}
			if (g_nearbyKdopOffset == 0) g_nearbyKdopOffset = 0x650;

			const uintptr_t tcHit = patternScan(modBase, modSize, parsePattern("49 8b 8f 18 03 00 00 84 c0 74 14 48 8b d1 48 8b 0d ? ? ? ? e8"));
			if (tcHit) {
				int32_t disp = 0;
				if (cluster::mem::readSafe(tcHit + 17, &disp, sizeof(disp))) g_trafficCtrlAddress = tcHit + 21 + disp;
			}

			const uintptr_t aiHit = patternScan(modBase, modSize, parsePattern("48 8b 0b 0f 28 ce e8 ? ? ? ? 48 8b 86 ? ? 00 00 48 83 c3 10 48 c1 e0 04 48 03 86 ? ? 00 00 48 3b d8 75"));
			if (aiHit) {
				uint32_t sizeOff = 0, dataOff = 0;
				if (cluster::mem::readSafe(aiHit + 14, &sizeOff, sizeof(sizeOff)) &&
					cluster::mem::readSafe(aiHit + 29, &dataOff, sizeof(dataOff)) &&
					dataOff > 0 && sizeOff == dataOff + 8 && sizeOff < 0x10000) {
					g_aiVehiclesDataOffset = dataOff;
					g_aiVehiclesSizeOffset = sizeOff;
				}
			}
			if (g_trafficCtrlAddress != 0 && g_aiVehiclesDataOffset == 0) {
				g_aiVehiclesDataOffset = 0x0f8;
				g_aiVehiclesSizeOffset = 0x100;
			}

			CL_LOG("traffic: signatures ready (base=0x%llx, non_ai=0x%x, kdop=0x%x, tc=0x%llx, ai=0x%x)",
				static_cast<unsigned long long>(g_baseCtrlAddress), g_nonAiVehiclesOffset, g_nearbyKdopOffset,
				static_cast<unsigned long long>(g_trafficCtrlAddress), g_aiVehiclesDataOffset);
			g_patternsFound = true;
			return true;
		}

		bool looksLikeNearbyVehicle(uintptr_t actorPtr, float tx, float tz)
		{
			if (!cluster::mem::isCanonicalUserPtr(actorPtr, 0x78)) return false;
			AiActorSlice sl{};
			if (!cluster::mem::readSafe(actorPtr + 0x28, &sl, sizeof(sl))) return false;
			const float3_t gp = sl.placement.to_global_position();
			if (!std::isfinite(gp.x) || !std::isfinite(gp.z) || !std::isfinite(gp.y)) return false;
			if (std::hypot(gp.x - tx, gp.z - tz) > 1500.0f) return false;
			const float bw = sl.box.end.x - sl.box.start.x;
			const float bh = sl.box.end.y - sl.box.start.y;
			const float bl = sl.box.end.z - sl.box.start.z;
			return std::isfinite(bw) && std::isfinite(bh) && std::isfinite(bl) &&
				bw > 1.3f && bw < 3.4f && bh > 0.9f && bh < 5.5f && bl > 2.5f && bl < 26.0f;
		}

		void probeExtraArrays(uintptr_t trafficCtrlInst, float tx, float tz)
		{
			constexpr uint32_t kProbeEnd = 0x1000;
			static uint8_t ctrlBuf[kProbeEnd + 16];
			if (!cluster::mem::readSafe(trafficCtrlInst, ctrlBuf, sizeof(ctrlBuf))) return;
			int found = 0;
			uint32_t offsets[kMaxExtraArrays] = {};
			for (uint32_t off = 0; off < kProbeEnd && found < kMaxExtraArrays; off += 8) {
				if (off == g_aiVehiclesDataOffset) continue;
				uintptr_t data = 0;
				uint64_t size = 0;
				std::memcpy(&data, ctrlBuf + off, sizeof(data));
				std::memcpy(&size, ctrlBuf + off + 8, sizeof(size));
				if (size == 0 || size > 4096 || !cluster::mem::isCanonicalUserPtr(data, 16)) continue;
				constexpr uint64_t kCheck = 24;
				AiSlot16 slots[kCheck]{};
				const uint64_t n = size < kCheck ? size : kCheck;
				if (!cluster::mem::readSafe(data, slots, static_cast<size_t>(n * sizeof(AiSlot16)))) continue;
				int checked = 0, ok = 0;
				for (uint64_t i = 0; i < n; ++i) {
					if (!slots[i].ptr) continue;
					++checked;
					if (looksLikeNearbyVehicle(slots[i].ptr, tx, tz)) ++ok;
				}
				if (ok >= 2 && ok * 10 >= checked * 7) offsets[found++] = off;
			}
			for (int i = 0; i < found; ++i) g_extraArrayOffsets[i] = offsets[i];
			g_extraArrayCount = found;
		}

		struct RawSemObject {
			float x, y, z;
			int16_t cx, cz;
			float rw, rx, ry, rz;
			int32_t type;
			float time_remaining;
			int32_t state;
			int32_t id;
		};
		static_assert(sizeof(RawSemObject) == 48, "RawSemObject must be 48 bytes");

		bool safeGetPhysicsPlacement(vehicle_shared_u* veh, placement_t* out)
		{
			__try {
				veh->get_physics_placement(out);
				return true;
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {
				return false;
			}
		}

		bool safeIsTrailerActor(vehicle_shared_u* veh)
		{
			__try {
				const auto* ud = veh->get_unit_descriptor();
				if (ud && cluster::mem::isCanonicalUserPtr(reinterpret_cast<uintptr_t>(ud), sizeof(unit_descriptor_t))) {
					uintptr_t pClass = 0, namePtr = 0;
					char nameBuf[32]{};
					if (cluster::mem::readSafe(reinterpret_cast<uintptr_t>(&ud->p_class_name), &pClass, sizeof(pClass)) &&
						cluster::mem::readSafe(pClass, &namePtr, sizeof(namePtr)) &&
						cluster::mem::readSafe(namePtr, nameBuf, sizeof(nameBuf) - 1)) {
						return std::strcmp(nameBuf, "game_trailer_actor") == 0;
					}
				}
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {}
			return false;
		}

		bool pollSemaphoresRaw(uintptr_t baseCtrlInst, RawSemObject outSem[40], uintptr_t* signalActors, uint32_t& signalCount)
		{
			__try {
				const uintptr_t kdopArrayAddr = baseCtrlInst + g_nearbyKdopOffset;
				uintptr_t kdopHdr[2]{};
				if (!cluster::mem::readSafe(kdopArrayAddr + 0x08, kdopHdr, sizeof(kdopHdr)) ||
					!kdopHdr[0] || kdopHdr[1] == 0 || kdopHdr[1] > 5000) return false;

				constexpr uint64_t kMaxKdop = 512;
				const uint64_t kdopCount = (kdopHdr[1] > kMaxKdop) ? kMaxKdop : kdopHdr[1];
				static uintptr_t kdopPtrs[kMaxKdop];
				if (!cluster::mem::readSafe(kdopHdr[0], kdopPtrs, static_cast<size_t>(kdopCount * sizeof(uintptr_t)))) return false;

				uint32_t semOutCount = 0;
				signalCount = 0;

				for (uint64_t ki = 0; ki < kdopCount; ++ki) {
					const uintptr_t kdopItem = kdopPtrs[ki];
					if (!kdopItem) continue;
					uint8_t itemBuf[0x50]{};
					if (!cluster::mem::readSafe(kdopItem, itemBuf, sizeof(itemBuf))) continue;
					if (itemBuf[0x0A] != 4) continue;
					uintptr_t segment = 0;
					std::memcpy(&segment, itemBuf + 0x48, sizeof(segment));
					if (!segment) continue;
					uintptr_t semHdr[2]{};
					if (!cluster::mem::readSafe(segment + 0x0088, semHdr, sizeof(semHdr)) ||
						!semHdr[0] || semHdr[1] == 0 || semHdr[1] > 200) continue;
					const uint64_t maxSem = (semHdr[1] > 32) ? 32 : semHdr[1];
					struct SemEntry { uint32_t id; uint32_t pad; uintptr_t actor; };
					SemEntry semEntries[32]{};
					if (!cluster::mem::readSafe(semHdr[0], semEntries, static_cast<size_t>(maxSem * sizeof(SemEntry)))) continue;

					for (uint64_t si = 0; si < maxSem; ++si) {
						const uintptr_t actorPtr = semEntries[si].actor;
						if (!actorPtr) continue;
						if (signalCount < kMaxSignalActors) signalActors[signalCount++] = actorPtr;
						learn(g_signalVtables, vtableOf(actorPtr));
						if (semOutCount >= 40) continue;

						placement_t semPlc{};
						if (!cluster::mem::readSafe(actorPtr + 0x0028, &semPlc, sizeof(semPlc))) continue;
						uintptr_t ruleAndState[2]{};
						cluster::mem::readSafe(actorPtr + 0x0100, ruleAndState, sizeof(ruleAndState));
						const uintptr_t trafficRule = ruleAndState[0];
						const uint32_t actorState = static_cast<uint32_t>(ruleAndState[1] & 0xFFFFFFFF);

						int32_t semType = 2;
						float timeRem = 0.0f;
						int32_t semState = static_cast<int32_t>(actorState);
						if (trafficRule != 0) {
							semType = 1;
							uint8_t ruleBuf[0x50]{};
							if (cluster::mem::readSafe(trafficRule + 0x0070, ruleBuf, sizeof(ruleBuf))) {
								std::memcpy(&semState, ruleBuf, sizeof(semState));
								std::memcpy(&timeRem, ruleBuf + 0x48, sizeof(timeRem));
							}
						}

						RawSemObject& so = outSem[semOutCount++];
						so.x = semPlc.pos.x; so.y = semPlc.pos.y; so.z = semPlc.pos.z;
						so.cx = semPlc.cx; so.cz = semPlc.cz;
						so.rw = semPlc.rot.w; so.rx = semPlc.rot.x; so.ry = semPlc.rot.y; so.rz = semPlc.rot.z;
						so.type = semType; so.time_remaining = timeRem; so.state = semState;
						so.id = static_cast<int32_t>(semEntries[si].id);
					}
				}
				return true;
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {
				return false;
			}
		}

		void pollSemaphores(uintptr_t baseCtrlInst)
		{
			static uint64_t s_lastSemPoll = 0;
			const uint64_t nowSem = GetTickCount64();
			if (g_nearbyKdopOffset == 0 || (nowSem - s_lastSemPoll < 250)) return;
			s_lastSemPoll = nowSem;

			RawSemObject outSem[40]{};
			static uintptr_t signalActors[kMaxSignalActors];
			uint32_t signalCount = 0;
			if (!pollSemaphoresRaw(baseCtrlInst, outSem, signalActors, signalCount)) return;

			{
				std::lock_guard<std::mutex> lock(g_mutex);
				std::memcpy(g_semData.data(), outSem, sizeof(outSem));
			}
			std::memcpy(g_signalActors, signalActors, signalCount * sizeof(uintptr_t));
			g_signalActorCount = signalCount;
		}
	}

	void onFrameStart(uint64_t renderTimeUs) { g_frameRenderUs.store(renderTimeUs, std::memory_order_relaxed); }
	void onFrameEnd() { g_endedRenderUs.store(g_frameRenderUs.load(std::memory_order_relaxed), std::memory_order_relaxed); }
	uintptr_t getBaseCtrlAddress() { return g_baseCtrlAddress; }
	bool isTruckersMpClient() { detectMultiplayerModules(); return g_isTmpClient.load() || isTruckersMpSdkActive(); }
	bool isTrucklineMpClient() { detectMultiplayerModules(); return g_isTlmpClient.load(); }

	bool init()
	{
		detectMultiplayerModules();
		std::lock_guard<std::mutex> lock(g_mutex);
		if (g_data) return true;
		g_data = std::make_unique<TrafficDataBuffer>();
		std::memset(g_data.get(), 0, sizeof(TrafficDataBuffer));
		g_data->magic = 0x4F505452; // 'OPTR'
		g_data->version = 2;
		g_semData.fill(0);
		return true;
	}

	void shutdown()
	{
		g_tmpSdkActive.store(false);
		std::lock_guard<std::mutex> lock(g_mutex);
		g_data.reset();
		g_semData.fill(0);
	}

	bool isTruckersMpSdkActive()
	{
		if (!g_tmpSdkActive.load()) return false;
		return (GetTickCount64() - g_lastTmpSdkUpdate.load()) <= 3000;
	}

	void setTruckersMpSdkActive(bool active)
	{
		g_tmpSdkActive.store(active);
		if (!active) g_lastTmpSdkUpdate.store(0);
	}

	void updateFromTruckersMp(TruckersMP::Session* session)
	{
		if (!session) return;
		if (!g_data && !init()) return;
		g_tmpSdkActive.store(true);
		g_lastTmpSdkUpdate.store(GetTickCount64());
		if (!session->Player().IsAvailable()) return;
		auto optPlayers = session->Player().GetAllPlayers();
		if (!optPlayers) return;

		uint64_t localHandleVal = 0;
		int32_t localPlayerId = -1;
		if (auto optLocal = session->Player().GetLocalPlayer()) {
			localHandleVal = optLocal->RawHandle().m_value;
			if (auto optId = optLocal->GetPlayerID()) localPlayerId = *optId;
		}

		static TrafficVehicle tempVehicles[MAX_TRAFFIC_VEHICLES];
		uint32_t activeCount = 0;

		for (const auto& player : *optPlayers) {
			if (!player.IsValid()) continue;
			if (localHandleVal != 0 && player.RawHandle().m_value == localHandleVal) continue;
			if (localPlayerId != -1) {
				if (auto optId = player.GetPlayerID(); optId && *optId == localPlayerId) continue;
			}
			auto optVeh = player.GetVehicle();
			if (!optVeh || !optVeh->IsValid()) continue;
			auto optPlacement = optVeh->GetPlacement();
			if (!optPlacement) continue;
			const auto& pl = *optPlacement;
			if (std::isnan(pl.position.x) || std::isnan(pl.position.z) || std::fabs(pl.position.x) > 500000.0 || std::fabs(pl.position.z) > 500000.0) continue;

			const float siny = 2.0f * (pl.rotation.w * pl.rotation.y + pl.rotation.x * pl.rotation.z);
			const float cosy = 1.0f - 2.0f * (pl.rotation.y * pl.rotation.y + pl.rotation.z * pl.rotation.z);
			const float heading = std::atan2(siny, cosy);
			float speed = 0.0f;
			if (auto optVel = optVeh->GetLinearVelocity()) {
				speed = std::sqrt(optVel->x * optVel->x + optVel->y * optVel->y + optVel->z * optVel->z) * 3.6f;
			}
			float width = 2.6f, height = 3.8f, length = 7.0f;
			if (auto optB = optVeh->GetBoundingBox()) {
				const float w = std::fabs(optB->max.x - optB->min.x), h = std::fabs(optB->max.y - optB->min.y), l = std::fabs(optB->max.z - optB->min.z);
				if (w > 0.1f && w < 50.0f) width = w;
				if (h > 0.1f && h < 50.0f) height = h;
				if (l > 0.1f && l < 50.0f) length = l;
			}
			uint32_t id = static_cast<uint32_t>(player.RawHandle().m_value & 0xFFFFFFFF);
			if (auto optId = player.GetPlayerID()) id = static_cast<uint32_t>(*optId);

			if (activeCount < MAX_TRAFFIC_VEHICLES) {
				TrafficVehicle& tv = tempVehicles[activeCount++];
				tv = TrafficVehicle{ id, static_cast<float>(pl.position.x), static_cast<float>(pl.position.y), static_cast<float>(pl.position.z), heading, speed, width, height, length, 0, 1, {} };
			}
			if (auto optTr = optVeh->GetTrailer(); optTr && optTr->IsValid()) {
				if (auto optTrPl = optTr->GetPlacement()) {
					const auto& tp = *optTrPl;
					if (!std::isnan(tp.position.x) && !std::isnan(tp.position.z) && std::fabs(tp.position.x) <= 500000.0 && std::fabs(tp.position.z) <= 500000.0 && activeCount < MAX_TRAFFIC_VEHICLES) {
						const float tsy = 2.0f * (tp.rotation.w * tp.rotation.y + tp.rotation.x * tp.rotation.z);
						const float tcy = 1.0f - 2.0f * (tp.rotation.y * tp.rotation.y + tp.rotation.z * tp.rotation.z);
						float tw = 2.6f, th = 4.0f, tl = 13.6f;
						if (auto optB = optTr->GetBoundingBox()) {
							const float w = std::fabs(optB->max.x - optB->min.x), h = std::fabs(optB->max.y - optB->min.y), l = std::fabs(optB->max.z - optB->min.z);
							if (w > 0.1f && w < 50.0f) tw = w;
							if (h > 0.1f && h < 50.0f) th = h;
							if (l > 0.1f && l < 50.0f) tl = l;
						}
						tempVehicles[activeCount++] = TrafficVehicle{ id ^ 0x80000000u, static_cast<float>(tp.position.x), static_cast<float>(tp.position.y), static_cast<float>(tp.position.z), std::atan2(tsy, tcy), speed, tw, th, tl, 1, 1, {} };
					}
				}
			}
		}

		std::lock_guard<std::mutex> lock(g_mutex);
		if (!g_data) return;
		g_data->count = activeCount;
		if (activeCount > 0) std::memcpy(g_data->vehicles, tempVehicles, activeCount * sizeof(TrafficVehicle));
		g_data->sequence++;
		g_data->timestamp = g_frameRenderUs.load(std::memory_order_relaxed);
	}

	void poll()
	{
		if (!g_data) return;
		const uint64_t stamp = g_endedRenderUs.load(std::memory_order_relaxed);
		if (!g_patternsFound && !scanSignatures()) return;

		uintptr_t baseCtrlInst = 0;
		if (!cluster::mem::readSafe(g_baseCtrlAddress, &baseCtrlInst, sizeof(baseCtrlInst)) ||
			!cluster::mem::isCanonicalUserPtr(baseCtrlInst, 0x1000)) return;

		if (!isTruckersMpSdkActive() && (g_nonAiVehiclesOffset != 0 || (g_trafficCtrlAddress != 0 && g_aiVehiclesDataOffset != 0))) {
			uint32_t activeCount = 0;
			static TrafficVehicle tempVehicles[MAX_TRAFFIC_VEHICLES];
			float truckX = 0.0f, truckZ = 0.0f;
			const bool hasTruck = truckPosition(truckX, truckZ);

			if (g_nonAiVehiclesOffset != 0) {
				const uintptr_t listAddr = baseCtrlInst + g_nonAiVehiclesOffset;
				list_dyn_t<void*> listHeader{};
				if (cluster::mem::isCanonicalUserPtr(listAddr, sizeof(listHeader)) &&
					cluster::mem::readSafe(listAddr, &listHeader, sizeof(listHeader))) {
					uintptr_t nodePtr = reinterpret_cast<uintptr_t>(listHeader.begin);
					if (nodePtr && listHeader.size > 0 && listHeader.size <= 4000) {
						for (uint64_t i = 0; i < listHeader.size && nodePtr != 0 && activeCount < MAX_TRAFFIC_VEHICLES; ++i) {
							if (nodePtr == (listAddr + 0x10)) break;
							list_dyn_node_t<uintptr_t> node{};
							if (!cluster::mem::readSafe(nodePtr, &node, sizeof(node))) break;
							nodePtr = reinterpret_cast<uintptr_t>(node.next);
							const uintptr_t vehPtr = node.item;
							if (!vehPtr || vehPtr == reinterpret_cast<uintptr_t>(listHeader.empty_item) || !cluster::mem::isCanonicalUserPtr(vehPtr, 0x50)) continue;

							uintptr_t vtable = 0, fnPlacement = 0;
							if (!cluster::mem::readSafe(vehPtr, &vtable, sizeof(vtable)) || !cluster::mem::isCanonicalUserPtr(vtable, 32 * sizeof(void*))) continue;
							if (!cluster::mem::readSafe(vtable + 30 * sizeof(void*), &fnPlacement, sizeof(fnPlacement)) || !cluster::mem::isCanonicalUserPtr(fnPlacement)) continue;

							auto* veh = reinterpret_cast<vehicle_shared_u*>(vehPtr);
							placement_t pl{};
							if (!safeGetPhysicsPlacement(veh, &pl)) continue;

							const float3_t gp = pl.to_global_position();
							if (!std::isfinite(gp.x) || !std::isfinite(gp.z) || std::fabs(gp.x) > 500000.0f || std::fabs(gp.z) > 500000.0f) continue;

							aabox_t box{};
							if (!cluster::mem::readSafe(vehPtr + 0x18, &box, sizeof(box))) continue;
							const float w = std::fabs(box.start.x - box.end.x), h = std::fabs(box.start.y - box.end.y), l = std::fabs(box.start.z - box.end.z);
							const float3_t off{ box.start.x + w * 0.5f, box.start.y + h * 0.5f, box.start.z + l * 0.5f };
							const float3_t center = gp + off.rotate(pl.rot);
							if (hasTruck && std::hypot(center.x - truckX, center.z - truckZ) > kNearbyRadius) continue;

							const float siny = 2.0f * (pl.rot.w * pl.rot.y + pl.rot.x * pl.rot.z);
							const float cosy = 1.0f - 2.0f * (pl.rot.y * pl.rot.y + pl.rot.z * pl.rot.z);

							bool isTrailer = false;
							uintptr_t fnUnitDesc = 0;
							if (cluster::mem::readSafe(vtable + 5 * sizeof(void*), &fnUnitDesc, sizeof(fnUnitDesc)) && cluster::mem::isCanonicalUserPtr(fnUnitDesc)) {
								isTrailer = safeIsTrailerActor(veh);
							}

							tempVehicles[activeCount++] = TrafficVehicle{
								static_cast<uint32_t>(vehPtr & 0xFFFFFFFF), center.x, center.y, center.z, std::atan2(siny, cosy), 0.0f,
								(w > 0.1f && w < 50.0f) ? w : 2.6f, (h > 0.1f && h < 50.0f) ? h : 3.8f, (l > 0.1f && l < 50.0f) ? l : 7.0f,
								static_cast<uint8_t>(isTrailer ? 1 : 0), 1, {}
							};
						}
					}
				}
			}

			if (g_trafficCtrlAddress != 0 && g_aiVehiclesDataOffset != 0 && activeCount < MAX_TRAFFIC_VEHICLES) {
				uintptr_t tcInst = 0;
				if (cluster::mem::readSafe(g_trafficCtrlAddress, &tcInst, sizeof(tcInst)) && cluster::mem::isCanonicalUserPtr(tcInst, 0x1010)) {
					auto pushAiActor = [&](uintptr_t actorPtr, bool isTrailer, uintptr_t& outChild) -> bool {
						outChild = 0;
						if (activeCount >= MAX_TRAFFIC_VEHICLES || !cluster::mem::isCanonicalUserPtr(actorPtr, 0x78)) return false;
						const uint32_t actorId = static_cast<uint32_t>(actorPtr & 0xFFFFFFFF);
						for (uint32_t k = 0; k < activeCount; ++k) if (tempVehicles[k].id == actorId) return false;
						AiActorSlice sl{};
						if (!cluster::mem::readSafe(actorPtr + 0x28, &sl, sizeof(sl))) return false;
						const uintptr_t vt = vtableOf(actorPtr);
						if (isSignalActor(actorPtr, vt)) return false;
						if (isTrailer) learn(g_trailerVtables, vt);
						else if (vt && contains(g_trailerVtables, vt)) isTrailer = true;
						else if (sl.child && cluster::mem::isCanonicalUserPtr(sl.child, 0x78)) learn(g_towingVtables, vt);
						outChild = sl.child;

						const float3_t gp = sl.placement.to_global_position();
						if (!std::isfinite(gp.x) || !std::isfinite(gp.y) || !std::isfinite(gp.z) || std::fabs(gp.x) > 500000.0f || std::fabs(gp.z) > 500000.0f) return false;
						if (gp.x == 0.0f && gp.y == 0.0f && gp.z == 0.0f) return false;
						if (hasTruck && std::hypot(gp.x - truckX, gp.z - truckZ) > kNearbyRadius) return false;

						float w = isTrailer ? 2.55f : 2.0f, h = isTrailer ? 3.8f : 1.6f, l = isTrailer ? 13.6f : 4.5f;
						float3_t center = gp;
						const float bw = sl.box.end.x - sl.box.start.x, bh = sl.box.end.y - sl.box.start.y, bl = sl.box.end.z - sl.box.start.z;
						if (std::isfinite(bw) && std::isfinite(bh) && std::isfinite(bl) && bw > 0.3f && bw < 30.0f && bh > 0.3f && bh < 30.0f && bl > 0.5f && bl < 40.0f) {
							w = bw; h = bh; l = bl;
							center = gp + float3_t{ sl.box.start.x + bw * 0.5f, sl.box.start.y + bh * 0.5f, sl.box.start.z + bl * 0.5f }.rotate(sl.placement.rot);
						}
						const float siny = 2.0f * (sl.placement.rot.w * sl.placement.rot.y + sl.placement.rot.x * sl.placement.rot.z);
						const float cosy = 1.0f - 2.0f * (sl.placement.rot.y * sl.placement.rot.y + sl.placement.rot.z * sl.placement.rot.z);
						const float heading = std::atan2(siny, cosy);
						if (!std::isfinite(heading)) return false;

						tempVehicles[activeCount++] = TrafficVehicle{ actorId, center.x, center.y, center.z, heading, 0.0f, w, h, l, static_cast<uint8_t>(isTrailer ? 1 : 0), 0, {} };
						return true;
					};

					auto readArray = [&](uint32_t dataOff) {
						uintptr_t dataPtr = 0;
						uint64_t count = 0;
						if (!cluster::mem::readSafe(tcInst + dataOff, &dataPtr, sizeof(dataPtr)) ||
							!cluster::mem::readSafe(tcInst + dataOff + 8, &count, sizeof(count)) ||
							!dataPtr || count == 0 || count > 8192) return;
						constexpr uint64_t kMaxSlots = 2048, kChunk = 256;
						static AiSlot16 slotBuf[kChunk];
						const uint64_t total = count > kMaxSlots ? kMaxSlots : count;
						for (uint64_t s = 0; s < total && activeCount < MAX_TRAFFIC_VEHICLES; s += kChunk) {
							const uint64_t n = (total - s) < kChunk ? (total - s) : kChunk;
							if (!cluster::mem::readSafe(dataPtr + s * sizeof(AiSlot16), slotBuf, static_cast<size_t>(n * sizeof(AiSlot16)))) break;
							for (uint64_t i = 0; i < n && activeCount < MAX_TRAFFIC_VEHICLES; ++i) {
								const uintptr_t aiPtr = slotBuf[i].ptr;
								if (!aiPtr) continue;
								uintptr_t childPtr = 0;
								if (!pushAiActor(aiPtr, false, childPtr)) continue;
								uintptr_t cur = aiPtr;
								for (int hop = 0; hop < 3 && childPtr && childPtr != cur && activeCount < MAX_TRAFFIC_VEHICLES; ++hop) {
									uintptr_t nextChild = 0;
									if (!pushAiActor(childPtr, true, nextChild)) break;
									cur = childPtr; childPtr = nextChild;
								}
							}
						}
					};

					readArray(g_aiVehiclesDataOffset);
					for (int e = 0; e < g_extraArrayCount; ++e) readArray(g_extraArrayOffsets[e]);

					const uint64_t nowProbe = GetTickCount64();
					if (hasTruck && nowProbe - g_lastProbe >= (g_extraArrayCount > 0 ? 60000ull : 5000ull)) {
						g_lastProbe = nowProbe;
						probeExtraArrays(tcInst, truckX, truckZ);
					}
				}
			}

			{
				std::lock_guard<std::mutex> lock(g_mutex);
				if (g_data) {
					g_data->count = activeCount;
					if (activeCount > 0) std::memcpy(g_data->vehicles, tempVehicles, activeCount * sizeof(TrafficVehicle));
					g_data->sequence++;
					g_data->timestamp = stamp;
				}
			}
		}

		pollSemaphores(baseCtrlInst);
	}

	void copySnapshots(std::vector<uint8_t>& trafficOut, std::vector<uint8_t>& semOut)
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		if (g_data) {
			const size_t bytes = 64 + static_cast<size_t>(g_data->count) * sizeof(TrafficVehicle);
			trafficOut.resize(bytes);
			std::memcpy(trafficOut.data(), g_data.get(), bytes);
		} else {
			trafficOut.clear();
		}
		semOut.assign(g_semData.begin(), g_semData.end());
	}
}
