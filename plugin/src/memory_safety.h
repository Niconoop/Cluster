#pragma once

#include <windows.h>
#include <cstdint>
#include <cstring>

namespace cluster::mem
{
	inline bool isCanonicalUserPtr(uintptr_t addr, size_t len = 1)
	{
		if (addr < 0x1000000ULL) return false;
		constexpr uintptr_t kMaxUserAddr = 0x00007FFFFFFEFFFFULL;
		if (addr > kMaxUserAddr) return false;
		if (len > (kMaxUserAddr - addr)) return false;
		return true;
	}

	inline bool readSafe(uintptr_t addr, void* dst, size_t len)
	{
		if (!dst || len == 0) return false;
		if (!isCanonicalUserPtr(addr, len)) return false;

		SIZE_T bytesRead = 0;
		if (!ReadProcessMemory(GetCurrentProcess(), reinterpret_cast<const void*>(addr), dst, len, &bytesRead)) {
			return false;
		}
		return (bytesRead == len);
	}

	template <typename T>
	inline bool readVal(uintptr_t addr, T& out)
	{
		return readSafe(addr, &out, sizeof(T));
	}
}
