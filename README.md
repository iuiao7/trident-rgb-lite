# TridentRGB Lite

轻量级、绿色免安装的 Windows DDR5 内存条与华硕主板 Aura 灯光控制工具，用于替代体积与资源占用较大的 `G.Skill Trident Z Lighting Control` 与 `ENE_DRAM_RGB_AIO`。

通过系统已安装的 **PawnIO** 驱动与官方签名模块 `SmbusPIIX4.bin` 直接控制 AMD 主板 SMBus 上的 ENE DDR5 内存灯光，并通过标准 USB HID 接口（`0x0B05:0x19AF`）轻量同步华硕主板板载灯区与 5V ARGB 接口。

## 特性

- **零芝奇依赖、绿色便携**：配置保存在同级目录 `config.json`，打包后仅包含主程序、`SmbusPIIX4.bin` 与 `PawnIOLib.dll`。
- **极低资源占用**：
  - 托盘常驻采用纯 Win32 消息循环（约几 MB 内存、平时 0% CPU），打开界面时才按需加载 `eframe`/`egui`，关闭后释放界面资源。
  - 支持“开机应用后自动退出”模式（0 MB 常驻）。
- **双条内存 + 主板 Aura 独立控制与同步**：支持两条内存与 `主板 & ARGB` 分开设置，也支持一键 `同步两条内存` 与 `同步主板与 ARGB`（单次下发，发完即停 ~0% CPU）。
- **完整基础灯效**：支持 `手动 (逐灯珠)`、静态、呼吸、同步闪烁、循环、彩虹、呼吸彩虹、彗星、彗星彩虹、闪烁、闪烁彩虹、波浪、溜溜球、星空等内置灯效，支持 `同步所有灯珠`、RGB/HEX 调色、快捷色板、4 套配置预设与全局 `一键关灯 (LED OFF)`。
- **无弹窗开机自启 & 睡眠唤醒恢复**：通过 Windows 计划任务（最高权限登录触发）静默自启；托盘常驻模式下监听 `WM_POWERBROADCAST` 唤醒自动补刷灯效。
- **总线并发安全**：读写 SMBus 均持有 `Global\Access_SMBUS.HTP.Method` 互斥锁并避开 DDR5 SPD/PMIC 地址范围（`0x48..=0x57`）。

## 运行环境与前提

- **已实测硬件**：ASUS `ROG STRIX B850-G GAMING WIFI S`（AMD AM5 PIIX4 SMBus `0x1022:0x790B`）+ 2 × G.Skill DDR5（`AUDA0-E6K5-0101`，`0x71` / `0x73`，每条 8 颗灯珠）。
- **驱动前提**：系统需已安装并运行 [PawnIO](https://pawnio.eu/)（本工具不打包安装内核驱动，仅随附官方签名的 `SmbusPIIX4.bin`）。
- **权限**：访问 `PawnIO` 需要管理员权限；交互启动会请求 UAC 授权，开机自启通过计划任务静默执行。

## 构建与打包

需要已安装 Rust MSVC 工具链：

```powershell
# 运行单元测试
cargo test

# 编译 Release 并组装绿色便携包到 ./dist
.\scripts\package-dist.ps1
```

## 诊断命令行参数

```powershell
# 探测 PIIX4 总线与 ENE DDR5 内存条（输出同时写入 probe-report.txt）
.\dist\TridentRgbLite.exe --probe

# 单条测试纯色输出（stick_idx 从 0 开始）
.\dist\TridentRgbLite.exe --test-color 0 255 0 0 rbg

# 单条测试内置灯效编号（0..=14）
.\dist\TridentRgbLite.exe --test-mode 0 5

# 测试华硕主板 Aura USB 静态纯色输出
.\dist\TridentRgbLite.exe --test-mobo 0 180 255
```

> **提示**：如需接管华硕主板 `0x0B05:0x19AF` 控制器，请在 BIOS 中关闭「Windows 动态照明接管」并确保未运行奥创灯光服务。

## 致谢

- [namazso/PawnIO](https://github.com/namazso/PawnIO) 与 [PawnIO.Modules](https://github.com/namazso/PawnIO.Modules)（`assets/SmbusPIIX4.bin` 官方签名模块，LGPL-2.1-or-later）
- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB) ENE SMBus 控制器协议参考
