#include "menu.h"
#include "cluster_core.h"
#include "input.h"
#include "logging.h"
#include "mod_mount.h"
#include "telemetry.h"
#include "version.h"
#include "selfupdate.h"

#include <windows.h>
#include <imgui.h>
#include <imgui_impl_dx11.h>

#include <algorithm>
#include <atomic>
#include <cfloat>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>

namespace cluster::menu
{
	namespace
	{
		std::atomic<bool> g_open{ false };
		std::atomic<bool> g_capture{ true };
		std::string g_gameDir;

		bool g_imgui = false;
		bool g_comboWas = false;
		bool g_escapeWas = false;
		bool g_rightWas = false;
		bool g_toGame = false;
		bool g_cursorPlaced = false;
		bool g_centered = false;
		bool g_textActive = false;
		bool g_keyWas[256] = {};
		ULONGLONG g_lastTick = 0;
		ImVec2 g_cursor{};

		ClusterSettingsC g_cfg{};
		bool g_cfgLoaded = false;
		bool g_dirty = false;
		std::string g_notice;
		bool g_noticeBad = false;
		float g_noticeUntil = 0.f;

		// ── Look: "Graphit"-Designsystem wie im OPCImmersion-Plugin ──────────────────────────────────
		constexpr ImU32 rgba(int r, int g, int b, int a = 255) { return IM_COL32(r, g, b, a); }
		ImVec4 v4(ImU32 c) { return ImGui::ColorConvertU32ToFloat4(c); }

		const ImU32 kBg = rgba(12, 12, 14, 250);
		const ImU32 kSidebar = rgba(20, 20, 23, 255);
		const ImU32 kCard = rgba(20, 20, 23, 255);
		const ImU32 kCardHover = rgba(28, 28, 32, 255);
		const ImU32 kLine = rgba(35, 35, 40, 255);
		const ImU32 kText = rgba(244, 244, 245);
		const ImU32 kMuted = rgba(161, 161, 170);
		const ImU32 kFaint = rgba(142, 142, 152);
		const ImU32 kAccent = rgba(244, 244, 245);
		const ImU32 kAccentHi = rgba(212, 212, 216);
		const ImU32 kAccentSoft = rgba(244, 244, 245, 18);
		const ImU32 kOnAccent = rgba(15, 15, 17);
		const ImU32 kSignal = rgba(245, 165, 36);
		const ImU32 kRailActive = rgba(38, 38, 43);
		const ImU32 kGreen = rgba(60, 196, 208);
		const ImU32 kRed = rgba(255, 107, 102);

		ImFont* g_body = nullptr;
		ImFont* g_small = nullptr;
		ImFont* g_head = nullptr;
		ImFont* g_title = nullptr;
		ImFont* g_iconBig = nullptr;
		bool g_haveIcons = false;

		float g_base = 1.f;
		float g_uiScaleWant = 1.f;
		float g_uiScale = 1.f;
		float g_scale = 1.f;
		float g_menuW = 1020.f;
		float g_menuH = 680.f;
		float g_appear = 0.f;
		ImGuiStyle g_style;

		enum Page { kOverview, kLook, kWidgets, kMap3d, kOffline, kInfo, kPages };
		int g_page = kOverview;

		float px(float v) { return v * g_scale; }
		bool down(int vk) { return (GetAsyncKeyState(vk) & 0x8000) != 0; }

		void setNotice(const std::string& text, bool bad = false)
		{
			g_notice = text;
			g_noticeBad = bad;
			g_noticeUntil = static_cast<float>(ImGui::GetTime()) + 5.f;
		}

		// Segoe UI mit gemergten Segoe Fluent Icons (wie im OPCImmersion-Menü)
		void loadFonts(float base)
		{
			ImGuiIO& io = ImGui::GetIO();
			char dir[MAX_PATH] = {};
			GetWindowsDirectoryA(dir, MAX_PATH);
			const std::string fonts = std::string(dir) + "\\Fonts\\";
			const auto exists = [](const std::string& f) { return GetFileAttributesA(f.c_str()) != INVALID_FILE_ATTRIBUTES; };
			static const ImWchar text[] = { 0x0020, 0x00FF, 0x2013, 0x2026, 0x2190, 0x2193, 0x2264, 0x2265, 0x25CF, 0x25CF, 0 };
			static const ImWchar icons[] = { 0xE700, 0xF8FF, 0 };
			const std::string regular = fonts + "segoeui.ttf";
			const std::string semibold = fonts + "seguisb.ttf";
			const std::string bold = fonts + "segoeuib.ttf";
			const std::string icon = fonts + "SegoeIcons.ttf";
			g_haveIcons = exists(icon);

			const auto add = [&](const std::string& file, float size, bool withIcons) -> ImFont* {
				if (!exists(file)) return nullptr;
				ImFontConfig cfg;
				cfg.OversampleH = 2;
				ImFont* f = io.Fonts->AddFontFromFileTTF(file.c_str(), size, &cfg, text);
				if (f && withIcons && g_haveIcons) {
					ImFontConfig merge;
					merge.MergeMode = true;
					merge.GlyphOffset = ImVec2(0, size * 0.12f);
					merge.GlyphMinAdvanceX = size;
					io.Fonts->AddFontFromFileTTF(icon.c_str(), size * 0.92f, &merge, icons);
				}
				return f;
			};

			g_body = add(regular, 17.f * base, true);
			g_small = add(regular, 14.5f * base, true);
			g_head = add(exists(semibold) ? semibold : regular, 18.5f * base, true);
			g_title = add(exists(bold) ? bold : regular, 24.f * base, false);
			g_iconBig = g_haveIcons ? io.Fonts->AddFontFromFileTTF(icon.c_str(), 22.f * base, nullptr, icons) : nullptr;
			if (!g_body) {
				io.Fonts->Clear();
				ImFontConfig cfg;
				cfg.SizePixels = 13.f * base;
				g_body = g_small = g_head = g_title = io.Fonts->AddFontDefault(&cfg);
				g_iconBig = nullptr;
				g_haveIcons = false;
			}
			if (!g_small) g_small = g_body;
			if (!g_head) g_head = g_body;
			if (!g_title) g_title = g_head;
			io.FontDefault = g_body;
		}

		void buildStyle()
		{
			ImGuiStyle& s = g_style;
			s = ImGuiStyle();
			s.WindowRounding = 22.f;
			s.ChildRounding = 16.f;
			s.FrameRounding = 8.f;
			s.PopupRounding = 10.f;
			s.GrabRounding = 8.f;
			s.ScrollbarRounding = 8.f;
			s.TabRounding = 8.f;
			s.WindowBorderSize = 1.f;
			s.ChildBorderSize = 1.f;
			s.PopupBorderSize = 1.f;
			s.FrameBorderSize = 0.f;
			s.WindowPadding = ImVec2(0, 0);
			s.FramePadding = ImVec2(10, 6);
			s.ItemSpacing = ImVec2(10, 10);
			s.ItemInnerSpacing = ImVec2(8, 6);
			s.ScrollbarSize = 8.f;
			s.WindowMinSize = ImVec2(200, 200);

			ImVec4* c = s.Colors;
			c[ImGuiCol_Text] = v4(kText);
			c[ImGuiCol_TextDisabled] = v4(kFaint);
			c[ImGuiCol_WindowBg] = v4(kBg);
			c[ImGuiCol_ChildBg] = ImVec4(0, 0, 0, 0);
			c[ImGuiCol_PopupBg] = v4(rgba(20, 20, 23, 252));
			c[ImGuiCol_Border] = v4(kLine);
			c[ImGuiCol_BorderShadow] = ImVec4(0, 0, 0, 0);
			c[ImGuiCol_FrameBg] = v4(rgba(28, 28, 32));
			c[ImGuiCol_FrameBgHovered] = v4(rgba(38, 38, 43));
			c[ImGuiCol_FrameBgActive] = v4(rgba(46, 46, 52));
			c[ImGuiCol_ScrollbarBg] = ImVec4(0, 0, 0, 0);
			c[ImGuiCol_ScrollbarGrab] = v4(rgba(52, 52, 59));
			c[ImGuiCol_ScrollbarGrabHovered] = v4(rgba(107, 107, 117));
			c[ImGuiCol_ScrollbarGrabActive] = v4(kAccent);
			c[ImGuiCol_CheckMark] = v4(kAccent);
			c[ImGuiCol_SliderGrab] = v4(kAccent);
			c[ImGuiCol_SliderGrabActive] = v4(kAccentHi);
			c[ImGuiCol_Button] = v4(rgba(28, 28, 32));
			c[ImGuiCol_ButtonHovered] = v4(rgba(38, 38, 43));
			c[ImGuiCol_ButtonActive] = v4(rgba(46, 46, 52));
			c[ImGuiCol_Header] = v4(kAccentSoft);
			c[ImGuiCol_HeaderHovered] = v4(rgba(244, 244, 245, 28));
			c[ImGuiCol_HeaderActive] = v4(rgba(244, 244, 245, 40));
			c[ImGuiCol_Separator] = v4(kLine);
			c[ImGuiCol_PlotLines] = v4(kAccent);
			c[ImGuiCol_PlotHistogram] = v4(kAccent);
			c[ImGuiCol_TextSelectedBg] = v4(kAccentSoft);
			c[ImGuiCol_NavCursor] = ImVec4(0, 0, 0, 0);
			c[ImGuiCol_ResizeGrip] = v4(rgba(244, 244, 245, 40));
			c[ImGuiCol_ResizeGripHovered] = v4(rgba(244, 244, 245, 120));
			c[ImGuiCol_ResizeGripActive] = v4(kAccent);
		}

		void applyScale()
		{
			const float want = std::clamp(g_uiScaleWant, 0.75f, 1.5f);
			if (!ImGui::GetIO().MouseDown[0]) g_uiScale = want;
			g_scale = g_base * g_uiScale;
			ImGuiStyle& s = ImGui::GetStyle();
			s = g_style;
			s.ScaleAllSizes(g_scale);
			s.MouseCursorScale = std::max(g_scale, 0.8f);
			ImGui::GetIO().FontGlobalScale = g_uiScale;
		}

		// ── Widgets (identisch zu OPCImmersion) ─────────────────────────────────────────────────────
		ImU32 mixColor(ImU32 a, ImU32 b, float t)
		{
			const ImVec4 x = v4(a), y = v4(b);
			return ImGui::ColorConvertFloat4ToU32(ImVec4(x.x + (y.x - x.x) * t, x.y + (y.y - x.y) * t, x.z + (y.z - x.z) * t, x.w + (y.w - x.w) * t));
		}

		float ease(ImGuiID id, float target, float speed = 14.f)
		{
			float& v = *ImGui::GetStateStorage()->GetFloatRef(id, target);
			v += (target - v) * std::min(1.f, ImGui::GetIO().DeltaTime * speed);
			return v;
		}

		void tooltip(const char* text)
		{
			if (!text || !*text) return;
			ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(px(12), px(10)));
			ImGui::BeginTooltip();
			ImGui::PushFont(g_small);
			ImGui::PushTextWrapPos(px(340));
			ImGui::TextUnformatted(text);
			ImGui::PopTextWrapPos();
			ImGui::PopFont();
			ImGui::EndTooltip();
			ImGui::PopStyleVar();
		}

		bool toggle(const char* id, bool* value)
		{
			const ImVec2 size(px(42), px(24));
			const ImVec2 p = ImGui::GetCursorScreenPos();
			ImGui::InvisibleButton(id, size);
			const bool clicked = ImGui::IsItemClicked(ImGuiMouseButton_Left);
			if (clicked) *value = !*value;
			const bool hovered = ImGui::IsItemHovered();
			const float t = ease(ImGui::GetItemID(), *value ? 1.f : 0.f);
			ImDrawList* dl = ImGui::GetWindowDrawList();
			const float r = size.y * 0.5f;
			dl->AddRectFilled(p, ImVec2(p.x + size.x, p.y + size.y), mixColor(hovered ? rgba(62, 62, 70) : rgba(52, 52, 59), kAccent, t), r);
			const float knob = r - px(3);
			const ImVec2 c(p.x + r + (size.x - 2 * r) * t, p.y + r);
			dl->AddCircleFilled(ImVec2(c.x, c.y + px(1)), knob, rgba(0, 0, 0, 60));
			dl->AddCircleFilled(c, knob, *value ? kOnAccent : rgba(161, 161, 170));
			return clicked;
		}

		bool toggleRow(const char* label, const char* help, uint8_t* flag)
		{
			ImGui::PushID(label);
			const ImVec2 start = ImGui::GetCursorScreenPos();
			const float w = ImGui::GetContentRegionAvail().x;
			ImGui::PushTextWrapPos(ImGui::GetCursorPosX() + w - px(60));
			ImGui::TextUnformatted(label);
			if (help && *help) {
				ImGui::PushFont(g_small);
				ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
				ImGui::TextWrapped("%s", help);
				ImGui::PopStyleColor();
				ImGui::PopFont();
			}
			ImGui::PopTextWrapPos();
			const float endY = ImGui::GetCursorScreenPos().y;
			ImGui::SetCursorScreenPos(ImVec2(start.x + w - px(42), start.y + px(1)));
			bool val = (*flag != 0);
			const bool c = toggle("##t", &val);
			if (c) {
				*flag = val ? 1 : 0;
				g_dirty = true;
			}
			ImGui::SetCursorScreenPos(ImVec2(start.x, std::max(endY, start.y + px(30))));
			ImGui::Dummy(ImVec2(0, 0));
			ImGui::PopID();
			return c;
		}

		bool slider(const char* label, const char* help, float* value, float lo, float hi, const char* format, float shown, float def, bool markDirty = true)
		{
			ImGui::PushID(label);
			ImDrawList* dl = ImGui::GetWindowDrawList();
			const float w = ImGui::GetContentRegionAvail().x;
			const ImVec2 top = ImGui::GetCursorScreenPos();
			const bool modified = std::fabs(*value - def) > (hi - lo) * 0.002f;
			ImGui::TextUnformatted(label);
			const bool labelHovered = ImGui::IsItemHovered();
			if (modified) {
				const ImVec2 m = ImGui::GetItemRectMax();
				dl->AddCircleFilled(ImVec2(m.x + px(8), (ImGui::GetItemRectMin().y + m.y) * 0.5f), px(3), kSignal);
			}
			char text[64];
			std::snprintf(text, sizeof(text), format, *value * shown);
			const ImVec2 tw = ImGui::CalcTextSize(text);
			dl->AddText(ImVec2(top.x + w - tw.x, top.y), modified ? kText : kMuted, text);

			const float h = px(22), r = px(8);
			ImGui::InvisibleButton("##track", ImVec2(w, h));
			const ImVec2 p = ImGui::GetItemRectMin();
			const bool hovered = ImGui::IsItemHovered(), active = ImGui::IsItemActive();
			bool c = false;
			const float x0 = p.x + r, x1 = p.x + w - r;
			if (active) {
				float v = *value;
				if (down(VK_SHIFT)) v += ImGui::GetIO().MouseDelta.x / (x1 - x0) * (hi - lo) * 0.1f;
				else v = lo + std::clamp((ImGui::GetIO().MousePos.x - x0) / (x1 - x0), 0.f, 1.f) * (hi - lo);
				v = std::clamp(v, lo, hi);
				if (v != *value) { *value = v; c = true; }
			}
			if (hovered && ImGui::IsMouseClicked(ImGuiMouseButton_Right)) { *value = def; c = true; }
			const float t = std::clamp((*value - lo) / (hi - lo), 0.f, 1.f);
			const float d = std::clamp((def - lo) / (hi - lo), 0.f, 1.f);
			const float y = p.y + h * 0.5f;
			dl->AddRectFilled(ImVec2(x0, y - px(2.5f)), ImVec2(x1, y + px(2.5f)), rgba(52, 52, 59), px(3));
			dl->AddRectFilled(ImVec2(x0, y - px(2.5f)), ImVec2(x0 + (x1 - x0) * t, y + px(2.5f)), kAccent, px(3));
			dl->AddLine(ImVec2(x0 + (x1 - x0) * d, y - px(6)), ImVec2(x0 + (x1 - x0) * d, y + px(6)), rgba(161, 161, 170, 110), px(1.5f));
			const float grow = ease(ImGui::GetItemID(), active ? 1.f : hovered ? 0.5f : 0.f, 18.f);
			const ImVec2 k(x0 + (x1 - x0) * t, y);
			if (grow > 0.01f) dl->AddCircleFilled(k, r + px(6) * grow, rgba(244, 244, 245, static_cast<int>(30 * grow)));
			dl->AddCircleFilled(k, r, rgba(255, 255, 255));
			dl->AddCircle(k, r, kOnAccent, 0, px(2.5f));
			if ((hovered || labelHovered) && !active && help) tooltip((std::string(help) + "\n\nRechtsklick: Standardwert. Shift halten: fein einstellen.").c_str());
			ImGui::Dummy(ImVec2(0, px(2)));
			ImGui::PopID();
			if (c && markDirty) g_dirty = true;
			return c;
		}

		bool segmented(const char* id, uint8_t* value, const char* const* items, int count)
		{
			ImGui::PushID(id);
			ImDrawList* dl = ImGui::GetWindowDrawList();
			const ImVec2 p = ImGui::GetCursorScreenPos();
			const float w = ImGui::GetContentRegionAvail().x, h = px(36), seg = w / count;
			dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), rgba(8, 8, 10), px(10));
			const float at = ease(ImGui::GetID("pos"), static_cast<float>(*value), 16.f);
			dl->AddRectFilled(ImVec2(p.x + px(3) + seg * at, p.y + px(3)), ImVec2(p.x + seg * (at + 1) - px(3), p.y + h - px(3)), kAccent, px(8));
			bool c = false;
			for (int i = 0; i < count; ++i) {
				ImGui::SetCursorScreenPos(ImVec2(p.x + seg * i, p.y));
				ImGui::PushID(i);
				if (ImGui::InvisibleButton("##s", ImVec2(seg, h))) { *value = static_cast<uint8_t>(i); c = true; }
				ImGui::PopID();
				const ImVec2 ts = ImGui::CalcTextSize(items[i]);
				const bool on = (*value == i);
				dl->AddText(ImVec2(p.x + seg * i + (seg - ts.x) * 0.5f, p.y + (h - ts.y) * 0.5f), on ? kOnAccent : kMuted, items[i]);
			}
			ImGui::SetCursorScreenPos(ImVec2(p.x, p.y + h + ImGui::GetStyle().ItemSpacing.y));
			ImGui::Dummy(ImVec2(0, 0));
			ImGui::PopID();
			if (c) g_dirty = true;
			return c;
		}

		bool button(const char* label, bool primary = false, float width = 0.f)
		{
			ImGui::PushStyleVar(ImGuiStyleVar_FramePadding, ImVec2(px(16), px(9)));
			ImGui::PushStyleVar(ImGuiStyleVar_FrameRounding, px(9));
			if (primary) {
				ImGui::PushStyleColor(ImGuiCol_Button, kAccent);
				ImGui::PushStyleColor(ImGuiCol_ButtonHovered, kAccentHi);
				ImGui::PushStyleColor(ImGuiCol_ButtonActive, kAccentHi);
				ImGui::PushStyleColor(ImGuiCol_Text, kOnAccent);
			}
			const bool c = ImGui::Button(label, ImVec2(width, 0));
			if (primary) ImGui::PopStyleColor(4);
			ImGui::PopStyleVar(2);
			return c;
		}

		bool beginCard(const char* id, const char* icon, const char* title, const char* help = nullptr, uint8_t* toggleFlag = nullptr)
		{
			ImGui::PushStyleColor(ImGuiCol_ChildBg, kCard);
			ImGui::PushStyleColor(ImGuiCol_Border, kLine);
			ImGui::PushStyleVar(ImGuiStyleVar_ItemSpacing, ImVec2(px(10), px(8)));
			ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(px(18), px(16)));
			ImGui::BeginChild(id, ImVec2(0, 0), ImGuiChildFlags_AutoResizeY | ImGuiChildFlags_AlwaysUseWindowPadding | ImGuiChildFlags_Borders, ImGuiWindowFlags_NoScrollbar);
			ImGui::PopStyleVar();
			const ImVec2 start = ImGui::GetCursorScreenPos();
			const float w = ImGui::GetContentRegionAvail().x;
			ImGui::PushFont(g_head);
			if (icon && g_haveIcons) {
				ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
				ImGui::TextUnformatted(icon);
				ImGui::PopStyleColor();
				ImGui::SameLine(0, px(10));
			}
			ImGui::TextUnformatted(title);
			ImGui::PopFont();
			if (help) {
				ImGui::PushFont(g_small);
				ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
				ImGui::PushTextWrapPos(ImGui::GetCursorPosX() + w - (toggleFlag ? px(60) : 0.f));
				ImGui::TextWrapped("%s", help);
				ImGui::PopTextWrapPos();
				ImGui::PopStyleColor();
				ImGui::PopFont();
			}
			if (toggleFlag) {
				const ImVec2 after = ImGui::GetCursorScreenPos();
				ImGui::SetCursorScreenPos(ImVec2(start.x + w - px(42), start.y + px(1)));
				bool v = (*toggleFlag != 0);
				if (toggle("##card", &v)) {
					*toggleFlag = v ? 1 : 0;
					g_dirty = true;
				}
				ImGui::SetCursorScreenPos(after);
				ImGui::Dummy(ImVec2(0, 0));
			}
			ImGui::Dummy(ImVec2(0, px(2)));
			return !toggleFlag || (*toggleFlag != 0);
		}

		void endCard()
		{
			ImGui::EndChild();
			ImGui::PopStyleVar();
			ImGui::PopStyleColor(2);
			ImGui::Dummy(ImVec2(0, px(4)));
		}

		void pageTitle(const char* title, const char* subtitle)
		{
			ImGui::PushFont(g_title);
			ImGui::TextUnformatted(title);
			ImGui::PopFont();
			ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
			ImGui::TextWrapped("%s", subtitle);
			ImGui::PopStyleColor();
			ImGui::Dummy(ImVec2(0, px(6)));
		}

		void chip(const char* text, ImU32 dot)
		{
			ImDrawList* dl = ImGui::GetWindowDrawList();
			ImGui::PushFont(g_small);
			const ImVec2 ts = ImGui::CalcTextSize(text);
			const ImVec2 p = ImGui::GetCursorScreenPos();
			const ImVec2 size(ts.x + px(30), ts.y + px(10));
			dl->AddRectFilled(p, ImVec2(p.x + size.x, p.y + size.y), rgba(28, 28, 32), size.y * 0.5f);
			dl->AddCircleFilled(ImVec2(p.x + px(12), p.y + size.y * 0.5f), px(4), dot);
			dl->AddText(ImVec2(p.x + px(22), p.y + px(5)), kText, text);
			ImGui::Dummy(size);
			ImGui::PopFont();
		}

		void meter(const char* label, float value, ImU32 color, const char* text)
		{
			ImDrawList* dl = ImGui::GetWindowDrawList();
			const float w = ImGui::GetContentRegionAvail().x;
			const ImVec2 p = ImGui::GetCursorScreenPos();
			ImGui::PushFont(g_small);
			ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
			ImGui::TextUnformatted(label);
			ImGui::PopStyleColor();
			const ImVec2 tw = ImGui::CalcTextSize(text);
			dl->AddText(ImVec2(p.x + w - tw.x, p.y), kText, text);
			ImGui::PopFont();
			const ImVec2 b = ImGui::GetCursorScreenPos();
			const float h = px(6), t = ease(ImGui::GetID(label), std::clamp(value, 0.f, 1.f), 12.f);
			dl->AddRectFilled(b, ImVec2(b.x + w, b.y + h), rgba(28, 28, 32), h);
			if (t > 0.005f) dl->AddRectFilled(b, ImVec2(b.x + std::max(h, w * t), b.y + h), color, h);
			ImGui::Dummy(ImVec2(w, h + px(4)));
		}

		bool beginGrid(const char* id)
		{
			ImGui::PushStyleVar(ImGuiStyleVar_CellPadding, ImVec2(px(6), 0));
			const bool open = ImGui::BeginTable(id, 2, ImGuiTableFlags_SizingStretchSame | ImGuiTableFlags_NoPadOuterX);
			ImGui::PopStyleVar();
			return open;
		}

		bool iconButton(const char* id, const char* icon, const char* fallback, float size)
		{
			const ImVec2 p = ImGui::GetCursorScreenPos();
			const bool c = ImGui::InvisibleButton(id, ImVec2(size, size));
			ImDrawList* dl = ImGui::GetWindowDrawList();
			if (ImGui::IsItemHovered()) dl->AddRectFilled(p, ImVec2(p.x + size, p.y + size), ImGui::IsItemActive() ? rgba(255, 107, 102, 200) : rgba(52, 52, 59), px(8));
			const char* glyph = g_haveIcons ? icon : fallback;
			const ImVec2 ts = ImGui::CalcTextSize(glyph);
			dl->AddText(ImVec2(p.x + (size - ts.x) * 0.5f, p.y + (size - ts.y) * 0.5f), kText, glyph);
			return c;
		}

		// ── Tastatureingabe (identisch zu OPCImmersion, inkl. deutschem AltGr) ──────────────────────
		void feedKeyboard(ImGuiIO& io)
		{
			const bool active = g_textActive;
			const bool ctrl = down(VK_CONTROL), alt = down(VK_MENU), shift = down(VK_SHIFT);
			static const struct { int vk; ImGuiKey key; } kKeys[] = {
				{ VK_BACK, ImGuiKey_Backspace }, { VK_DELETE, ImGuiKey_Delete },
				{ VK_LEFT, ImGuiKey_LeftArrow }, { VK_RIGHT, ImGuiKey_RightArrow },
				{ VK_HOME, ImGuiKey_Home }, { VK_END, ImGuiKey_End },
				{ VK_RETURN, ImGuiKey_Enter }, { VK_ESCAPE, ImGuiKey_Escape },
			};
			for (const auto& k : kKeys) io.AddKeyEvent(k.key, active && down(k.vk));
			io.AddKeyEvent(ImGuiMod_Ctrl, active && ctrl && !alt);
			io.AddKeyEvent(ImGuiMod_Shift, active && shift);
			io.AddKeyEvent(ImGuiKey_A, active && ctrl && !alt && down('A'));
			io.AddKeyEvent(ImGuiKey_C, active && ctrl && !alt && down('C'));
			io.AddKeyEvent(ImGuiKey_V, active && ctrl && !alt && down('V'));
			io.AddKeyEvent(ImGuiKey_X, active && ctrl && !alt && down('X'));

			BYTE state[256] = {};
			if (shift) state[VK_SHIFT] = state[VK_LSHIFT] = 0x80;
			if (ctrl) state[VK_CONTROL] = 0x80;
			if (alt) state[VK_MENU] = 0x80;
			if (ctrl && alt) state[VK_LCONTROL] = state[VK_RMENU] = 0x80;
			if (GetKeyState(VK_CAPITAL) & 1) state[VK_CAPITAL] = 0x01;
			const HKL layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), nullptr));
			for (int vk = 0x20; vk < 0xFF; ++vk) {
				if ((vk >= VK_LSHIFT && vk <= VK_RMENU) || vk == VK_LWIN || vk == VK_RWIN ||
					(vk >= VK_PRIOR && vk <= VK_HELP) || (vk >= VK_F1 && vk <= VK_F24)) continue;
				const bool d = down(vk);
				if (d && !g_keyWas[vk] && active && !(ctrl && !alt)) {
					wchar_t text[4] = {};
					const int n = ToUnicodeEx(static_cast<UINT>(vk), MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, layout), state, text, 4, 0x4, layout);
					for (int i = 0; i < n; ++i) if (text[i] >= 32) io.AddInputCharacterUTF16(text[i]);
				}
				g_keyWas[vk] = d;
			}
		}

		// ── Daten & Labels ──────────────────────────────────────────────────────────────────────────
		struct ChoiceInfo { const char* icon; const char* name; const char* desc; };
		static constexpr ChoiceInfo kDesigns[6] = {
			{ "\xEE\xB1\x8A", "GT Linie",   "Sportliche digitale Linien-Anzeige mit breiter Mitte." },
			{ "\xEE\xA7\xA9", "Zeiger",     "Klassische Rundinstrumente mit klaren Zeigern." },
			{ "\xEE\xA0\x84", "Werksuhr",   "Authentischer Scania-/Werksuhr-Look im Cockpit." },
			{ "\xEE\x9F\xB6", "Ziffer",     "Große, kontrastreiche Digitalziffern für schnelle Sicht." },
			{ "\xEE\xA0\x8F", "Kombi",      "Ausgewogene Mischung aus Skala und Digitalwerten." },
			{ "\xEE\xA0\x85", "Fahrerhaus", "Aufgeräumtes, ruhiges Design für lange Touren." },
		};
		static constexpr ChoiceInfo kWidgetChoices[6] = {
			{ "\xEE\xA1\xB1", "Musik",      "Lokale Windows-SMTC-Wiedergabe mit Cover & Fortschritt." },
			{ "\xEE\xA1\xA6", "2D-Karte",   "Offline-Vektorkarte mit Route, Blitzern & Spielern." },
			{ "\xEE\x9F\xA7", "3D-Ansicht", "3D-Fahrspuransicht mit Fahrzeugen & Außenspiegeln." },
			{ "\xEE\xA0\x84", "LKW-Daten",  "Tank, Reichweite, Verbrauch, Druck & Verschleiß." },
			{ "\xEE\xA0\x86", "Auftrag",    "Fracht, Zielort, Reststrecke und Ankunftszeit." },
			{ "\xEE\x9C\x93", "Leer",       "Schlichte Mitte ohne ablenkendes Zusatz-Widget." },
		};

		void saveCfg()
		{
			cluster_core_set_settings(&g_cfg);
			g_dirty = false;
		}

		void setOpen(bool open)
		{
			if (!open && g_dirty) saveCfg();
			if (open) {
				cluster_core_get_settings(&g_cfg);
				g_cfgLoaded = true;
				g_dirty = false;
			}
			g_open.store(open, std::memory_order_relaxed);
			g_capture.store(true, std::memory_order_relaxed);
			g_cursorPlaced = false;
			g_appear = 0.f;
			g_toGame = false;
			g_textActive = false;
			cluster::input::resetMenuMouse();
		}

		// ── Seiten ──────────────────────────────────────────────────────────────────────────────────
		void pageOverview(const ClusterStatus& st, const char* media)
		{
			pageTitle("Übersicht", "Wähle das Tacho-Design für dein Kombiinstrument und sieh den Live-Status auf einen Blick.");

			ImGui::PushFont(g_head);
			ImGui::TextUnformatted("Tacho-Design");
			ImGui::PopFont();
			if (ImGui::BeginTable("designs", 2, ImGuiTableFlags_SizingStretchSame)) {
				for (int i = 0; i < 6; ++i) {
					ImGui::TableNextColumn();
					ImGui::PushID(i);
					const float w = ImGui::GetContentRegionAvail().x, h = px(88);
					const ImVec2 p = ImGui::GetCursorScreenPos();
					if (ImGui::InvisibleButton("##design", ImVec2(w, h))) {
						g_cfg.design = static_cast<uint8_t>(i);
						g_dirty = true;
					}
					const bool hovered = ImGui::IsItemHovered();
					const bool on = (g_cfg.design == i);
					ImDrawList* dl = ImGui::GetWindowDrawList();
					const float hi = ease(ImGui::GetItemID(), on ? 1.f : hovered ? 0.4f : 0.f);
					dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), mixColor(kCard, kCardHover, hi), px(12));
					dl->AddRect(p, ImVec2(p.x + w, p.y + h), on ? kAccent : mixColor(kLine, rgba(107, 107, 117), hi), px(12), 0, on ? px(2) : px(1));

					const float iconBox = px(38);
					const ImVec2 ip(p.x + px(14), p.y + px(14));
					dl->AddRectFilled(ip, ImVec2(ip.x + iconBox, ip.y + iconBox), on ? kAccent : rgba(28, 28, 32), px(10));
					if (g_iconBig && g_haveIcons) {
						const ImVec2 is = g_iconBig->CalcTextSizeA(g_iconBig->FontSize * g_uiScale, FLT_MAX, 0, kDesigns[i].icon);
						dl->AddText(g_iconBig, g_iconBig->FontSize * g_uiScale, ImVec2(ip.x + (iconBox - is.x) * 0.5f, ip.y + (iconBox - is.y) * 0.5f), on ? kOnAccent : kAccent, kDesigns[i].icon);
					}
					const float tx = ip.x + iconBox + px(14);
					dl->AddText(g_head, g_head->FontSize * g_uiScale, ImVec2(tx, p.y + px(12)), kText, kDesigns[i].name);
					dl->AddText(g_small, g_small->FontSize * g_uiScale, ImVec2(tx, p.y + px(38)), kMuted, kDesigns[i].desc, nullptr, p.x + w - px(14) - tx);
					ImGui::PopID();
				}
				ImGui::EndTable();
			}
			ImGui::Dummy(ImVec2(0, px(6)));

			if (beginCard("live_card", "\xEE\xB1\x8A", "Live-Status", "Aktuelle Fahrzeugwerte, Speicher und Offline-Module.")) {
				const auto* m = cluster::telemetry::map();
				const float speedKmh = m ? std::fabs(m->truck_f.speed * 3.6f) : 0.f;
				const float rpm = m ? m->truck_f.engineRpm : 0.f;
				const float rpmMax = (m && m->config_f.engineRpmMax > 100.f) ? m->config_f.engineRpmMax : 2500.f;
				const float fuelCap = (m && m->config_f.fuelCapacity > 1.f) ? m->config_f.fuelCapacity : 800.f;
				const float fuelRatio = m ? (m->truck_f.fuel / fuelCap) : 0.f;

				chip(st.has_map_data ? "Kartendaten lokal OK" : "Keine Kartendaten", st.has_map_data ? kGreen : kSignal);
				ImGui::SameLine(0, px(8));
				chip(cluster::modmount::mounted() ? "Dashboard-Mod aktiv" : "Mod nicht geladen", cluster::modmount::mounted() ? kGreen : kRed);
				ImGui::SameLine(0, px(8));
				char ramTxt[64];
				std::snprintf(ramTxt, sizeof(ramTxt), "Freier RAM: %llu MB", static_cast<unsigned long long>(st.free_ram_mb));
				chip(ramTxt, st.free_ram_mb >= 1200 ? kGreen : st.free_ram_mb >= 900 ? kSignal : kRed);
				ImGui::Dummy(ImVec2(0, px(4)));

				if (beginGrid("live_meters")) {
					char buf[48];
					ImGui::TableNextColumn();
					std::snprintf(buf, sizeof(buf), "%.0f km/h", speedKmh);
					meter("Geschwindigkeit", speedKmh / 120.f, kAccent, buf);
					std::snprintf(buf, sizeof(buf), "%.0f U/min", rpm);
					meter("Drehzahl", rpm / rpmMax, rpm > rpmMax * 0.85f ? kRed : kSignal, buf);
					ImGui::TableNextColumn();
					std::snprintf(buf, sizeof(buf), "%.0f %%", std::clamp(fuelRatio * 100.f, 0.f, 100.f));
					meter("Kraftstoff", fuelRatio, fuelRatio < 0.15f ? kRed : kGreen, buf);
					std::snprintf(buf, sizeof(buf), "%s", kWidgetChoices[g_cfg.active_widget < 6 ? g_cfg.active_widget : 0].name);
					meter("Aktive Mitte", 1.f, kAccentHi, buf);
					ImGui::EndTable();
				}

				if (media && media[0]) {
					ImGui::PushFont(g_small);
					ImGui::TextDisabled("Wiedergabe (SMTC): %s", media);
					ImGui::PopFont();
				}
			}
			endCard();
		}

		void pageLook()
		{
			pageTitle("Darstellung", "Akzentfarbe, Größe, Helligkeit, Einheit und Anzeigen im Tacho.");

			if (beginCard("color_card", "\xEE\x9E\x90", "Akzentfarbe", "Färbt aktive Balken, Routenlinien und Hervorhebungen im Tacho.")) {
				float col[3] = { g_cfg.accent_r / 255.f, g_cfg.accent_g / 255.f, g_cfg.accent_b / 255.f };
				ImGui::PushStyleVar(ImGuiStyleVar_FrameRounding, px(8));
				if (ImGui::ColorEdit3("##accent", col, ImGuiColorEditFlags_NoInputs | ImGuiColorEditFlags_NoLabel | ImGuiColorEditFlags_PickerHueWheel | ImGuiColorEditFlags_NoAlpha)) {
					g_cfg.accent_r = static_cast<uint8_t>(std::clamp(col[0], 0.f, 1.f) * 255.f + 0.5f);
					g_cfg.accent_g = static_cast<uint8_t>(std::clamp(col[1], 0.f, 1.f) * 255.f + 0.5f);
					g_cfg.accent_b = static_cast<uint8_t>(std::clamp(col[2], 0.f, 1.f) * 255.f + 0.5f);
					g_dirty = true;
				}
				if (ImGui::IsItemHovered()) tooltip("Eigene Akzentfarbe wählen.");
				ImGui::PopStyleVar();
				ImGui::SameLine(0, px(12));

				struct Swatch { const char* name; uint8_t r, g, b; };
				static constexpr Swatch kSwatches[] = {
					{ "Eisblau", 56, 189, 248 }, { "Bernstein", 245, 165, 36 }, { "Rot", 239, 68, 68 },
					{ "Smaragd", 52, 211, 153 }, { "Violett", 168, 85, 247 }, { "Weiß", 244, 244, 245 }
				};
				for (size_t i = 0; i < 6; ++i) {
					if (button(kSwatches[i].name)) {
						g_cfg.accent_r = kSwatches[i].r;
						g_cfg.accent_g = kSwatches[i].g;
						g_cfg.accent_b = kSwatches[i].b;
						g_dirty = true;
					}
					if (i + 1 < 6) ImGui::SameLine(0, px(6));
				}
			}
			endCard();

			if (beginCard("scale_card", "\xEE\xA7\xA9", "Maßstab & Einheit")) {
				static const char* kUnits[] = { "Automatisch", "km/h", "mph" };
				segmented("unit", &g_cfg.unit, kUnits, 3);
				ImGui::Dummy(ImVec2(0, px(2)));
				slider("Tacho-Skalierung", "Skaliert Ziffern und Anzeigen innerhalb des Kombiinstruments.", &g_cfg.scale, 0.70f, 1.40f, "%.0f %%", 100.f, 1.0f);
				slider("Helligkeit", "Gesamthelligkeit des Displays (ideal zum Dimmen bei Nachtfahrten).", &g_cfg.brightness, 40.f, 100.f, "%.0f %%", 1.f, 100.f);
			}
			endCard();

			if (beginCard("ind_card", "\xEE\xB1\x8A", "Anzeigen & Warnungen")) {
				toggleRow("Tempolimit anzeigen", "Zeigt das aktuelle Verkehrsschild bzw. die zulässige Höchstgeschwindigkeit.", &g_cfg.show_speed_limit);
				toggleRow("Drehzahl-Warnung", "Hebt den Drehzahlbereich optisch hervor, wenn du nahe am Begrenzer fährst.", &g_cfg.show_rpm_warning);
				toggleRow("Blinker im Tacho", "Zeigt grüne Blinkerpfeile und Warnblinker direkt im Display.", &g_cfg.show_blinkers);
				toggleRow("Tempomat anzeigen", "Blendet die eingestellte Tempomat-Geschwindigkeit ein.", &g_cfg.show_cruise);
				toggleRow("Spurhaltewarnung", "Ab 60 km/h: Meldung in der Mitte, wenn du ohne Blinker auf eine Fahrbahnmarkierung zudriftest.", &g_cfg.show_lane_assist);
				ImGui::Dummy(ImVec2(0, px(2)));
				if (button("Trip auf 0 stellen")) cluster_core_reset_trip();
				ImGui::SameLine();
				ImGui::PushFont(g_small);
				ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
				ImGui::TextUnformatted("Trip-Kilometer unten links im Tacho");
				ImGui::PopStyleColor();
				ImGui::PopFont();
			}
			endCard();
		}

		void pageWidgets(const char* media)
		{
			pageTitle("Mitte & Widgets", "Wähle das aktuelle Mittel-Widget oder lege fest, welche Ansichten beim Durchschalten erscheinen.");

			ImGui::PushFont(g_head);
			ImGui::TextUnformatted("Aktive Ansicht");
			ImGui::PopFont();
			if (ImGui::BeginTable("widget_cards", 2, ImGuiTableFlags_SizingStretchSame)) {
				for (int i = 0; i < 6; ++i) {
					ImGui::TableNextColumn();
					ImGui::PushID(100 + i);
					const float w = ImGui::GetContentRegionAvail().x, h = px(82);
					const ImVec2 p = ImGui::GetCursorScreenPos();
					if (ImGui::InvisibleButton("##w", ImVec2(w, h))) {
						g_cfg.active_widget = static_cast<uint8_t>(i);
						g_cfg.enabled_widgets_mask |= static_cast<uint8_t>(1u << i);
						g_dirty = true;
					}
					const bool hovered = ImGui::IsItemHovered();
					const bool on = (g_cfg.active_widget == i);
					ImDrawList* dl = ImGui::GetWindowDrawList();
					const float hi = ease(ImGui::GetItemID(), on ? 1.f : hovered ? 0.4f : 0.f);
					dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), mixColor(kCard, kCardHover, hi), px(12));
					dl->AddRect(p, ImVec2(p.x + w, p.y + h), on ? kAccent : mixColor(kLine, rgba(107, 107, 117), hi), px(12), 0, on ? px(2) : px(1));

					const float iconBox = px(36);
					const ImVec2 ip(p.x + px(14), p.y + px(14));
					dl->AddRectFilled(ip, ImVec2(ip.x + iconBox, ip.y + iconBox), on ? kAccent : rgba(28, 28, 32), px(10));
					if (g_iconBig && g_haveIcons) {
						const ImVec2 is = g_iconBig->CalcTextSizeA(g_iconBig->FontSize * g_uiScale, FLT_MAX, 0, kWidgetChoices[i].icon);
						dl->AddText(g_iconBig, g_iconBig->FontSize * g_uiScale, ImVec2(ip.x + (iconBox - is.x) * 0.5f, ip.y + (iconBox - is.y) * 0.5f), on ? kOnAccent : kAccent, kWidgetChoices[i].icon);
					}
					const float tx = ip.x + iconBox + px(14);
					dl->AddText(g_head, g_head->FontSize * g_uiScale, ImVec2(tx, p.y + px(10)), kText, kWidgetChoices[i].name);
					dl->AddText(g_small, g_small->FontSize * g_uiScale, ImVec2(tx, p.y + px(35)), kMuted, kWidgetChoices[i].desc, nullptr, p.x + w - px(14) - tx);
					ImGui::PopID();
				}
				ImGui::EndTable();
			}
			ImGui::Dummy(ImVec2(0, px(6)));

			if (beginCard("cycle_card", "\xEE\xA0\x8F", "Im Durchschalten aktiv", "Schalte diese Widgets per Spieltaste (mix display) oder Lenkrad durch.")) {
				for (int i = 0; i < 6; ++i) {
					uint8_t on = (g_cfg.enabled_widgets_mask & (1u << i)) ? 1 : 0;
					if (toggleRow(kWidgetChoices[i].name, kWidgetChoices[i].desc, &on)) {
						uint8_t next = on ? static_cast<uint8_t>(g_cfg.enabled_widgets_mask | (1u << i))
							: static_cast<uint8_t>(g_cfg.enabled_widgets_mask & ~(1u << i));
						if (next != 0) g_cfg.enabled_widgets_mask = next;
					}
				}
				ImGui::Dummy(ImVec2(0, px(4)));
				if (button("Nächstes Widget testen", true)) {
					cluster_core_cycle_widget();
					cluster_core_get_settings(&g_cfg);
				}
				ImGui::SameLine(0, px(8));
				if (button("Karten-Zoom wechseln")) {
					cluster_core_cycle_zoom();
					cluster_core_get_settings(&g_cfg);
				}
				if (media && media[0]) {
					ImGui::Dummy(ImVec2(0, px(4)));
					ImGui::PushFont(g_small);
					ImGui::TextDisabled("Aktuelle Wiedergabe (Windows SMTC): %s", media);
					ImGui::PopFont();
				}
			}
			endCard();
		}

		void pageMap3d(const ClusterStatus& st)
		{
			pageTitle("Karte & 3D-Ansicht", "Einstellungen für die Offline-Vektorkarte, 3D-Fahransicht, Verkehr und Speicherverbrauch.");

			if (beginCard("map_core", "\xEE\xA1\xA6", "Renderer & Navigation", "Beide Optionen lassen sich auf Geräten mit wenig RAM jederzeit abschalten.")) {
				toggleRow("2D-Karte & 3D-Ansicht aktivieren", "Zeichnet die Live-Karte und 3D-Spuransicht per Direct3D 11 direkt im Tacho.", &g_cfg.map_3d_enabled);
				toggleRow("Spurgenaue Navigation (Straßengraph)", "Lädt den lokalen Straßengraph für präzise Abbiege- und Spurhinweise.", &g_cfg.nav_graph_enabled);
				ImGui::Dummy(ImVec2(0, px(2)));
				slider("Karten-Zoom", "Standard-Zoomstufe der 2D-Karte (auch per Spieltaste mix dashmapzoom änderbar).", &g_cfg.map_zoom, 8.0f, 18.0f, "%.1f", 1.f, 14.5f);
				ImGui::PushFont(g_small);
				ImGui::TextDisabled("Kartenquelle");
				ImGui::PopFont();
				static const char* kSources[] = { "Auto", "Standard", "ProMods", "Truckline", "TruckersMP" };
				segmented("map_src", &g_cfg.map_source, kSources, 5);
			}
			endCard();

			if (beginCard("map_details", "\xEE\x9F\xA7", "Inhalte & Details")) {
				toggleRow("Andere Spieler / Fahrzeuge", "Zeigt nahe Spieler in Convoy, TruckersMP und TrucklineMP auf Karte und 3D-Ansicht.", &g_cfg.show_nearby);
				toggleRow("KI-Verkehr anzeigen", "Zeichnet den umliegenden KI-Verkehr in der Karte und 3D-Ansicht mit ein.", &g_cfg.show_ai_traffic);
				toggleRow("Blitzer-Warnungen", "Warnt rechtzeitig vor stationären Blitzern entlang deiner Strecke.", &g_cfg.show_speedcams);
				toggleRow("3D-Außenspiegel beim Blinken", "Blendet beim Setzen des Blinkers den seitlichen Totwinkel-Spiegel im 3D-Modus ein.", &g_cfg.show_mirrors);
			}
			endCard();

			if (beginCard("map_ram", "\xEE\x9C\x93", "Arbeitsspeicher (RAM)", "Der Straßengraph wird automatisch entladen, wenn wenig freier RAM übrig ist.")) {
				ImGui::PushFont(g_small);
				ImGui::TextDisabled("Straßengraph: %s  ·  Freier RAM: %llu MB",
					st.graph_loaded ? "im RAM geladen" : "nicht geladen",
					static_cast<unsigned long long>(st.free_ram_mb));
				ImGui::PopFont();
				if (button("Straßengraph jetzt freigeben")) {
					cluster_core_unload_map_graph();
					setNotice("Straßengraph wurde aus dem Arbeitsspeicher entladen.");
				}
			}
			endCard();
		}

		void pageOffline(const ClusterStatus& st, const char* mapDir)
		{
			pageTitle("Offline & Karten", "Cluster läuft zu 100 % lokal ohne Server. Verwalte hier Kartendaten und Dashboard-Mod.");

			if (beginCard("offline_maps", "\xEE\xA2\xA5", "Lokale Kartendaten", "Suchreihenfolge: Eigener Ordner → plugins\\Cluster\\maps-data → Dokumente\\<Spiel>\\Cluster\\maps-data.")) {
				chip(st.has_map_data ? "Kartendaten gefunden" : "Keine Kartendaten gefunden", st.has_map_data ? kGreen : kRed);
				ImGui::PushFont(g_small);
				ImGui::TextWrapped("Aktiver Ordner: %s", mapDir && mapDir[0] ? mapDir : "(keiner)");
				ImGui::PopFont();
				ImGui::Dummy(ImVec2(0, px(4)));

				const float w = ImGui::GetContentRegionAvail().x;
				ImGui::PushStyleVar(ImGuiStyleVar_FramePadding, ImVec2(px(12), px(9)));
				ImGui::PushStyleVar(ImGuiStyleVar_FrameRounding, px(9));
				ImGui::PushStyleColor(ImGuiCol_FrameBg, rgba(8, 8, 10));
				ImGui::SetNextItemWidth(w - px(140));
				const bool enter = ImGui::InputTextWithHint("##mapdir", "Eigener Pfad zu maps-data (optional)…", g_cfg.custom_map_dir, sizeof(g_cfg.custom_map_dir), ImGuiInputTextFlags_EnterReturnsTrue);
				ImGui::PopStyleColor();
				ImGui::PopStyleVar(2);
				ImGui::SameLine(0, px(10));
				if (button("Speichern", true, px(130)) || enter) {
					saveCfg();
					setNotice("Kartenpfad gespeichert und neu eingelesen.");
				}
			}
			endCard();

			if (beginCard("offline_mod", "\xEE\xA0\x84", "Dashboard-Mod (cluster.scs)", "Wird beim ersten Start automatisch aus deinen Spielarchiven gebaut (nur digitale Kombiinstrumente).")) {
				chip(cluster::modmount::mounted() ? "cluster.scs aktiv eingebunden" : "cluster.scs nicht eingebunden", cluster::modmount::mounted() ? kGreen : kRed);
				ImGui::Dummy(ImVec2(0, px(4)));
				if (button("Dashboard-Mod neu bauen", true)) {
					char msg[512]{};
					const int ok = cluster_core_ensure_mod(g_gameDir.c_str(), 1, msg, sizeof(msg));
					setNotice(ok ? (std::string("Mod neu gebaut: ") + msg + " (Neustart übernimmt Änderungen)") : (std::string("Fehler: ") + msg), !ok);
				}
			}
			endCard();

			if (beginCard("offline_keys", "\xEE\x9D\xA5", "Erkannte Spieltasten (controls.sii)", "Tastatur- und Lenkradtasten laufen ausschließlich über DirectInput 8 (ohne WinMM).")) {
				ClusterBindings b{};
				cluster_core_get_bindings(&b);
				ImGui::PushFont(g_small);
				ImGui::Text("Anzeige umschalten (mix display):  Tastatur VK 0x%X  ·  Lenkrad-Taste %u", b.display_vk, b.display_joy);
				ImGui::Text("Karten-Zoom (mix dashmapzoom):     Tastatur VK 0x%X  ·  Lenkrad-Taste %u", b.zoom_vk, b.zoom_joy);
				ImGui::PopFont();
			}
			endCard();

			if (static_cast<float>(ImGui::GetTime()) < g_noticeUntil) {
				ImGui::PushFont(g_small);
				ImGui::PushStyleColor(ImGuiCol_Text, g_noticeBad ? kRed : kGreen);
				ImGui::TextWrapped("%s", g_notice.c_str());
				ImGui::PopStyleColor();
				ImGui::PopFont();
			}
		}

		void pageInfo()
		{
			pageTitle("Info & Menü", "Menügröße, Tastenkürzel und Informationen zu diesem Plugin.");

			if (beginCard("ui_card", "\xEE\x9F\xB4", "Menü")) {
				slider("Menügröße", "Skalierung dieses Einstellungsfensters.", &g_uiScaleWant, 0.75f, 1.50f, "%.0f %%", 100.f, 1.0f, false);
				ImGui::PushFont(g_small);
				ImGui::TextDisabled("Strg+F9 öffnet und schließt das Menü, Esc schließt es. Rechtsklick außerhalb gibt dem Spiel kurz den Fokus (z. B. um die Kamera auf das Tacho zu drehen).");
				ImGui::PopFont();
			}
			endCard();

			if (beginCard("updates", "\xEE\xA2\x95", "Updates")) {
				uint8_t on = selfupdate::enabled() ? 1 : 0;
				if (toggleRow("Automatisch aktualisieren", "Sucht bei jedem Spielstart nach einer neuen Version, lädt sie im Hintergrund und tauscht sie beim Beenden des Spiels aus.", &on)) selfupdate::setEnabled(on != 0);
				ImGui::PushFont(g_small);
				ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
				ImGui::TextWrapped("%s", selfupdate::text().c_str());
				ImGui::PopStyleColor();
				ImGui::PopFont();
				ImGui::BeginDisabled(selfupdate::busy());
				if (button("Jetzt suchen")) selfupdate::check();
				ImGui::EndDisabled();
			}
			endCard();

			if (beginCard("about_card", "\xEE\xA5\x86", "Über Cluster")) {
				ImGui::PushFont(g_head);
				ImGui::Text("Cluster v%s — von Niconoop", g_clusterVersion);
				ImGui::PopFont();
				ImGui::PushFont(g_small);
				ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
				ImGui::TextWrapped("Eigenständiges Offline-Digital-Tacho-Plugin für Euro Truck Simulator 2 und American Truck Simulator "
					"(GPL-3.0-or-later) — läuft komplett ohne externe .exe. Ins Internet geht nur die Suche nach Updates, sie lässt sich oben abschalten.");
				ImGui::Dummy(ImVec2(0, px(4)));
				ImGui::TextWrapped("Enthält Open-Source-Komponenten bzw. Portierungen aus WestPlay (GPLv3), truckermudgeon/maps (GPLv3), "
					"ETS2LA, Dear ImGui (MIT), MinHook (BSD-2), SCS SDK (MIT) und TruckersMP GameClientSDK (MIT).");
				ImGui::PopStyleColor();
				ImGui::Dummy(ImVec2(0, px(4)));
				ImGui::TextDisabled("Einstellungen: Dokumente\\<Spiel>\\Cluster\\settings.json");
				ImGui::TextDisabled("Protokoll:     Dokumente\\<Spiel>\\Cluster\\Cluster.log");
				ImGui::PopFont();
			}
			endCard();
		}

		// ── Kopfzeile & Sidebar (Graphit / OPCImmersion-Stil) ───────────────────────────────────────
		void header(float w, const ClusterStatus& st)
		{
			ImDrawList* dl = ImGui::GetWindowDrawList();
			const ImVec2 p = ImGui::GetCursorScreenPos();
			const float h = px(68);

			// Quadratische weiße Marke mit "CL" + Titel & Autor "von Niconoop"
			const float logo = px(36);
			const ImVec2 lp(p.x + px(22), p.y + (h - logo) * 0.5f);
			dl->AddRectFilled(lp, ImVec2(lp.x + logo, lp.y + logo), kAccent, px(8));
			const float ls = g_small->FontSize * g_uiScale;
			const ImVec2 lt = g_head->CalcTextSizeA(ls, FLT_MAX, 0, "CL");
			dl->AddText(g_head, ls, ImVec2(lp.x + (logo - lt.x) * 0.5f, lp.y + (logo - lt.y) * 0.5f), kOnAccent, "CL");

			const float tx = lp.x + logo + px(14);
			dl->AddText(g_head, g_head->FontSize * g_uiScale, ImVec2(tx, lp.y - px(2)), kText, "Cluster");
			char sub[96];
			std::snprintf(sub, sizeof(sub), "Digital-Tacho von Niconoop  \u00b7  v%s  \u00b7  Offline", g_clusterVersion);
			dl->AddText(g_small, g_small->FontSize * g_uiScale, ImVec2(tx, lp.y + px(20)), kMuted, sub);

			// Rechts: Status-Chip, Master-Tacho-Schalter, Schließen
			float x = p.x + w - px(22) - px(34);
			ImGui::SetCursorScreenPos(ImVec2(x, p.y + (h - px(34)) * 0.5f));
			if (iconButton("##close", "\xEE\xA2\xBB", "X", px(34))) setOpen(false);
			if (ImGui::IsItemHovered()) tooltip("Schließen (Esc)");

			if (!g_capture.load(std::memory_order_relaxed)) {
				const char* hint = "Das Spiel hat den Fokus  \u00b7  Rechtsklick: Menü";
				const ImVec2 hs = ImGui::CalcTextSize(hint);
				dl->AddText(ImVec2(p.x + (w - hs.x) * 0.5f, p.y + (h - hs.y) * 0.5f), kSignal, hint);
			}

			x -= px(18) + px(42);
			ImGui::SetCursorScreenPos(ImVec2(x, p.y + (h - px(24)) * 0.5f));
			bool en = (g_cfg.enabled != 0);
			if (toggle("##master", &en)) {
				g_cfg.enabled = en ? 1 : 0;
				saveCfg();
			}
			if (ImGui::IsItemHovered()) tooltip("Digital-Tacho an/aus");

			const char* label = "Tacho";
			const ImVec2 lsz = ImGui::CalcTextSize(label);
			x -= px(10) + lsz.x;
			dl->AddText(ImVec2(x, p.y + (h - lsz.y) * 0.5f), g_cfg.enabled ? kText : kMuted, label);

			const char* status = !cluster::modmount::mounted() ? "Mod nicht geladen"
				: !g_cfg.enabled ? "Tacho aus"
				: st.has_map_data ? "Bereit (Offline)" : "Ohne Kartendaten";
			const ImU32 dot = !cluster::modmount::mounted() ? kRed : !g_cfg.enabled ? kFaint : st.has_map_data ? kGreen : kSignal;
			ImGui::PushFont(g_small);
			const ImVec2 ssz = ImGui::CalcTextSize(status);
			ImGui::PopFont();
			x -= px(22) + ssz.x + px(30);
			ImGui::SetCursorScreenPos(ImVec2(x, p.y + (h - ssz.y - px(10)) * 0.5f));
			chip(status, dot);

			dl->AddLine(ImVec2(p.x, p.y + h), ImVec2(p.x + w, p.y + h), kLine);
			ImGui::SetCursorScreenPos(ImVec2(p.x, p.y + h + px(1)));
		}

		void sidebar(float height)
		{
			const char* icons[kPages] = { "\xEE\xA0\x8F", "\xEE\x9E\x90", "\xEE\xA1\xB1", "\xEE\xA1\xA6", "\xEE\xA2\xA5", "\xEE\x9C\x93" };
			const char* names[kPages] = { "Übersicht", "Darstellung", "Mitte & Widgets", "Karte & 3D", "Offline & Karten", "Info & Menü" };
			struct Group { int first; const char* title; };
			const Group groups[] = { { kOverview, "Tacho" }, { kWidgets, "Mitte & Karte" }, { kOffline, "Allgemein" } };
			const float railW = px(220);

			const ImVec2 q = ImGui::GetCursorScreenPos();
			{
				ImDrawList* bg = ImGui::GetWindowDrawList();
				const ImVec2 r0(q.x + px(12), q.y + px(12)), r1(q.x + railW - px(6), q.y + height - px(12));
				bg->AddRectFilled(r0, r1, kSidebar, px(16));
				bg->AddRect(r0, r1, kLine, px(16));
			}

			ImGui::PushStyleColor(ImGuiCol_ChildBg, ImVec4(0, 0, 0, 0));
			ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(px(22), px(22)));
			ImGui::PushStyleVar(ImGuiStyleVar_ChildRounding, 0.f);
			ImGui::BeginChild("sidebar", ImVec2(railW, height), ImGuiChildFlags_AlwaysUseWindowPadding, ImGuiWindowFlags_NoScrollbar);
			ImDrawList* dl = ImGui::GetWindowDrawList();
			const float w = ImGui::GetContentRegionAvail().x - px(6), h = px(38);

			for (int i = 0; i < kPages; ++i) {
				for (const Group& g : groups) {
					if (g.first != i) continue;
					if (i != kOverview) ImGui::Dummy(ImVec2(0, px(10)));
					ImGui::PushFont(g_small);
					ImGui::PushStyleColor(ImGuiCol_Text, kFaint);
					ImGui::SetCursorPosX(ImGui::GetCursorPosX() + px(10));
					ImGui::TextUnformatted(g.title);
					ImGui::PopStyleColor();
					ImGui::PopFont();
					ImGui::Dummy(ImVec2(0, px(2)));
				}
				ImGui::PushID(i);
				const ImVec2 p = ImGui::GetCursorScreenPos();
				if (ImGui::InvisibleButton("##nav", ImVec2(w, h))) g_page = i;
				const bool hovered = ImGui::IsItemHovered(), on = (g_page == i);
				const float hi = ease(ImGui::GetItemID(), on ? 1.f : hovered ? 0.5f : 0.f, 18.f);
				if (hi > 0.01f) dl->AddRectFilled(p, ImVec2(p.x + w, p.y + h), mixColor(rgba(38, 38, 43, 0), kRailActive, hi), px(8));
				if (on) dl->AddCircleFilled(ImVec2(p.x + w - px(14), p.y + h * 0.5f), px(3), kSignal);
				const float th = ImGui::GetFontSize();
				if (g_haveIcons) {
					dl->AddText(ImVec2(p.x + px(12), p.y + (h - th) * 0.5f), on ? kText : kMuted, icons[i]);
					dl->AddText(ImVec2(p.x + px(42), p.y + (h - th) * 0.5f), on || hovered ? kText : kMuted, names[i]);
				} else {
					dl->AddText(ImVec2(p.x + px(14), p.y + (h - th) * 0.5f), on || hovered ? kText : kMuted, names[i]);
				}
				ImGui::Dummy(ImVec2(0, px(2) - ImGui::GetStyle().ItemSpacing.y));
				ImGui::PopID();
			}

			// Unten in der Rail: aktives Design & Vermerk "von Niconoop"
			ImGui::SetCursorScreenPos(ImVec2(q.x + px(32), q.y + height - px(22) - px(62)));
			ImGui::PushFont(g_small);
			ImGui::TextDisabled("Design: %s", kDesigns[g_cfg.design < 6 ? g_cfg.design : 0].name);
			ImGui::SetCursorPosX(ImGui::GetCursorPosX() + px(10));
			ImGui::PushStyleColor(ImGuiCol_Text, kMuted);
			ImGui::TextUnformatted("von Niconoop  \u00b7  Strg+F9");
			ImGui::PopStyleColor();
			ImGui::PopFont();

			ImGui::EndChild();
			ImGui::PopStyleVar(2);
			ImGui::PopStyleColor();
		}

		void drawWindow()
		{
			if (!g_cfgLoaded) {
				cluster_core_get_settings(&g_cfg);
				g_cfgLoaded = true;
			}

			ClusterStatus st{};
			char mapDir[512]{};
			char media[256]{};
			cluster_core_get_status(&st, mapDir, sizeof(mapDir), media, sizeof(media));

			ImGuiIO& io = ImGui::GetIO();
			const ImVec2 display = io.DisplaySize;
			const ImVec2 size(std::min(px(g_menuW), display.x - 20.f), std::min(px(g_menuH), display.y - 20.f));
			g_appear = std::min(1.f, g_appear + io.DeltaTime * 7.f);
			const float ease3 = 1.f - std::pow(1.f - g_appear, 3.f);

			if (!g_centered) {
				ImGui::SetNextWindowPos(ImVec2((display.x - size.x) * 0.5f, (display.y - size.y) * 0.5f));
			}
			static float sizedAt = 0.f;
			if (!g_centered || sizedAt != g_scale) {
				ImGui::SetNextWindowSize(size);
				sizedAt = g_scale;
			}
			g_centered = true;
			ImGui::SetNextWindowSizeConstraints(ImVec2(std::min(px(720), display.x), std::min(px(440), display.y)), display);
			ImGui::PushStyleVar(ImGuiStyleVar_Alpha, ease3 * (g_capture.load(std::memory_order_relaxed) ? 1.f : 0.82f));
			ImGui::Begin("Cluster", nullptr, ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoCollapse |
				ImGuiWindowFlags_NoScrollbar | ImGuiWindowFlags_NoScrollWithMouse | ImGuiWindowFlags_NoSavedSettings);

			// Fenstergröße merken, wenn der Spieler sie gezogen hat
			{
				const ImVec2 now = ImGui::GetWindowSize();
				if (!io.MouseDown[0] && (std::fabs(now.x - size.x) > 1.f || std::fabs(now.y - size.y) > 1.f) && sizedAt == g_scale) {
					g_menuW = now.x / g_scale;
					g_menuH = now.y / g_scale;
				}
			}

			// Weicher Schatten hinter dem Fenster
			{
				const ImVec2 wp = ImGui::GetWindowPos(), ws = ImGui::GetWindowSize();
				ImDrawList* bg = ImGui::GetBackgroundDrawList();
				for (int i = 1; i <= 6; ++i) {
					const float g = px(4) * i;
					bg->AddRectFilled(ImVec2(wp.x - g, wp.y - g + px(8)), ImVec2(wp.x + ws.x + g, wp.y + ws.y + g + px(8)), rgba(0, 0, 0, static_cast<int>(16 * ease3)), px(16) + g);
				}
			}

			const float w = ImGui::GetContentRegionAvail().x;
			header(w, st);
			const float bodyH = ImGui::GetContentRegionAvail().y;

			ImGui::PushStyleVar(ImGuiStyleVar_ItemSpacing, ImVec2(0, 0));
			sidebar(bodyH);
			ImGui::SameLine();
			ImGui::PopStyleVar();

			ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(px(26), px(20)));
			ImGui::BeginChild("content", ImVec2(0, bodyH), ImGuiChildFlags_AlwaysUseWindowPadding);
			ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(px(12), px(12)));
			switch (g_page) {
			case kOverview: pageOverview(st, media); break;
			case kLook:     pageLook(); break;
			case kWidgets:  pageWidgets(media); break;
			case kMap3d:    pageMap3d(st); break;
			case kOffline:  pageOffline(st, mapDir); break;
			case kInfo:     pageInfo(); break;
			default: break;
			}
			ImGui::PopStyleVar();
			ImGui::Dummy(ImVec2(0, px(10)));
			ImGui::EndChild();
			ImGui::PopStyleVar();

			// Dezenter Zieh-Griff rechts unten
			{
				const ImVec2 wp = ImGui::GetWindowPos(), ws = ImGui::GetWindowSize();
				ImDrawList* fg = ImGui::GetWindowDrawList();
				for (int i = 0; i < 3; ++i) {
					const float d = px(6) + px(5) * i;
					fg->AddLine(ImVec2(wp.x + ws.x - d, wp.y + ws.y - px(4)), ImVec2(wp.x + ws.x - px(4), wp.y + ws.y - d), rgba(161, 161, 170, 120), px(1.5f));
				}
			}

			ImGui::End();
			ImGui::PopStyleVar();

			if (g_capture.load(std::memory_order_relaxed) && ImGui::IsMouseClicked(ImGuiMouseButton_Right) &&
				!ImGui::IsWindowHovered(ImGuiHoveredFlags_AnyWindow | ImGuiHoveredFlags_AllowWhenBlockedByPopup)) {
				g_toGame = true;
			}
			if (g_dirty && !io.MouseDown[0]) saveCfg();
		}

		bool startImGui(IDXGISwapChain* chain)
		{
			ID3D11Device* device = nullptr;
			if (FAILED(chain->GetDevice(__uuidof(ID3D11Device), reinterpret_cast<void**>(&device))) || !device) return false;
			ID3D11DeviceContext* context = nullptr;
			device->GetImmediateContext(&context);
			DXGI_SWAP_CHAIN_DESC desc{};
			chain->GetDesc(&desc);

			IMGUI_CHECKVERSION();
			ImGui::CreateContext();
			ImGuiIO& io = ImGui::GetIO();
			io.IniFilename = nullptr;
			io.LogFilename = nullptr;
			io.MouseDrawCursor = true;
			io.ConfigWindowsMoveFromTitleBarOnly = false;
			g_base = std::clamp(desc.BufferDesc.Height / 1080.f, 0.8f, 2.2f);
			loadFonts(g_base);
			buildStyle();

			const bool ok = ImGui_ImplDX11_Init(device, context);
			context->Release();
			device->Release();
			if (!ok) CL_ERROR("menu: ImGui_ImplDX11_Init fehlgeschlagen");
			return ok;
		}

		void drawOverlay(IDXGISwapChain* chain, const DXGI_SWAP_CHAIN_DESC& desc)
		{
			ID3D11Device* device = nullptr;
			ID3D11DeviceContext* context = nullptr;
			ID3D11Texture2D* back = nullptr;
			ID3D11RenderTargetView* view = nullptr;
			if (FAILED(chain->GetDevice(__uuidof(ID3D11Device), reinterpret_cast<void**>(&device))) || !device) return;
			device->GetImmediateContext(&context);
			if (SUCCEEDED(chain->GetBuffer(0, __uuidof(ID3D11Texture2D), reinterpret_cast<void**>(&back))) && back) {
				device->CreateRenderTargetView(back, nullptr, &view);
			}
			if (view) {
				ID3D11RenderTargetView* oldView = nullptr;
				ID3D11DepthStencilView* oldDepth = nullptr;
				context->OMGetRenderTargets(1, &oldView, &oldDepth);

				ImGui_ImplDX11_NewFrame();
				ImGuiIO& io = ImGui::GetIO();
				io.DisplaySize = ImVec2(static_cast<float>(desc.BufferDesc.Width), static_cast<float>(desc.BufferDesc.Height));
				const ULONGLONG now = GetTickCount64();
				io.DeltaTime = (g_lastTick && now > g_lastTick) ? std::min((now - g_lastTick) / 1000.f, 0.1f) : (1.f / 60.f);
				g_lastTick = now;

				if (!g_cursorPlaced) {
					g_cursor = ImVec2(io.DisplaySize.x * 0.5f, io.DisplaySize.y * 0.5f);
					g_cursorPlaced = true;
				}

				LONG dx = 0, dy = 0, wheel = 0;
				bool leftDown = false, rightDown = false;
				cluster::input::consumeMenuMouse(dx, dy, wheel, leftDown, rightDown);
				g_cursor.x = std::clamp(g_cursor.x + static_cast<float>(dx), 0.f, std::max(1.f, io.DisplaySize.x - 1.f));
				g_cursor.y = std::clamp(g_cursor.y + static_cast<float>(dy), 0.f, std::max(1.f, io.DisplaySize.y - 1.f));

				const bool cap = g_capture.load(std::memory_order_relaxed);
				io.MouseDrawCursor = cap;
				if (cap) io.AddMousePosEvent(g_cursor.x, g_cursor.y);
				else io.AddMousePosEvent(-FLT_MAX, -FLT_MAX);
				io.AddMouseButtonEvent(ImGuiMouseButton_Left, cap && leftDown);
				io.AddMouseButtonEvent(ImGuiMouseButton_Right, cap && rightDown);
				if (wheel && cap) io.AddMouseWheelEvent(0.f, wheel / 120.f);
				if (!cap) g_textActive = false;
				feedKeyboard(io);

				applyScale();
				ImGui::NewFrame();
				drawWindow();
				ImGui::Render();
				g_textActive = io.WantTextInput;

				context->OMSetRenderTargets(1, &view, nullptr);
				ImGui_ImplDX11_RenderDrawData(ImGui::GetDrawData());
				context->OMSetRenderTargets(1, &oldView, oldDepth);
				if (oldView) oldView->Release();
				if (oldDepth) oldDepth->Release();
				view->Release();
			}
			if (back) back->Release();
			context->Release();
			device->Release();
		}

		void updateFocusSwitch()
		{
			const bool right = down(VK_RBUTTON);
			if (g_toGame) {
				g_toGame = false;
				g_capture.store(false, std::memory_order_relaxed);
				cluster::input::resetMenuMouse();
				g_rightWas = right;
				return;
			}
			if (!g_capture.load(std::memory_order_relaxed) && right && !g_rightWas) {
				g_capture.store(true, std::memory_order_relaxed);
				cluster::input::resetMenuMouse();
			}
			g_rightWas = right;
		}
	}

	void setGameDir(const std::string& gameDirUtf8) { g_gameDir = gameDirUtf8; }
	bool isOpen() { return g_open.load(std::memory_order_relaxed); }
	bool isCapturing() { return g_open.load(std::memory_order_relaxed) && g_capture.load(std::memory_order_relaxed); }

	void onPresent(IDXGISwapChain* swapChain, const DXGI_SWAP_CHAIN_DESC& desc, bool foreground)
	{
		if (!foreground) {
			if (g_open.load(std::memory_order_relaxed)) setOpen(false);
			return;
		}

		const bool combo = down(VK_CONTROL) && down(VK_F9);
		if (combo && !g_comboWas) {
			if (!g_open.load(std::memory_order_relaxed) && !g_imgui) g_imgui = startImGui(swapChain);
			if (g_imgui) setOpen(!g_open.load(std::memory_order_relaxed));
		}
		g_comboWas = combo;

		const bool esc = down(VK_ESCAPE);
		if (g_open.load(std::memory_order_relaxed)) {
			updateFocusSwitch();
			if (esc && !g_escapeWas && !g_textActive && g_capture.load(std::memory_order_relaxed)) {
				setOpen(false);
			} else if (g_imgui) {
				drawOverlay(swapChain, desc);
			}
		}
		g_escapeWas = esc;
	}

	void shutdown()
	{
		if (g_open.load(std::memory_order_relaxed)) setOpen(false);
		if (g_imgui) {
			ImGui_ImplDX11_Shutdown();
			ImGui::DestroyContext();
			g_imgui = false;
		}
	}
}
