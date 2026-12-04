# Third-Party Licenses & Attributions

**Cluster** (by **Niconoop**) is licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — see [LICENSE](LICENSE).

This project builds upon and incorporates code, ideas, or SDKs from the following open-source projects and libraries. All original copyright notices and license terms remain in full effect.

---

## Copyleft Upstream Projects (GPL-3.0)

### WestPlay (v2.4.1 and earlier)
- **License:** GNU General Public License v3.0 or later (`GPL-3.0-or-later`)
- **Repository:** https://github.com/enes-less/WestPlay (versions ≤ 2.4.1)
- **Used in:**
  - `plugin/src/game_image.h` — PE section scanning / pattern lookup architecture (ported and adapted from WestPlay `Image`)
  - `plugin/src/mod_mount.cpp` — ETS2/ATS archive mod-pool mounting logic (ported and adapted from WestPlay `mod_mount.rs`)
  - `plugin/src/input.cpp` — DirectInput 8 `GetDeviceState`/`GetDeviceData` hook architecture (adapted from WestPlay `input.rs`, extended for steering wheel buttons without WinMM)
  - `core/src/screen_mod.rs` — automatic `.scs` UI script patching / DDS generation approach (adapted to patch digital dashboards only)
  - `core/src/hashfs.rs`, `core/src/routing/maneuver.rs`, `core/src/routing/search.rs` — HashFS reader and junction/routing approaches

### TruckSim Maps (`truckermudgeon/maps`)
- **License:** GNU General Public License v3.0 (`GPL-3.0`)
- **Repository:** https://github.com/truckermudgeon/maps
- **Used in:**
  - Map data schema (`europe-*.json`, PMTiles vector tile conventions)
  - Lambert projection constants (`core/src/logic.rs`)
  - Supplemental landmass/island geometry (`core/data/landPatches.json`, `core/data/promodsIslands.json`)

### ETS2LA (Euro Truck Simulator 2 Lane Assist)
- **License:** GNU General Public License v3.0 (`ETS2LA/ETS2LA`) / MIT License (`ETS2LA/plugin`)
- **Repository:** https://github.com/ETS2LA
- **Used in:**
  - `plugin/src/routedata.cpp` & `plugin/src/traffic.cpp` — game memory signature & layout methods for GPS route waypoints, nearby traffic actors, and semaphores
  - `core/src/routing/geometry.rs` — 3D lane/curve modeling concepts

---

## Permissive C++ SDKs & Libraries

### SCS Telemetry SDK
- **Copyright:** Copyright (C) 2016 SCS Software
- **License:** MIT License (`plugin/Include/scs_sdk/`)

### TruckersMP GameClientSDK
- **Copyright:** Copyright (c) 2026 TruckersMP
- **License:** MIT License (`plugin/Include/GameClientSDK/LICENSE`)

### Dear ImGui
- **Copyright:** Copyright (c) 2014-2025 Omar Cornut
- **License:** MIT License (`plugin/Include/ImGui/`, `plugin/Lib/ImGuiR.lib`)
- **Repository:** https://github.com/ocornut/imgui

### MinHook
- **Copyright:** Copyright (C) 2009-2017 Tsuda Kageyu
- **License:** BSD-2-Clause License (`plugin/Include/MinHook/MinHook.h`, `plugin/Lib/minhook.x64.lib`)
- **Repository:** https://github.com/TsudaKageyu/minhook

### CityHash
- **Copyright:** Copyright (c) 2011 Google, Inc. (Geoff Pike, Jyrki Alakuijala)
- **License:** MIT License (`core/src/hashfs.rs`)

---

## Embedded Fonts (`core/fonts/`)

| Font Family | License |
|---|---|
| **Barlow** / **Barlow Condensed** | SIL Open Font License 1.1 (OFL-1.1) — Jeremy Tribby |
| **Inter Tight** | SIL Open Font License 1.1 (OFL-1.1) — Rasmus Andersson |
| **JetBrains Mono** | SIL Open Font License 1.1 (OFL-1.1) — JetBrains s.r.o. |
| **Roboto Condensed** | SIL Open Font License 1.1 / Apache-2.0 — Google / Christian Robertson |

---

## Rust Crate Dependencies (`core/Cargo.toml`)

All direct Rust dependencies (`serde`, `serde_json`, `parking_lot`, `regex`, `encoding_rs`, `flate2`, `crc32fast`, `image`, `windows`, `windows-core`, `windows-numerics`) are dual-licensed under **MIT / Apache-2.0** (compatible with GPL-3.0).

---

## Map Data & Game Assets Notice

- **Game assets & third-party map mods are NOT part of this repository.**
- In particular, **ProMods** map data (`promods.pmtiles`, `promods-scene.json.gz`) MUST NOT be redistributed under the ProMods EULA. Users generate map data locally from their own legitimately installed game/mod files.
- `Cluster.dll` generates `cluster.scs` locally on the user's machine from the user's own installed ETS2/ATS archives (`base.scs`, `def.scs`, etc.) — no SCS game files are distributed in this repository.
