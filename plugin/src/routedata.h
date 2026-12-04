#pragma once

#include <cstdint>
#include <vector>

namespace cluster::routedata
{
	static constexpr uint32_t kMagic = 0x4F505243; // 'OPRC'
	static constexpr uint32_t kStructVersion = 1;
	static constexpr uint32_t kMaxWaypoints = 4000;

#pragma pack(push, 1)
	struct Waypoint
	{
		float x;
		float y;
		float z;
	};

	struct RouteDataBuffer
	{
		uint32_t magic;
		uint32_t structVersion;
		uint32_t count;
		uint32_t sequence;
		uint32_t gameId;
		uint32_t hookActive;
		uint32_t hookError;
		uint32_t flags;
		uint64_t timestampMs;
		float routeDistance;
		float routeTime;
		float speedLimit;
		float _pad[4];
		Waypoint waypoints[kMaxWaypoints];
	};
#pragma pack(pop)

	bool init();
	void poll();
	void shutdown();
	void copySnapshot(std::vector<uint8_t>& out);
}
