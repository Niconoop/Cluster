#pragma once

#include <cstddef>
#include <cstdint>

extern "C" {

typedef void (*ClusterLogCallback)(int32_t level, const char* msg);

struct ClusterBindings
{
	uint32_t display_vk;
	uint32_t display_joy;
	uint32_t zoom_vk;
	uint32_t zoom_joy;
};

struct ClusterStatus
{
	uint8_t enabled;
	uint8_t has_map_data;
	uint8_t graph_loaded;
	uint8_t smtc_active;
	uint64_t free_ram_mb;
};

struct ClusterSettingsC
{
	uint8_t enabled;
	uint8_t design;               // 0=gt, 1=zeiger, 2=werksuhr, 3=ziffer, 4=kombi, 5=fahrerhaus
	uint8_t active_widget;        // 0=music, 1=map, 2=drive3d, 3=truck, 4=job, 5=clean
	uint8_t enabled_widgets_mask; // bit 0..5 matching active_widget
	uint8_t unit;                 // 0=auto, 1=kmh, 2=mph
	uint8_t map_source;           // 0=auto, 1=standard, 2=promods, 3=truckline, 4=truckersmp
	uint8_t show_speed_limit;
	uint8_t show_rpm_warning;
	uint8_t show_blinkers;
	uint8_t show_cruise;
	uint8_t show_nearby;
	uint8_t show_ai_traffic;
	uint8_t show_speedcams;
	uint8_t show_mirrors;
	uint8_t map_3d_enabled;
	uint8_t nav_graph_enabled;
	uint8_t accent_r;
	uint8_t accent_g;
	uint8_t accent_b;
	uint8_t show_lane_assist;     // Spurhaltewarnung (früher Füllbyte)
	float brightness;             // 40..100
	float scale;                  // 0.7..1.4
	float map_zoom;               // 8..18
	char custom_map_dir[512];
};

int32_t cluster_core_init(
	const char* documents_dir,
	const char* game_name,
	const char* plugin_dir,
	ClusterLogCallback log_cb);

void cluster_core_shutdown();

int32_t cluster_core_ensure_mod(
	const char* game_dir,
	int32_t force,
	char* msg_out,
	size_t msg_cap);

void cluster_core_push_telemetry(
	const uint8_t* scs_ptr,
	size_t scs_len,
	const uint8_t* route_ptr,
	size_t route_len,
	const uint8_t* traffic_ptr,
	size_t traffic_len,
	const uint8_t* sem_ptr,
	size_t sem_len,
	uint8_t is_tmp,
	uint8_t is_tlmp,
	uint8_t is_promods);

void cluster_core_set_dash_present(uint8_t present);

int32_t cluster_core_take_frame(
	uint64_t* last_id,
	uint8_t* dst_bgra,
	size_t dst_cap,
	uint32_t* width_out,
	uint32_t* height_out);

uint8_t cluster_core_is_enabled();
void cluster_core_cycle_widget();
void cluster_core_cycle_zoom();
void cluster_core_reset_trip();

void cluster_core_get_bindings(ClusterBindings* out);
void cluster_core_get_settings(ClusterSettingsC* out);
void cluster_core_set_settings(const ClusterSettingsC* inp);
size_t cluster_core_get_settings_json(char* dst, size_t dst_cap);
int32_t cluster_core_set_settings_json(const char* json);

void cluster_core_get_status(
	ClusterStatus* out,
	char* map_dir_out,
	size_t map_dir_cap,
	char* media_out,
	size_t media_cap);

void cluster_core_unload_map_graph();
void cluster_core_free_string(char* ptr);

} // extern "C"
