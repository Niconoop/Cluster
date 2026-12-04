#pragma once

#include <windows.h>
#include <scs_sdk/scssdk_telemetry.h>

#include <cstdarg>
#include <cstdio>
#include <mutex>
#include <string>
#include <vector>

namespace cluster::log
{
	namespace detail
	{
		inline scs_log_t game_logger = nullptr;
		inline DWORD game_thread_id = 0;
		inline std::mutex file_mutex;
		inline std::string file_path;
	}

	inline void init(const scs_telemetry_init_params_t* const params, const std::string& logFilePath = {})
	{
		const auto* version_params = reinterpret_cast<const scs_telemetry_init_params_v101_t*>(params);
		detail::game_logger = version_params->common.log;
		detail::game_thread_id = GetCurrentThreadId();
		if (!logFilePath.empty()) {
			std::lock_guard<std::mutex> lock(detail::file_mutex);
			detail::file_path = logFilePath;
		}
	}

	inline void set_log_file(const std::string& path)
	{
		std::lock_guard<std::mutex> lock(detail::file_mutex);
		detail::file_path = path;
	}

	inline void write(scs_log_type_t type, const char* format, ...)
	{
		va_list args;
		va_start(args, format);
		va_list argsCopy;
		va_copy(argsCopy, args);

		std::vector<char> buffer(2048);
		int len = std::vsnprintf(buffer.data(), buffer.size(), format, args);
		va_end(args);
		if (len < 0) {
			va_end(argsCopy);
			return;
		}
		if (static_cast<size_t>(len) >= buffer.size()) {
			buffer.resize(static_cast<size_t>(len) + 1);
			std::vsnprintf(buffer.data(), buffer.size(), format, argsCopy);
		}
		va_end(argsCopy);

		const char* typeStr = "INFO";
		if (type == SCS_LOG_TYPE_warning) typeStr = "WARN";
		else if (type == SCS_LOG_TYPE_error) typeStr = "ERROR";

		const std::string message(buffer.data());
		const std::string gameLine = "[Cluster] [" + std::string(typeStr) + "] " + message;

		OutputDebugStringA((gameLine + "\n").c_str());

		if (detail::game_logger && GetCurrentThreadId() == detail::game_thread_id) {
			detail::game_logger(type, gameLine.c_str());
		}

		std::lock_guard<std::mutex> lock(detail::file_mutex);
		if (detail::file_path.empty()) return;

		SYSTEMTIME st{};
		GetLocalTime(&st);
		char timeBuf[64];
		std::snprintf(timeBuf, sizeof(timeBuf), "%04d-%02d-%02d %02d:%02d:%02d.%03d [TID %lu] [%s] ",
			st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds,
			GetCurrentThreadId(), typeStr);

		FILE* f = nullptr;
		if (fopen_s(&f, detail::file_path.c_str(), "a") == 0 && f) {
			std::fprintf(f, "%s%s\n", timeBuf, message.c_str());
			std::fflush(f);
			std::fclose(f);
		}
	}
}

#define CL_LOG(...)   ::cluster::log::write(SCS_LOG_TYPE_message, __VA_ARGS__)
#define CL_WARN(...)  ::cluster::log::write(SCS_LOG_TYPE_warning, __VA_ARGS__)
#define CL_ERROR(...) ::cluster::log::write(SCS_LOG_TYPE_error, __VA_ARGS__)
