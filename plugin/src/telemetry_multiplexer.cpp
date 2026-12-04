#include "telemetry_multiplexer.h"
#include "logging.h"

#include <MinHook/MinHook.h>

#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace cluster::multiplexer
{
	namespace
	{
		std::mutex g_mutex;
		bool g_mhOwner = false;

		void* g_targetRegisterEvent = nullptr;
		void* g_targetUnregisterEvent = nullptr;
		void* g_targetRegisterChannel = nullptr;
		void* g_targetUnregisterChannel = nullptr;

		scs_telemetry_register_for_event_t g_origRegisterForEvent = nullptr;
		scs_telemetry_unregister_from_event_t g_origUnregisterFromEvent = nullptr;
		scs_telemetry_register_for_channel_t g_origRegisterForChannel = nullptr;
		scs_telemetry_unregister_from_channel_t g_origUnregisterFromChannel = nullptr;

		struct EventSubscriber
		{
			scs_telemetry_event_callback_t callback;
			scs_context_t context;
		};

		std::unordered_map<scs_event_t, std::vector<EventSubscriber>> g_eventSubscribers;
		std::unordered_set<scs_event_t> g_registeredEventsWithGame;

		static void safeInvokeEventCallback(
			scs_telemetry_event_callback_t callback,
			const scs_event_t event,
			const void* const event_info,
			const scs_context_t context)
		{
			__try {
				callback(event, event_info, context);
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {
				CL_ERROR("multiplexer: suppressed exception 0x%08X in event %u callback", GetExceptionCode(), event);
			}
		}

		SCSAPI_VOID centralEventDispatcher(const scs_event_t event, const void* const event_info, const scs_context_t)
		{
			std::vector<EventSubscriber> subscribers;
			{
				std::lock_guard<std::mutex> lock(g_mutex);
				auto it = g_eventSubscribers.find(event);
				if (it != g_eventSubscribers.end()) subscribers = it->second;
			}
			for (const auto& sub : subscribers) {
				if (sub.callback) safeInvokeEventCallback(sub.callback, event, event_info, sub.context);
			}
		}

		SCSAPI_RESULT detourRegisterForEvent(
			const scs_event_t event,
			const scs_telemetry_event_callback_t callback,
			const scs_context_t context)
		{
			if (!callback) return SCS_RESULT_invalid_parameter;

			std::lock_guard<std::mutex> lock(g_mutex);
			auto& subs = g_eventSubscribers[event];
			for (const auto& s : subs) {
				if (s.callback == callback && s.context == context) return SCS_RESULT_already_registered;
			}

			if (g_registeredEventsWithGame.find(event) == g_registeredEventsWithGame.end()) {
				if (g_origRegisterForEvent) {
					scs_result_t res = g_origRegisterForEvent(event, centralEventDispatcher, nullptr);
					if (res != SCS_RESULT_ok) return res;
				}
				g_registeredEventsWithGame.insert(event);
			}

			subs.push_back({ callback, context });
			return SCS_RESULT_ok;
		}

		SCSAPI_RESULT detourUnregisterFromEvent(const scs_event_t event)
		{
			std::lock_guard<std::mutex> lock(g_mutex);
			auto it = g_eventSubscribers.find(event);
			if (it == g_eventSubscribers.end() || it->second.empty()) return SCS_RESULT_not_found;
			return SCS_RESULT_ok;
		}

		struct ChannelKey
		{
			std::string name;
			scs_u32_t index;
			scs_value_type_t type;

			bool operator<(const ChannelKey& o) const
			{
				if (name != o.name) return name < o.name;
				if (index != o.index) return index < o.index;
				return type < o.type;
			}
		};

		struct ChannelSubscriber
		{
			scs_telemetry_channel_callback_t callback;
			scs_context_t context;
		};

		struct ChannelEntry
		{
			std::string name;
			scs_u32_t index;
			scs_value_type_t type;
			std::vector<ChannelSubscriber> subscribers;
		};

		std::map<ChannelKey, std::shared_ptr<ChannelEntry>> g_channelEntries;
		std::map<ChannelEntry*, std::shared_ptr<ChannelEntry>> g_gameEntryOwners;

		static void safeInvokeChannelCallback(
			scs_telemetry_channel_callback_t callback,
			const scs_string_t name,
			const scs_u32_t index,
			const scs_value_t* const value,
			const scs_context_t context)
		{
			__try {
				callback(name, index, value, context);
			}
			__except (EXCEPTION_EXECUTE_HANDLER) {
				CL_ERROR("multiplexer: suppressed exception 0x%08X in channel '%s'", GetExceptionCode(), name ? name : "<null>");
			}
		}

		SCSAPI_VOID centralChannelDispatcher(
			const scs_string_t name,
			const scs_u32_t index,
			const scs_value_t* const value,
			const scs_context_t context)
		{
			const auto* entry = static_cast<const ChannelEntry*>(context);
			if (!entry) return;
			std::vector<ChannelSubscriber> subs;
			{
				std::lock_guard<std::mutex> lock(g_mutex);
				subs = entry->subscribers;
			}
			for (const auto& sub : subs) {
				if (sub.callback) safeInvokeChannelCallback(sub.callback, name, index, value, sub.context);
			}
		}

		SCSAPI_RESULT detourRegisterForChannel(
			const scs_string_t name,
			const scs_u32_t index,
			const scs_value_type_t type,
			const scs_u32_t flags,
			const scs_telemetry_channel_callback_t callback,
			const scs_context_t context)
		{
			if (!name || !callback) return SCS_RESULT_invalid_parameter;

			std::lock_guard<std::mutex> lock(g_mutex);
			ChannelKey key{ std::string(name), index, type };
			auto it = g_channelEntries.find(key);
			if (it == g_channelEntries.end()) {
				auto entry = std::make_shared<ChannelEntry>();
				entry->name = key.name;
				entry->index = key.index;
				entry->type = key.type;
				entry->subscribers.push_back({ callback, context });

				ChannelEntry* rawEntry = entry.get();
				g_channelEntries[key] = entry;

				if (g_origRegisterForChannel) {
					const scs_u32_t regFlags = flags | SCS_TELEMETRY_CHANNEL_FLAG_no_value;
					scs_result_t res = g_origRegisterForChannel(name, index, type, regFlags, centralChannelDispatcher, rawEntry);
					if (res != SCS_RESULT_ok) {
						g_channelEntries.erase(key);
						return res;
					}
				}
				g_gameEntryOwners[rawEntry] = entry;
				return SCS_RESULT_ok;
			}

			ChannelEntry* entry = it->second.get();
			for (const auto& s : entry->subscribers) {
				if (s.callback == callback && s.context == context) return SCS_RESULT_already_registered;
			}
			entry->subscribers.push_back({ callback, context });
			return SCS_RESULT_ok;
		}

		SCSAPI_RESULT detourUnregisterFromChannel(
			const scs_string_t name,
			const scs_u32_t index,
			const scs_value_type_t type)
		{
			if (!name) return SCS_RESULT_invalid_parameter;
			std::shared_ptr<ChannelEntry> captured;
			ChannelEntry* rawEntry = nullptr;
			{
				std::lock_guard<std::mutex> lock(g_mutex);
				ChannelKey key{ std::string(name), index, type };
				auto it = g_channelEntries.find(key);
				if (it == g_channelEntries.end()) return SCS_RESULT_not_found;
				captured = it->second;
				rawEntry = captured.get();
				g_channelEntries.erase(it);
			}
			scs_result_t res = SCS_RESULT_ok;
			if (g_origUnregisterFromChannel) res = g_origUnregisterFromChannel(name, index, type);
			{
				std::lock_guard<std::mutex> lock(g_mutex);
				g_gameEntryOwners.erase(rawEntry);
			}
			return res;
		}
	}

	bool ownsMinHook() { return g_mhOwner; }

	bool init(const scs_telemetry_init_params_t* params)
	{
		if (!params) return false;
		const auto* p = reinterpret_cast<const scs_telemetry_init_params_v101_t*>(params);

		const MH_STATUS st = MH_Initialize();
		if (st == MH_OK) {
			g_mhOwner = true;
			CL_LOG("multiplexer: MH_Initialize OK (owner)");
		} else if (st == MH_ERROR_ALREADY_INITIALIZED) {
			g_mhOwner = false;
			CL_LOG("multiplexer: MH_Initialize shared (already initialized)");
		} else {
			CL_ERROR("multiplexer: MH_Initialize failed (%d)", st);
			return false;
		}

		auto hookFn = [](void* target, void* detour, void** orig, void*& slot) {
			if (!target) return;
			if (MH_CreateHook(target, detour, orig) == MH_OK && MH_EnableHook(target) == MH_OK) {
				slot = target;
			}
		};

		hookFn(reinterpret_cast<void*>(p->register_for_event), reinterpret_cast<void*>(&detourRegisterForEvent), reinterpret_cast<void**>(&g_origRegisterForEvent), g_targetRegisterEvent);
		hookFn(reinterpret_cast<void*>(p->unregister_from_event), reinterpret_cast<void*>(&detourUnregisterFromEvent), reinterpret_cast<void**>(&g_origUnregisterFromEvent), g_targetUnregisterEvent);
		hookFn(reinterpret_cast<void*>(p->register_for_channel), reinterpret_cast<void*>(&detourRegisterForChannel), reinterpret_cast<void**>(&g_origRegisterForChannel), g_targetRegisterChannel);
		hookFn(reinterpret_cast<void*>(p->unregister_from_channel), reinterpret_cast<void*>(&detourUnregisterFromChannel), reinterpret_cast<void**>(&g_origUnregisterFromChannel), g_targetUnregisterChannel);

		return true;
	}

	void shutdown()
	{
		for (void* t : { g_targetRegisterEvent, g_targetUnregisterEvent, g_targetRegisterChannel, g_targetUnregisterChannel }) {
			if (t) {
				MH_DisableHook(t);
				MH_RemoveHook(t);
			}
		}
		g_targetRegisterEvent = g_targetUnregisterEvent = g_targetRegisterChannel = g_targetUnregisterChannel = nullptr;

		if (g_mhOwner) {
			MH_Uninitialize();
			g_mhOwner = false;
		}

		std::lock_guard<std::mutex> lock(g_mutex);
		g_eventSubscribers.clear();
		g_registeredEventsWithGame.clear();
		g_channelEntries.clear();
		g_gameEntryOwners.clear();
	}
}
