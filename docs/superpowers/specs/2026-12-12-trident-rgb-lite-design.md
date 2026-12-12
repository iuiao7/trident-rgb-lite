# TridentRGB Lite — Design Document

## 1. Intent & Why

The user runs `G.Skill Trident Z Lighting Control` (`1.00.38`) and its underlying `ENE_DRAM_RGB_AIO` (`1.0.24.0` / `MSIO`) component on Windows solely to control the RGB lighting on their two G.Skill DDR5 memory sticks. The official software consumes excessive background CPU/RAM and relies on a bloated installation.

The goal is to build a **portable, ultra-low-resource, pure-Rust Windows desktop application** (`TridentRGB Lite`) that replaces G.Skill's software completely—allowing the user to uninstall both `Trident Z Lighting Control` and `ENE_DRAM_RGB_AIO`—by communicating directly with the RAM's ENE RGB controllers through the system's existing `PawnIO` kernel driver.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals (V1)
1. **Zero G.Skill Dependency**: Works with `G.Skill Trident Z Lighting Control` and `ENE_DRAM_RGB_AIO` completely uninstalled.
2. **Portable Folder Delivery**: No installer wizard; runs directly from a clean folder containing the executable, `PawnIOLib.dll`, signed `SmbusPIIX4.bin`, and local `config.json`.
3. **Minimal Resource Footprint**:
   - Negligible CPU (~0%) when idle in the system tray (hardware effects run on the RAM's own ENE MCU once written—no continuous background polling loop).
   - Low RAM footprint (~5–15 MB while in tray/UI), plus an optional **"Apply on startup and exit" (0 MB resident)** mode.
4. **Core Lighting Feature Parity + Per-Stick Independence**:
   - Hardware-supported lighting modes matching G.Skill's built-in set (Static, Breathing, Sync Flash/Strobing, Color Cycle, Rainbow, Breathing Rainbow, Comet, Comet Rainbow, Flash, Flash Rainbow, Wave, Yoyo, Starry, Default, Manual/Direct), exact list verified against the user's sticks in Phase 0.
   - **Per-stick independent control** (`内存条 1` / `内存条 2`) with a **"同步两条内存" (Sync All Sticks)** toggle: users can configure completely separate modes, colors, brightness, speed, and direction per stick, or sync them together.
   - Per-LED color customization (individual LEDs + "同步所有灯珠" toggle).
   - Color picker (RGB sliders, HEX input, quick palette presets), Brightness, Speed, and Direction (Normal / Reverse).
   - Global **一键关灯 (`LED OFF`)** toggle and **4 local preset slots (`配置 1` ~ `配置 4`)** stored in `config.json`.
5. **Silent Windows Auto-Start**:
   - One-click "开机自启" toggle in the UI.
   - Registers a Windows Task Scheduler job (`Highest` privilege, triggered at logon with `--apply-silent`) so `PawnIO` access succeeds **without UAC popups** on boot.
6. **Clean Chinese UI & System Tray**:
   - Simplified Chinese interface; closing the window minimizes to the system tray (quick menu: Switch Profile 1–4, LED OFF toggle, Open Window, Exit).

### Non-Goals (Deferred Beyond V1)
- Music / audio reactive lighting mode (`音乐模式`).
- External RGB sync / Razer Chroma / motherboard, fan, or GPU RGB control.
- Cross-platform / multi-vendor support (Intel chipsets, non-ASUS boards, DDR4 Trident Z, Corsair/Kingston RAM).
- Single-EXE packing or Windows MSI/InnoSetup installer.
- Custom skinning or multi-language UI switching.
- Bundling/installing the `PawnIO` driver itself (V1 assumes `PawnIO` is installed; if missing/stopped, shows clear Chinese remediation guidance).

### Anti-Goals (Must Never Happen)
- **Never corrupt DDR5 SPD or PMIC**: Probing and writes must strictly target ENE RGB SMBus addresses (`0x70–0x77` / `0x77` remap) after verifying ENE magic/config registers—never write blindly to `0x50–0x57` (SPD/PMIC).
- **Never race on SMBus**: Every SMBus port selection and transfer must hold the Windows named mutex `Global\Access_SMBUS.HTP.Method` (and restore the original PIIX4 port if changed), preventing collisions with tools like HWiNFO64.
- **Never busy-wait in the background**: No polling timers when idle.
- **Never leave messy, undocumented code**: Every module, public struct, and hardware register sequence must carry clear docstrings and why-comments.

---

## 3. Target Environment & Constraints

- **Target Host**:
  - Motherboard: `ASUSTeK COMPUTER INC. ROG STRIX B850-G GAMING WIFI S` (AMD AM5 / PIIX4 SMBus `0x1022:0x790B` at `0x0B00`/`0x0B20`).
  - Memory: 2 × G.Skill DDR5 `F5-6000J2836G16G` (16 GB each).
  - Driver already present: `PawnIO` service running; `C:\Program Files\PawnIO\PawnIOLib.dll` present.
- **Toolchain**: Rust MSVC (`cargo` / `rustc`) already installed on host.
- **Driver & Privilege Constraints**:
  - `PawnIO` requires **Administrator privileges** (`pawnio_open` returns access denied if non-elevated).
  - `PawnIO` only loads modules signed by its author (`namazso`), so the portable folder must include the official signed `SmbusPIIX4.bin` from `namazso/PawnIO.Modules` (never an unsigned/custom `.bin`).
  - The app manifest / launch path requests elevation for interactive UI runs, and Task Scheduler (`RL HIGHEST`) handles silent boot auto-apply.

---

## 4. Approaches Considered & Picked

- **Rejected**:
  - *Electron / Tauri*: ~100–200 MB idle RAM footprint contradicts the core low-resource goal.
  - *Custom `.sys` kernel driver*: Requires expensive EV code signing; unnecessary since signed `PawnIO` is already installed.
- **Considered**:
  - *Approach 1 (Picked): Pure Rust Native Desktop + Tray + `PawnIOLib` FFI*. Single language, single binary, ~5–15 MB footprint (or 0 MB in apply-and-exit mode), zero runtime dependencies, native access to `PawnIOLib.dll` and Win32 APIs.
  - *Approach 2: Rust CLI engine + C# WinForms UI*. Faster WinForms widget authoring, but splits the codebase across two languages and adds .NET runtime memory overhead when opening the UI.

**Decision**: Proceed with **Approach 1 (Pure Rust)**.

---

## 5. Architecture & Technical Design

### 5.1 Project Location & Portable Bundle Layout
- **Source Repo**: `C:\Users\Shawn\.gemini\antigravity\scratch\trident-rgb-lite\`
- **Portable Output Folder** (`dist/`):
  - `TridentRgbLite.exe` (release binary)
  - `PawnIOLib.dll` (bundled alongside or loaded from `C:\Program Files\PawnIO\PawnIOLib.dll` as fallback)
  - `SmbusPIIX4.bin` (official signed module from `namazso/PawnIO.Modules`)
  - `config.json` (auto-created on first save; portable settings & 4 profiles)

### 5.2 Core Modules
1. **`hal_pawnio` (Hardware Abstraction Layer)**
   - Dynamically loads `PawnIOLib.dll` (app dir first, then `C:\Program Files\PawnIO\PawnIOLib.dll`) via `libloading` or explicit Win32 `LoadLibraryW` so missing DLL produces a friendly Chinese error dialog instead of an OS loader crash.
   - RAII `PawnIoSession` wrapper calling `pawnio_open`, `pawnio_load` (`SmbusPIIX4.bin`), `pawnio_execute`, and `pawnio_close` on `Drop`.
   - Acquires Windows named mutex `Global\Access_SMBUS.HTP.Method` (with bounded timeout & `WAIT_ABANDONED` handling) around `ioctl_piix4_port_sel` and `ioctl_smbus_xfer`.
   - Exposes safe typed SMBus primitives (`quick`, `read_byte_data`, `write_byte_data`, `write_block_data`) mapped to `SmbusPIIX4.p`'s `ULONG64` IOCTL layout, always restoring the previous PIIX4 port on completion.
2. **`ene_dram` (ENE SMBus DRAM Controller)**
   - **Device Discovery & Safe Probing**:
     - Scans PIIX4 ports (`0` primary and `1` aux) only on ENE addresses (`0x77` remap if present, then `0x70..0x77` / `0x39..0x3F` only if ENE signature tests `0xA0..0xAF` or device-name registers match—never probing SPD `0x50..0x57`).
     - Enumerates each physical DIMM stick separately by SMBus address (ordered deterministically so Stick 1 / Stick 2 stay consistent across reboots).
     - Reads ENE device name, config table, LED count per stick, and current mode/color state.
   - **Control Operations**:
     - Applies commands per stick (or uniformly across all sticks when `sync_sticks` is enabled): `SetDirect` (Direct/Manual per-LED register writes), `SetMode` (built-in hardware modes, speed, direction), brightness scaling, and `LED OFF`.
     - Color channel order (`G, B, R` vs `R, B, G` — a known ENE DDR5 hardware variant) parameterized via a verified constant determined during Phase 0 hardware probing.
3. **`config` (Portable Persistence)**
   - Reads/writes `config.json` in the executable's directory (`std::env::current_exe().parent()`).
   - Data model:
     - Global settings: `active_profile: usize` (`0..3`), `led_off: bool`, `auto_start: bool`, `startup_exit_after_apply: bool`, `minimize_to_tray_on_close: bool`.
     - `profiles: [Profile; 4]`, where each `Profile` contains:
       - `sync_sticks: bool` (when `true`, `sticks[0]` parameters drive all detected sticks; when `false`, each stick uses its own entry)
       - `sticks: Vec<StickConfig>` (indexed by stick order `0, 1, ...`, each holding `mode`, `per_led_colors: Vec<[u8; 3]>`, `sync_leds_to_first: bool`, `brightness: u8`, `speed: u8`, `direction: Direction`)
4. **`startup` & Power Recovery**
   - Uses Windows Task Scheduler (`schtasks.exe` or COM `ITaskService`) to create/query/delete a single task `\TridentRgbLite\AutoApply` configured with:
     - Trigger: At logon of current user
     - Principal: Run with highest privileges (`RL HIGHEST`)
     - Action: `"<exe_path>" --apply-silent`
   - In `--apply-silent` mode: loads `config.json`, retries SMBus/PawnIO briefly if boot initialization is still settling, applies `led_off` or `active_profile` per stick, and either enters low-memory tray mode or exits immediately (`startup_exit_after_apply`), without creating the GUI window.
   - **Sleep / Hibernate Wake Recovery (Design Call)**: In tray mode, the hidden message loop listens for `WM_POWERBROADCAST` (`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`) and re-applies the active configuration automatically on wake (event-driven, 0% idle CPU). Note in the UI that if "开机应用后自动退出（0 MB 常驻）" is enabled, sleep-wake auto-recovery is unavailable because no process remains resident.
5. **`ui` & `tray` (Lightweight Native Interface & Interaction Semantics)**
   - Lightweight native GUI (`eframe`/`egui` or native Win32/D2D) + Windows system tray (`tray-icon`).
   - **Resource Optimization**: When minimized to tray, suspend/close the active rendering surface rather than spinning a 60fps loop so idle CPU is 0% and RAM stays minimal.
   - **Interaction Semantics (Design Calls)**:
     - **Global `LED OFF`**: `一键关灯 (LED OFF)` toggles the global `led_off` state without altering `配置 1~4`. Switching to any `配置 1~4` from the UI or tray automatically turns `led_off` back to `false` and lights up the sticks.
     - **Live Preview + `应用` / `重置` + Hardware Memory**: Adjusting sliders/colors/modes sends debounced (~80 ms) live SMBus updates to the sticks for instant visual feedback; clicking `应用` saves changes to `config.json` (by default relying on `--apply-silent` and wake recovery instead of hammering hardware EEPROM on every tweak; if Phase 0 shows safe hardware flash-save support, an optional "写入硬件断电记忆" action can be exposed cleanly). Clicking `重置` discards unsaved UI edits and reloads the saved `config.json` profile (with a separate "恢复默认彩虹" button for factory-like reset).
   - **Simplified Chinese UI Layout**:
     - Top bar: Profile tabs (`配置 1` ~ `配置 4`), global `一键关灯 (LED OFF)` toggle, `开机自启` toggle, status indicator (detected DIMM count + `PawnIO` status).
     - Stick selector bar: `内存条 1` / `内存条 2` tabs + `同步两条内存` checkbox.
     - Left panel: Mode list (Manual + hardware effects).
     - Center panel: Interactive LED strip preview for the active stick(s), individual LED selector + `同步所有灯珠`, RGB sliders, HEX input, quick color swatches.
     - Right/Bottom panel: Brightness slider, Speed slider, Direction toggle (`默认` / `反方向`), `应用` / `重置` / `恢复默认彩虹`, and behavior checkboxes (`关闭时最小化到托盘`, `开机应用后自动退出`).

---

## 6. Phase 0: Hardware Verification Gate (Before Full UI Build)

Because ASUS ROG B850 + G.Skill DDR5 (`F5-6000J2836G16G`) ENE registers have subtle hardware-specific details (exact PIIX4 port, per-stick SMBus addresses, LED count per stick, `R/B/G` vs `G/B/R` byte order, hardware flash-save behavior, and exact mode ID mapping for G.Skill modes), implementation **must begin with a CLI hardware probe** (`--probe`):
1. Acquire `SmbusPIIX4.bin` (official signed release from `namazso/PawnIO.Modules`).
2. Verify `PawnIO` opens, loads `SmbusPIIX4.bin`, and detects both DDR5 ENE controllers independently on the B850 SMBus without touching SPD/PMIC.
3. Dump each stick's ENE device name, config table, LED count, test independent per-stick pure Red / Green / Blue writes (with user visual confirmation), and map supported hardware mode IDs before finalizing the GUI.

---

## 7. What Is Left to the Builder

- Exact Rust crate selection (e.g., `windows` crate version, `tray-icon`, `eframe` vs native Win32/D2D, `serde`/`serde_json`, `libloading`).
- Exact UI visual styling, spacing, dark theme palette, and tray icon asset.
- Exact SMBus retry counts/delays during boot `--apply-silent` and error-message copy.
- Automated unit tests for `config`, `ene_dram` packet encoding, and `SmbusPIIX4` IOCTL buffer marshaling.
