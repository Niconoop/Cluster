#include <windows.h>
#include <shlobj.h>
#include <scs_sdk/scssdk_telemetry.h>
#include <TruckersMP/TruckersMP.hxx>

#include "cluster_core.h"
#include "input.h"
#include "logging.h"
#include "menu.h"
#include "mod_mount.h"
#include "routedata.h"
#include "screen.h"
#include "telemetry.h"
#include "telemetry_multiplexer.h"
#include "traffic.h"
#include "version.h"
#include "selfupdate.h"

#include <atomic>
#include <cstring>
#include <memory>
#include <string>
#include <thread>
#include <vector>

namespace
{
	HMODULE g_dllHandle = nullptr;
	std::atomic<bool> g_active{ false };
	std::atomic<bool> g_running{ false };
	std::thread g_pollThread;
	HANDLE g_frameEvent = nullptr;

	std::unique_ptr<TruckersMP::Session> g_tmpSession;
	std::atomic<uint64_t> g_lastTmpPoll{ 0 };

	std::string wideToUtf8(const std::wstring& w)
	{
		if (w.empty()) return {};
		const int n = WideCharToMultiByte(CP_UTF8, 0, w.c_str(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
		if (n <= 0) return {};
		std::string s(static_cast<size_t>(n), '\0');
		WideCharToMultiByte(CP_UTF8, 0, w.c_str(), static_cast<int>(w.size()), s.data(), n, nullptr, nullptr);
		return s;
	}

	std::wstring documentsDirW()
	{
		PWSTR docs = nullptr;
		if (FAILED(SHGetKnownFolderPath(FOLDERID_Documents, 0, nullptr, &docs)) || !docs) return {};
		std::wstring out(docs);
		CoTaskMemFree(docs);
		return out;
	}

	std::wstring moduleDirW(HMODULE mod)
	{
		wchar_t buf[MAX_PATH]{};
		if (!GetModuleFileNameW(mod, buf, MAX_PATH)) return {};
		std::wstring p(buf);
		const auto pos = p.find_last_of(L"\\/");
		return pos != std::wstring::npos ? p.substr(0, pos) : std::wstring();
	}

	// `<game>\bin\win_x64\eurotrucks2.exe` -> `<game>`
	std::wstring gameInstallDirW()
	{
		std::wstring dir = moduleDirW(nullptr);
		for (int up = 0; up < 2; ++up) {
			const auto pos = dir.find_last_of(L"\\/");
			if (pos == std::wstring::npos) break;
			dir = dir.substr(0, pos);
		}
		return dir;
	}

	void rustLogCallback(int32_t level, const char* msg)
	{
		if (!msg) return;
		if (level >= 2) CL_ERROR("%s", msg);
		else if (level == 1) CL_WARN("%s", msg);
		else CL_LOG("%s", msg);
	}

	void backgroundPollLoop()
	{
		for (int i = 0; i < 20 && g_running.load(); ++i) Sleep(100);

		std::vector<uint8_t> routeSnap;
		std::vector<uint8_t> trafficSnap;
		std::vector<uint8_t> semSnap;
		uint64_t lastRoute = 0;
		uint64_t lastTraffic = 0;

		while (g_running.load()) {
			const bool frameEnded = g_frameEvent && WaitForSingleObject(g_frameEvent, 50) == WAIT_OBJECT_0;
			if (!g_running.load()) break;

			const uint64_t now = GetTickCount64();
			if (now - lastRoute >= 250) {
				cluster::routedata::poll();
				lastRoute = now;
			}
			if (frameEnded ? (now - lastTraffic + 6 >= 30) : (now - lastTraffic >= 30)) {
				cluster::traffic::poll();
				lastTraffic = now;
			}

			if (const auto* scs = cluster::telemetry::map()) {
				cluster::routedata::copySnapshot(routeSnap);
				cluster::traffic::copySnapshots(trafficSnap, semSnap);
				cluster_core_push_telemetry(
					reinterpret_cast<const uint8_t*>(scs), cluster::telemetry::mapSize(),
					routeSnap.empty() ? nullptr : routeSnap.data(), routeSnap.size(),
					trafficSnap.empty() ? nullptr : trafficSnap.data(), trafficSnap.size(),
					semSnap.empty() ? nullptr : semSnap.data(), semSnap.size(),
					cluster::traffic::isTruckersMpClient() ? 1 : 0,
					cluster::traffic::isTrucklineMpClient() ? 1 : 0,
					0);
			}
			if (!g_frameEvent) Sleep(16);
		}
	}
}

BOOL WINAPI DllMain(HINSTANCE hinstDLL, DWORD fdwReason, LPVOID)
{
	if (fdwReason == DLL_PROCESS_ATTACH) {
		g_dllHandle = static_cast<HMODULE>(hinstDLL);
		DisableThreadLibraryCalls(hinstDLL);
	}
	return TRUE;
}

extern "C" __declspec(dllexport) const char* cluster_plugin_version_tag()
{
	return g_clusterVersionTag;
}

#pragma comment(linker, "/export:scs_telemetry_init=scs_telemetry_init")
SCSAPI_RESULT scs_telemetry_init(const scs_u32_t version, const scs_telemetry_init_params_t* const params)
{
	const auto* vp = reinterpret_cast<const scs_telemetry_init_params_v101_t*>(params);
	cluster::log::init(params);

	// Koexistenz-Schutz: Wenn das klassische OPCPlugin.dll gleichzeitig im plugins-Ordner liegt, bleibt Cluster
	// inaktiv, damit sich beide Plugins nicht um dieselbe 1280×760-Dashboard-Textur streiten.
	if (GetModuleHandleW(L"OPCPlugin.dll") != nullptr) {
		CL_WARN("OPCPlugin.dll ist bereits geladen - Cluster.dll bleibt inaktiv, um Konflikte zu vermeiden.");
		return SCS_RESULT_ok;
	}

	const bool isAts = vp->common.game_id && std::strcmp(vp->common.game_id, "ats") == 0;
	const std::wstring gameFolderW = isAts ? L"American Truck Simulator" : L"Euro Truck Simulator 2";
	const std::wstring docsW = documentsDirW();
	const std::wstring dataDirW = docsW.empty() ? L"" : (docsW + L"\\" + gameFolderW + L"\\Cluster");
	if (!dataDirW.empty()) {
		CreateDirectoryW(dataDirW.c_str(), nullptr);
		cluster::log::set_log_file(wideToUtf8(dataDirW + L"\\Cluster.log"));
	}

	CL_LOG("==================================================");
	CL_LOG("Cluster Standalone Offline Tacho v%s von Niconoop startet", g_clusterVersion);
	CL_LOG("SCS SDK %u.%u | Spiel: %s | Menue-Hotkey: Strg+F9",
		SCS_GET_MAJOR_VERSION(version), SCS_GET_MINOR_VERSION(version),
		vp->common.game_id ? vp->common.game_id : "unbekannt");
	CL_LOG("==================================================");

	selfupdate::begin([](const char* line) { CL_LOG("%s", line); });
	cluster::multiplexer::init(params);

	const std::string docsUtf8 = wideToUtf8(docsW);
	const std::string gameUtf8 = wideToUtf8(gameFolderW);
	const std::string pluginDirUtf8 = wideToUtf8(moduleDirW(g_dllHandle));
	const std::string gameDirUtf8 = wideToUtf8(gameInstallDirW());
	cluster::menu::setGameDir(gameDirUtf8);

	cluster_core_init(docsUtf8.c_str(), gameUtf8.c_str(), pluginDirUtf8.c_str(), &rustLogCallback);

	// Dashboard-Mod automatisch aus den lokalen Spielarchiven erstellen/pruefen und einbinden
	char modMsg[512]{};
	const int modOk = cluster_core_ensure_mod(gameDirUtf8.c_str(), 0, modMsg, sizeof(modMsg));
	if (modOk) CL_LOG("mod build: %s", modMsg);
	else CL_WARN("mod build: %s", modMsg);

	if (!dataDirW.empty()) {
		cluster::modmount::mount(dataDirW + L"\\cluster.scs");
	}

	if (!cluster::telemetry::init(vp, version)) {
		CL_ERROR("telemetry init fehlgeschlagen");
		return SCS_RESULT_generic_error;
	}
	cluster::telemetry::registerChannels(vp);

	vp->register_for_event(SCS_TELEMETRY_EVENT_frame_start,
		[](const scs_event_t, const void* const info, const scs_context_t) {
			const auto* fs = static_cast<const scs_telemetry_frame_start_t*>(info);
			cluster::telemetry::onFrameStart(fs);
			cluster::traffic::onFrameStart(fs->render_time);
			if (g_tmpSession) {
				const uint64_t now = GetTickCount64();
				if (now - g_lastTmpPoll.load() >= 50) {
					g_lastTmpPoll.store(now);
					cluster::traffic::updateFromTruckersMp(g_tmpSession.get());
				}
			}
		}, nullptr);

	vp->register_for_event(SCS_TELEMETRY_EVENT_frame_end,
		[](const scs_event_t, const void* const, const scs_context_t) {
			cluster::traffic::onFrameEnd();
			if (g_frameEvent) SetEvent(g_frameEvent);
		}, nullptr);

	vp->register_for_event(SCS_TELEMETRY_EVENT_paused,
		[](const scs_event_t, const void* const, const scs_context_t) {
			cluster::telemetry::onPaused(true);
		}, nullptr);

	vp->register_for_event(SCS_TELEMETRY_EVENT_started,
		[](const scs_event_t, const void* const, const scs_context_t) {
			cluster::telemetry::onPaused(false);
		}, nullptr);

	vp->register_for_event(SCS_TELEMETRY_EVENT_configuration,
		[](const scs_event_t, const void* const info, const scs_context_t) {
			cluster::telemetry::onConfiguration(static_cast<const scs_telemetry_configuration_t*>(info));
		}, nullptr);

	vp->register_for_event(SCS_TELEMETRY_EVENT_gameplay,
		[](const scs_event_t, const void* const info, const scs_context_t) {
			cluster::telemetry::onGameplay(static_cast<const scs_telemetry_gameplay_event_t*>(info));
		}, nullptr);

	cluster::routedata::init();
	cluster::traffic::init();

	if (cluster::screen::init()) {
		cluster::input::init();
	}

	if (!g_frameEvent) g_frameEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
	g_running.store(true);
	g_active.store(true);
	g_pollThread = std::thread(backgroundPollLoop);

	CL_LOG("Cluster v%s bereit!", g_clusterVersion);
	return SCS_RESULT_ok;
}

#pragma comment(linker, "/export:scs_telemetry_shutdown=scs_telemetry_shutdown")
SCSAPI_VOID scs_telemetry_shutdown()
{
	if (!g_active.exchange(false)) return;
	CL_LOG("Cluster wird beendet...");
	g_running.store(false);
	if (g_frameEvent) SetEvent(g_frameEvent);
	if (g_pollThread.joinable()) g_pollThread.join();
	if (g_frameEvent) {
		HANDLE ev = g_frameEvent;
		g_frameEvent = nullptr;
		CloseHandle(ev);
	}

	cluster::input::shutdown();
	cluster::screen::shutdown();
	cluster_core_shutdown();
	cluster::traffic::shutdown();
	cluster::routedata::shutdown();
	cluster::telemetry::shutdown();
	cluster::multiplexer::shutdown();
	selfupdate::end();
	CL_LOG("Cluster sauber beendet.");
}

TMP_EXPORT bool TMP_API truckersmp_init(const TruckersMP_Host* host, TruckersMP_PluginDesc* desc)
{
	using namespace TruckersMP;
	PluginInfo info;
	info.m_name = "Cluster";
	info.m_author = "Niconoop";
	info.m_version = g_clusterVersion;
	info.m_description = "Cluster by Niconoop - Standalone Offline Digital Instrument Cluster";
	FillPluginDesc(desc, info);

	if (GetModuleHandleW(L"OPCPlugin.dll") != nullptr) return false;

	g_tmpSession = Session::Create(host);
	if (!g_tmpSession) return false;

	cluster::traffic::init();
	if (g_tmpSession->Render().IsAvailable()) {
		g_tmpSession->Render().OnPreRender.Register([]() {
			if (!g_tmpSession) return;
			const uint64_t now = GetTickCount64();
			if (now - g_lastTmpPoll.load() >= 50) {
				g_lastTmpPoll.store(now);
				cluster::traffic::updateFromTruckersMp(g_tmpSession.get());
			}
		});
	}
	g_tmpSession->Network().OnDisconnected.Register([]() {
		cluster::traffic::setTruckersMpSdkActive(false);
	});
	return true;
}

TMP_EXPORT void TMP_API truckersmp_shutdown(void)
{
	cluster::traffic::setTruckersMpSdkActive(false);
	g_tmpSession.reset();
}
