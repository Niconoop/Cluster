#pragma once

#include <scs_sdk/scssdk.h>
#include <scs_sdk/scssdk_telemetry.h>

namespace cluster::multiplexer
{
	bool init(const scs_telemetry_init_params_t* params);
	void shutdown();
	bool ownsMinHook();
}
