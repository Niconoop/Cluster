#pragma once

#include <cstdint>
#include <vector>

namespace TruckersMP
{
	class Session;
}

namespace cluster::traffic
{
#pragma pack(push, 1)
	struct TrafficVehicle
	{
		uint32_t id;
		float x;
		float y;
		float z;
		float heading;
		float speed;
		float width;
		float height;
		float length;
		uint8_t isTrailer;
		uint8_t isTmp;
		uint8_t reserved[10];
	};
	static_assert(sizeof(TrafficVehicle) == 48, "TrafficVehicle must be 48 bytes");

	constexpr uint32_t MAX_TRAFFIC_VEHICLES = 1024;

	struct TrafficDataBuffer
	{
		uint32_t magic;
		uint32_t version;
		uint32_t count;
		uint32_t sequence;
		uint64_t timestamp;
		char reserved[40];
		TrafficVehicle vehicles[MAX_TRAFFIC_VEHICLES];
	};
	static_assert(sizeof(TrafficDataBuffer) == 64 + MAX_TRAFFIC_VEHICLES * sizeof(TrafficVehicle), "TrafficDataBuffer size mismatch");
#pragma pack(pop)

	bool init();
	void shutdown();
	void poll();
	void onFrameStart(uint64_t renderTimeUs);
	void onFrameEnd();

	bool isTruckersMpSdkActive();
	void setTruckersMpSdkActive(bool active);
	void updateFromTruckersMp(TruckersMP::Session* session);

	bool isTruckersMpClient();
	bool isTrucklineMpClient();
	uintptr_t getBaseCtrlAddress();

	void copySnapshots(std::vector<uint8_t>& trafficOut, std::vector<uint8_t>& semOut);
}
