#pragma once

#include <scs_sdk/scssdk_telemetry.h>
#include "scs-telemetry-common.hpp"

#include <cstddef>

namespace cluster::telemetry
{
	bool init(const scs_telemetry_init_params_v101_t* params, scs_u32_t apiVersion);
	void registerChannels(const scs_telemetry_init_params_v101_t* params);
	void onConfiguration(const scs_telemetry_configuration_t* info);
	void onGameplay(const scs_telemetry_gameplay_event_t* info);
	void onFrameStart(const scs_telemetry_frame_start_t* info);
	void onPaused(bool isPaused);
	void shutdown();

	const scsTelemetryMap_t* map();
	size_t mapSize();
	bool paused();
	unsigned int gameId();
	const char* gameFolderName();
}
