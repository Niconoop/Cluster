#include "telemetry.h"
#include "logging.h"

#include <scs_sdk/common/scssdk_telemetry_common_channels.h>
#include <scs_sdk/common/scssdk_telemetry_truck_common_channels.h>
#include <scs_sdk/common/scssdk_telemetry_trailer_common_channels.h>
#include <scs_sdk/common/scssdk_telemetry_job_common_channels.h>
#include <scs_sdk/common/scssdk_telemetry_common_configs.h>
#include <scs_sdk/common/scssdk_telemetry_common_gameplay_events.h>

#include <atomic>
#include <cstring>
#include <deque>
#include <memory>
#include <string>
#include <vector>

namespace cluster::telemetry
{
	namespace
	{
		std::unique_ptr<scsTelemetryMap_t> g_map;
		std::atomic<bool> g_paused{ true };
		unsigned int g_gameId = 0;
		scs_u32_t g_apiVersion = 0;
		std::deque<std::string> g_nameStore;

		const char* keep(const std::string& name)
		{
			g_nameStore.emplace_back(name);
			return g_nameStore.back().c_str();
		}

		SCSAPI_VOID cb_bool(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<bool*>(ctx) = v ? (v->value_bool.value != 0) : false;
		}
		SCSAPI_VOID cb_s32(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<scs_s32_t*>(ctx) = v ? v->value_s32.value : 0;
		}
		SCSAPI_VOID cb_u32(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<scs_u32_t*>(ctx) = v ? v->value_u32.value : 0;
		}
		SCSAPI_VOID cb_u64(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<scs_u64_t*>(ctx) = v ? v->value_u64.value : 0;
		}
		SCSAPI_VOID cb_s64(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<scs_s64_t*>(ctx) = v ? v->value_s64.value : 0;
		}
		SCSAPI_VOID cb_s32_to_s64(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<scs_s64_t*>(ctx) = v ? static_cast<scs_s64_t>(v->value_s32.value) : 0;
		}
		SCSAPI_VOID cb_float(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<scs_float_t*>(ctx) = v ? v->value_float.value : 0.0f;
		}
		SCSAPI_VOID cb_double(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			if (ctx) *static_cast<scs_double_t*>(ctx) = v ? v->value_double.value : 0.0;
		}
		SCSAPI_VOID cb_fvector(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			auto* arr = static_cast<scs_float_t*>(ctx);
			if (!arr) return;
			if (v) { arr[0] = v->value_fvector.x; arr[1] = v->value_fvector.y; arr[2] = v->value_fvector.z; }
			else { arr[0] = arr[1] = arr[2] = 0.0f; }
		}
		SCSAPI_VOID cb_fplacement(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			auto* arr = static_cast<scs_float_t*>(ctx);
			if (!arr) return;
			if (v) {
				arr[0] = v->value_fplacement.position.x; arr[1] = v->value_fplacement.position.y; arr[2] = v->value_fplacement.position.z;
				arr[3] = v->value_fplacement.orientation.heading; arr[4] = v->value_fplacement.orientation.pitch; arr[5] = v->value_fplacement.orientation.roll;
			} else { std::memset(arr, 0, 6 * sizeof(scs_float_t)); }
		}
		SCSAPI_VOID cb_dplacement(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			auto* arr = static_cast<scs_double_t*>(ctx);
			if (!arr) return;
			if (v) {
				arr[0] = v->value_dplacement.position.x; arr[1] = v->value_dplacement.position.y; arr[2] = v->value_dplacement.position.z;
				arr[3] = v->value_dplacement.orientation.heading; arr[4] = v->value_dplacement.orientation.pitch; arr[5] = v->value_dplacement.orientation.roll;
			} else { std::memset(arr, 0, 6 * sizeof(scs_double_t)); }
		}
		SCSAPI_VOID cb_string(const scs_string_t, const scs_u32_t, const scs_value_t* const v, const scs_context_t ctx)
		{
			auto* dst = static_cast<char(*)[stringsize]>(ctx);
			if (!dst) return;
			std::memset(*dst, 0, stringsize);
			if (v && v->value_string.value) {
				const auto len = std::strlen(v->value_string.value);
				std::memcpy(*dst, v->value_string.value, len < stringsize ? len : stringsize - 1);
			}
		}

		scs_telemetry_channel_callback_t getCallbackForType(scs_value_type_t type)
		{
			switch (type) {
			case SCS_VALUE_TYPE_bool: return cb_bool;
			case SCS_VALUE_TYPE_s32: return cb_s32;
			case SCS_VALUE_TYPE_u32: return cb_u32;
			case SCS_VALUE_TYPE_u64: return cb_u64;
			case SCS_VALUE_TYPE_s64: return cb_s64;
			case SCS_VALUE_TYPE_float: return cb_float;
			case SCS_VALUE_TYPE_double: return cb_double;
			case SCS_VALUE_TYPE_fvector: return cb_fvector;
			case SCS_VALUE_TYPE_fplacement: return cb_fplacement;
			case SCS_VALUE_TYPE_dplacement: return cb_dplacement;
			case SCS_VALUE_TYPE_string: return reinterpret_cast<scs_telemetry_channel_callback_t>(cb_string);
			default: return nullptr;
			}
		}

		struct Reg { const char* name; scs_u32_t index; scs_value_type_t type; const void* ctx; };

		void registerAll(const scs_telemetry_register_for_channel_t reg, const std::vector<Reg>& regs, const char* group)
		{
			size_t okCount = 0, failCount = 0;
			for (const auto& r : regs) {
				if (!r.ctx) continue;
				const auto cb = getCallbackForType(r.type);
				if (!cb) { ++failCount; continue; }
				const auto res = reg(r.name, r.index, r.type, SCS_TELEMETRY_CHANNEL_FLAG_no_value, cb, const_cast<void*>(r.ctx));
				if (res == SCS_RESULT_ok) ++okCount; else ++failCount;
			}
			CL_LOG("telemetry: %s channels: %zu registered, %zu skipped", group, okCount, failCount);
		}

		static_assert(sizeof(scsTelemetryMap_t) == 21600, "scsTelemetryMap_t size mismatch");

		const scs_value_t* findAttr(const scs_named_value_t* attributes, const char* name)
		{
			if (!attributes) return nullptr;
			for (const scs_named_value_t* a = attributes; a->name != nullptr; ++a) {
				if (std::strcmp(a->name, name) == 0) return &a->value;
			}
			return nullptr;
		}

		const char* asStr(const scs_value_t* v)
		{
			return (v && v->type == SCS_VALUE_TYPE_string && v->value_string.value) ? v->value_string.value : "";
		}

		void resetTruckConfig()
		{
			g_map->config_f.fuelCapacity = 0;
			g_map->config_f.fuelWarningFactor = 0;
			g_map->config_f.adblueCapacity = 0;
			g_map->config_f.adblueWarningFactor = 0;
			g_map->config_f.airPressureWarning = 0;
			g_map->config_f.airPressurEmergency = 0;
			g_map->config_f.oilPressureWarning = 0;
			g_map->config_f.waterTemperatureWarning = 0;
			g_map->config_f.batteryVoltageWarning = 0;
			g_map->config_f.engineRpmMax = 0;
			g_map->config_f.gearDifferential = 0;
			std::memset(g_map->config_s.truckBrandId, 0, stringsize);
			std::memset(g_map->config_s.truckBrand, 0, stringsize);
			std::memset(g_map->config_s.truckId, 0, stringsize);
			std::memset(g_map->config_s.truckName, 0, stringsize);
			std::memset(g_map->config_s.truckLicensePlate, 0, stringsize);
		}

		void resetJobConfig()
		{
			std::memset(g_map->config_s.cargoId, 0, stringsize);
			std::memset(g_map->config_s.cargo, 0, stringsize);
			std::memset(g_map->config_s.cityDstId, 0, stringsize);
			std::memset(g_map->config_s.cityDst, 0, stringsize);
			std::memset(g_map->config_s.compDstId, 0, stringsize);
			std::memset(g_map->config_s.compDst, 0, stringsize);
			std::memset(g_map->config_s.citySrcId, 0, stringsize);
			std::memset(g_map->config_s.citySrc, 0, stringsize);
			std::memset(g_map->config_s.compSrcId, 0, stringsize);
			std::memset(g_map->config_s.compSrc, 0, stringsize);
			std::memset(g_map->config_s.jobMarket, 0, 32);
			g_map->config_f.cargoMass = 0;
			g_map->config_ui.plannedDistanceKm = 0;
			g_map->config_ui.unitCount = 0;
			g_map->config_ull.jobIncome = 0;
			g_map->config_ui.time_abs_delivery = 0;
			g_map->config_b.isCargoLoaded = false;
			g_map->config_b.specialJob = false;
			g_map->special_b.onJob = false;
		}

		void resetTrailerConfig(int t)
		{
			auto& tr = g_map->trailer.trailer[t];
			std::memset(tr.con_s.id, 0, stringsize);
			std::memset(tr.con_s.cargoAcessoryId, 0, stringsize);
			std::memset(tr.con_s.bodyType, 0, stringsize);
			std::memset(tr.con_s.brandId, 0, stringsize);
			std::memset(tr.con_s.brand, 0, stringsize);
			std::memset(tr.con_s.name, 0, stringsize);
			std::memset(tr.con_s.chainType, 0, stringsize);
			tr.con_ui.wheelCount = 0;
		}

		void handleTruckConfig(const scs_named_value_t* a)
		{
			resetTruckConfig();
			const scs_value_t* v;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_brand_id))) std::strncpy(g_map->config_s.truckBrandId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_brand))) std::strncpy(g_map->config_s.truckBrand, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_id))) std::strncpy(g_map->config_s.truckId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_name))) std::strncpy(g_map->config_s.truckName, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_license_plate))) std::strncpy(g_map->config_s.truckLicensePlate, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_fuel_capacity))) g_map->config_f.fuelCapacity = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_fuel_warning_factor))) g_map->config_f.fuelWarningFactor = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_adblue_capacity))) g_map->config_f.adblueCapacity = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_adblue_warning_factor))) g_map->config_f.adblueWarningFactor = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_air_pressure_warning))) g_map->config_f.airPressureWarning = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_air_pressure_emergency))) g_map->config_f.airPressurEmergency = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_oil_pressure_warning))) g_map->config_f.oilPressureWarning = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_water_temperature_warning))) g_map->config_f.waterTemperatureWarning = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_battery_voltage_warning))) g_map->config_f.batteryVoltageWarning = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_rpm_limit))) g_map->config_f.engineRpmMax = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_forward_gear_count))) g_map->config_ui.gears = v->value_u32.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_reverse_gear_count))) g_map->config_ui.gears_reverse = v->value_u32.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_retarder_step_count))) g_map->config_ui.retarderStepCount = v->value_u32.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_cargo_mass))) g_map->config_f.cargoMass = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_cargo_unit_mass))) g_map->config_f.unitMass = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_cargo_unit_count))) g_map->config_ui.unitCount = v->value_u32.value;
		}

		void handleTrailerConfig(const scs_named_value_t* a, int t)
		{
			resetTrailerConfig(t);
			auto& tr = g_map->trailer.trailer[t];
			const scs_value_t* v;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_id))) std::strncpy(tr.con_s.id, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_cargo_accessory_id))) std::strncpy(tr.con_s.cargoAcessoryId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_body_type))) std::strncpy(tr.con_s.bodyType, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_brand_id))) std::strncpy(tr.con_s.brandId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_brand))) std::strncpy(tr.con_s.brand, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_name))) std::strncpy(tr.con_s.name, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_chain_type))) std::strncpy(tr.con_s.chainType, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_wheel_count))) tr.con_ui.wheelCount = v->value_u32.value;
		}

		void handleJobConfig(const scs_named_value_t* a)
		{
			resetJobConfig();
			const scs_value_t* v;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_cargo_id))) std::strncpy(g_map->config_s.cargoId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_cargo))) std::strncpy(g_map->config_s.cargo, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_cargo_mass))) g_map->config_f.cargoMass = v->value_float.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_destination_city_id))) std::strncpy(g_map->config_s.cityDstId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_destination_city))) std::strncpy(g_map->config_s.cityDst, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_destination_company_id))) std::strncpy(g_map->config_s.compDstId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_destination_company))) std::strncpy(g_map->config_s.compDst, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_source_city_id))) std::strncpy(g_map->config_s.citySrcId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_source_city))) std::strncpy(g_map->config_s.citySrc, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_source_company_id))) std::strncpy(g_map->config_s.compSrcId, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_source_company))) std::strncpy(g_map->config_s.compSrc, asStr(v), stringsize - 1);
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_income))) g_map->config_ull.jobIncome = v->value_u64.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_delivery_time))) g_map->config_ui.time_abs_delivery = v->value_u32.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_planned_distance_km))) g_map->config_ui.plannedDistanceKm = v->value_u32.value;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_is_cargo_loaded))) g_map->config_b.isCargoLoaded = v->value_bool.value != 0;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_special_job))) g_map->config_b.specialJob = v->value_bool.value != 0;
			if ((v = findAttr(a, SCS_TELEMETRY_CONFIG_ATTRIBUTE_job_market))) std::strncpy(g_map->config_s.jobMarket, asStr(v), 31);
			if (g_map->config_s.cargoId[0] != '\0' || g_map->config_s.cargo[0] != '\0') g_map->special_b.onJob = true;
		}
	}

	const scsTelemetryMap_t* map() { return g_map.get(); }
	size_t mapSize() { return sizeof(scsTelemetryMap_t); }
	bool paused() { return g_paused.load(std::memory_order_relaxed); }
	unsigned int gameId() { return g_gameId; }
	const char* gameFolderName() { return (g_gameId == ATS) ? "American Truck Simulator" : "Euro Truck Simulator 2"; }

	bool init(const scs_telemetry_init_params_v101_t* params, scs_u32_t apiVersion)
	{
		g_apiVersion = apiVersion;
		g_gameId = UnknownGame;
		if (params->common.game_id) {
			const std::string id(params->common.game_id);
			if (id == "eut2") g_gameId = ETS2;
			else if (id == "ats") g_gameId = ATS;
		}

		// Heap-only in-process buffer (zero global Shared-Memory / MMF conflicts)
		g_map = std::make_unique<scsTelemetryMap_t>();
		std::memset(g_map.get(), 0, sizeof(scsTelemetryMap_t));

		g_map->sdkActive = true;
		g_map->paused = true;
		g_map->event_seq.marker = 0xA5;
		g_map->scs_values.telemetry_plugin_revision = PLUGIN_REVID;
		g_map->scs_values.game = g_gameId;

		const scs_u32_t gv = params->common.game_version;
		g_map->scs_values.version_major = (gv >> 16) & 0xffff;
		g_map->scs_values.version_minor = gv & 0xffff;
		g_map->scs_values.telemetry_version_game_major = static_cast<scs_u32_t>(SCS_GET_MAJOR_VERSION(g_apiVersion));
		g_map->scs_values.telemetry_version_game_minor = static_cast<scs_u32_t>(SCS_GET_MINOR_VERSION(g_apiVersion));
		return true;
	}

	void registerChannels(const scs_telemetry_init_params_v101_t* params)
	{
		if (!g_map) return;
		const auto reg = params->register_for_channel;

		{
			std::vector<Reg> r = {
				{ SCS_TELEMETRY_CHANNEL_game_time, SCS_U32_NIL, SCS_VALUE_TYPE_u32, &g_map->common_ui.time_abs },
				{ SCS_TELEMETRY_CHANNEL_local_scale, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->common_f.scale },
				{ SCS_TELEMETRY_CHANNEL_next_rest_stop, SCS_U32_NIL, SCS_VALUE_TYPE_s32, &g_map->common_i.restStop },
			};
			registerAll(reg, r, "common");
			// Das Spiel liefert den Mehrspieler-Zeitversatz nur als s32 (als s64 lehnt es ab, res -5):
			// in das 64-Bit-Feld der Map umschreiben
			const auto res = reg(SCS_TELEMETRY_CHANNEL_multiplayer_time_offset, SCS_U32_NIL, SCS_VALUE_TYPE_s32,
				SCS_TELEMETRY_CHANNEL_FLAG_no_value, cb_s32_to_s64, &g_map->multiplayerTimeOffset);
			if (res != SCS_RESULT_ok) g_map->multiplayerTimeOffset = 0;
		}

		{
			std::vector<Reg> r = {
				{ SCS_TELEMETRY_TRUCK_CHANNEL_world_placement, SCS_U32_NIL, SCS_VALUE_TYPE_dplacement, &g_map->truck_dp },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_speed, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.speed },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_engine_rpm, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.engineRpm },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_engine_gear, SCS_U32_NIL, SCS_VALUE_TYPE_s32, &g_map->truck_i.gear },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_displayed_gear, SCS_U32_NIL, SCS_VALUE_TYPE_s32, &g_map->truck_i.gearDashboard },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_cruise_control, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.cruiseControlSpeed },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_retarder_level, SCS_U32_NIL, SCS_VALUE_TYPE_u32, &g_map->truck_ui.retarderBrake },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_parking_brake, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.parkBrake },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_motor_brake, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.motorBrake },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_brake_air_pressure, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.airPressure },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_brake_air_pressure_warning, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.airPressureWarning },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_brake_air_pressure_emergency, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.airPressureEmergency },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_fuel, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.fuel },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_fuel_warning, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.fuelWarning },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_fuel_average_consumption, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.fuelAvgConsumption },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_fuel_range, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.fuelRange },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_adblue, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.adblue },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_adblue_warning, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.adblueWarning },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_oil_pressure, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.oilPressure },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_oil_pressure_warning, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.oilPressureWarning },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_water_temperature, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.waterTemperature },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_water_temperature_warning, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.waterTemperatureWarning },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_battery_voltage, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.batteryVoltage },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_battery_voltage_warning, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.batteryVoltageWarning },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_electric_enabled, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.electricEnabled },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_engine_enabled, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.engineEnabled },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_lblinker, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.blinkerLeftActive },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_rblinker, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.blinkerRightActive },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_lblinker, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.blinkerLeftOn },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_rblinker, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.blinkerRightOn },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_parking, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.lightsParking },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_low_beam, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.lightsBeamLow },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_high_beam, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.lightsBeamHigh },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_beacon, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.lightsBeacon },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_brake, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.lightsBrake },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_light_reverse, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.lightsReverse },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_hazard_warning, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.lightsHazard },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_wipers, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.wipers },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_dashboard_backlight, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.lightsDashboard },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_wear_engine, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.wearEngine },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_wear_transmission, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.wearTransmission },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_wear_cabin, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.wearCabin },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_wear_chassis, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.wearChassis },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_wear_wheels, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.wearWheels },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_odometer, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.truckOdometer },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_navigation_distance, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.routeDistance },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_navigation_time, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.routeTime },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_navigation_speed_limit, SCS_U32_NIL, SCS_VALUE_TYPE_float, &g_map->truck_f.speedLimit },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_trailer_lift_axle, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.trailerLiftAxle },
				{ SCS_TELEMETRY_TRUCK_CHANNEL_trailer_lift_axle_indicator, SCS_U32_NIL, SCS_VALUE_TYPE_bool, &g_map->truck_b.trailerLiftAxleIndicator },
			};
			registerAll(reg, r, "truck");
		}

		{
			std::vector<Reg> r;
			auto& tr0 = g_map->trailer.trailer[0];
			r.push_back({ keep("trailer.0.connected"), SCS_U32_NIL, SCS_VALUE_TYPE_bool, &tr0.com_b.attached });
			r.push_back({ keep("trailer.0.world.placement"), SCS_U32_NIL, SCS_VALUE_TYPE_dplacement, &tr0.com_dp });
			r.push_back({ keep("trailer.0.cargo.damage"), SCS_U32_NIL, SCS_VALUE_TYPE_float, &tr0.com_f.cargoDamage });
			registerAll(reg, r, "trailer");
		}
	}

	void onConfiguration(const scs_telemetry_configuration_t* info)
	{
		if (!g_map || !info || !info->id) return;
		const std::string id(info->id);
		if (id == SCS_TELEMETRY_CONFIG_truck) handleTruckConfig(info->attributes);
		else if (id == SCS_TELEMETRY_CONFIG_job) handleJobConfig(info->attributes);
		else if (id == SCS_TELEMETRY_CONFIG_trailer || id == "trailer.0") handleTrailerConfig(info->attributes, 0);
	}

	void onGameplay(const scs_telemetry_gameplay_event_t* info)
	{
		if (!g_map || !info || !info->id) return;
		const std::string id(info->id);
		if (id == SCS_TELEMETRY_GAMEPLAY_EVENT_job_cancelled || id == SCS_TELEMETRY_GAMEPLAY_EVENT_job_delivered) {
			resetJobConfig();
		}
	}

	void onFrameStart(const scs_telemetry_frame_start_t* info)
	{
		if (!g_map || !info) return;
		g_map->time = info->paused_simulation_time;
		g_map->simulatedTime = info->simulation_time;
		g_map->renderTime = info->render_time;
		g_map->truck_b.cruiseControl = g_map->truck_f.cruiseControlSpeed > 0.0f;
	}

	void onPaused(bool isPaused)
	{
		g_paused.store(isPaused, std::memory_order_relaxed);
		if (g_map) g_map->paused = isPaused;
	}

	void shutdown()
	{
		if (g_map) g_map->sdkActive = false;
		g_map.reset();
		g_nameStore.clear();
	}
}
