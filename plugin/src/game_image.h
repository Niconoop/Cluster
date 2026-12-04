#pragma once

// The game's executable as mapped in its process: its code (.text), its constants (.rdata) and its
// unwind table (.pdata). Code is found by its shape (masked byte patterns), never by fixed address.
//
// Ported and adapted from WestPlay's `Image` (GPL-3.0-or-later, versions <= 2.4.1).
// Modified for Cluster by Niconoop (2026).

#include <windows.h>

#include <cstdint>
#include <cstring>
#include <optional>
#include <vector>

namespace cluster
{
	using Pattern = std::vector<int>;

	class GameImage
	{
	public:
		static std::optional<GameImage> ofGame()
		{
			const HMODULE module = GetModuleHandleW(nullptr);
			if (!module) return std::nullopt;
			return of(reinterpret_cast<uintptr_t>(module));
		}

		static std::optional<GameImage> of(uintptr_t base)
		{
			auto u16At = [base](size_t at) { uint16_t v; std::memcpy(&v, reinterpret_cast<const void*>(base + at), 2); return static_cast<size_t>(v); };
			auto u32At = [base](size_t at) { uint32_t v; std::memcpy(&v, reinterpret_cast<const void*>(base + at), 4); return static_cast<size_t>(v); };
			if (u16At(0) != IMAGE_DOS_SIGNATURE) return std::nullopt;
			const size_t header = u32At(0x3c);
			const size_t count = u16At(header + 6);
			const size_t optional = u16At(header + 20);

			GameImage image;
			image.m_base = base;
			image.m_size = u32At(header + 24 + 56);
			bool text = false, rdata = false;
			for (size_t i = 0; i < count; ++i) {
				const size_t at = header + 24 + optional + i * 40;
				const char* name = reinterpret_cast<const char*>(base + at);
				const uintptr_t start = base + u32At(at + 12);
				const size_t len = u32At(at + 8);
				if (std::memcmp(name, ".text\0", 6) == 0) { image.m_text = { start, len }; text = true; }
				else if (std::memcmp(name, ".rdata\0", 7) == 0) { image.m_rdata = { start, len }; rdata = true; }
				else if (std::memcmp(name, ".pdata\0", 7) == 0) { image.m_pdata = { start, len }; }
			}
			if (!text || !rdata) return std::nullopt;
			return image;
		}

		uintptr_t base() const { return m_base; }
		const uint8_t* code() const { return reinterpret_cast<const uint8_t*>(m_text.start); }
		size_t codeSize() const { return m_text.len; }
		uintptr_t codeStart() const { return m_text.start; }

		const uint8_t* bytesAt(uintptr_t at, size_t len) const
		{
			if (at < m_base) return nullptr;
			const size_t rva = at - m_base;
			if (rva + len > m_size || rva + len < rva) return nullptr;
			return reinterpret_cast<const uint8_t*>(at);
		}

		static bool fits(const uint8_t* code, const Pattern& pattern)
		{
			for (size_t i = 0; i < pattern.size(); ++i) {
				if (pattern[i] >= 0 && code[i] != static_cast<uint8_t>(pattern[i])) return false;
			}
			return true;
		}

		std::optional<uintptr_t> uniqueMasked(const Pattern& pattern) const
		{
			if (pattern.empty() || codeSize() < pattern.size()) return std::nullopt;
			std::optional<uintptr_t> found;
			const uint8_t* c = code();
			const int first = pattern[0];
			size_t i = 0;
			const size_t last = codeSize() - pattern.size();
			while (i <= last) {
				if (first >= 0) {
					const void* hit = std::memchr(c + i, first, last - i + 1);
					if (!hit) break;
					i = static_cast<const uint8_t*>(hit) - c;
				}
				if (fits(c + i, pattern)) {
					if (found) return std::nullopt;
					found = m_text.start + i;
				}
				++i;
			}
			return found;
		}

		std::optional<uintptr_t> leaTarget(uintptr_t at) const
		{
			if (at < m_text.start || at + 7 > m_text.start + m_text.len) return std::nullopt;
			const uint8_t* b = reinterpret_cast<const uint8_t*>(at);
			const bool ripRelative = (b[0] == 0x48 || b[0] == 0x4c) && b[1] == 0x8d && (b[2] & 0xc7) == 0x05;
			if (!ripRelative) return std::nullopt;
			int32_t disp; std::memcpy(&disp, b + 3, 4);
			return at + 7 + static_cast<intptr_t>(disp);
		}

		std::optional<uintptr_t> constant(const char* text, size_t len) const
		{
			const uint8_t* r = reinterpret_cast<const uint8_t*>(m_rdata.start);
			if (m_rdata.len < len) return std::nullopt;
			for (size_t i = 0; i + len <= m_rdata.len; ++i) {
				if (r[i] == static_cast<uint8_t>(text[0]) && std::memcmp(r + i, text, len) == 0) return m_rdata.start + i;
			}
			return std::nullopt;
		}

		std::optional<uintptr_t> uniqueLoad(uintptr_t target) const
		{
			std::optional<uintptr_t> found;
			const uint8_t* c = code();
			for (size_t i = 0; i + 7 <= codeSize(); ++i) {
				if (c[i + 1] != 0x8d) continue;
				const auto t = leaTarget(m_text.start + i);
				if (!t || *t != target) continue;
				if (found) return std::nullopt;
				found = m_text.start + i;
			}
			return found;
		}

		std::optional<uintptr_t> functionStart(uintptr_t at) const
		{
			if (!m_pdata.start || at < m_base) return std::nullopt;
			const size_t rva = at - m_base;
			auto entry = [this](size_t i, size_t field) {
				uint32_t v; std::memcpy(&v, reinterpret_cast<const void*>(m_pdata.start + i * 12 + field * 4), 4);
				return static_cast<size_t>(v);
			};
			size_t low = 0, high = m_pdata.len / 12;
			while (low < high) {
				const size_t middle = (low + high) / 2;
				if (entry(middle, 0) <= rva) low = middle + 1; else high = middle;
			}
			if (low == 0) return std::nullopt;
			size_t start = entry(low - 1, 0), unwind = entry(low - 1, 2);
			if (rva >= entry(low - 1, 1)) return std::nullopt;
			for (int guard = 0; guard < 16; ++guard) {
				const uint8_t* info = bytesAt(m_base + unwind, 4);
				if (!info) return std::nullopt;
				if (((info[0] >> 3) & 0x4) == 0) return m_base + start;
				const size_t codes = (static_cast<size_t>(info[2]) + 1) & ~static_cast<size_t>(1);
				const uint8_t* parent = bytesAt(m_base + unwind + 4 + codes * 2, 12);
				if (!parent) return std::nullopt;
				uint32_t s, u; std::memcpy(&s, parent, 4); std::memcpy(&u, parent + 8, 4);
				start = s; unwind = u;
			}
			return std::nullopt;
		}

	private:
		struct Section { uintptr_t start = 0; size_t len = 0; };
		uintptr_t m_base = 0;
		size_t m_size = 0;
		Section m_text, m_rdata, m_pdata;
	};
}
