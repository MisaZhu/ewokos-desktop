# EwokOS 已安装应用与小组件使用指南

操作任意具体应用前，建议先执行 `ewok skill read <shortId>` 读取该应用自带的最新 `SKILL.md`，再用 `ewok app state <shortId> --json` 核对当前暴露的 `controlParams`。

---

## 1. 系统与效率应用

| 名称 | 实体 ID / shortId | 用途与常用操作 |
| --- | --- | --- |
| **EwokAgent** | `os.app.EwokAgent` (`ewok-agent`) | 原生本地 AI Agent（Cordis 核心，默认 DeepSeek）。配置位于 `/etc/desk/ewok-agent.json`（临时覆盖 `/tmp/ewok-agent.json`）。支持控制动作：`send`（`text=...`）、`newSession`、`cancel`、`reloadConfig`、`configure`（`apiKey=...`、`apiBase=...`、`model=...`、`proxy=...`）。 |
| **Terminal** | `os.app.Terminal` (`terminal`) | 原生 VT100/ANSI 终端（`/bin/shell`）。可通过 `ewok app open terminal` 启动，`ewok app state terminal --json` 查看会话状态与可用控制动作。 |
| **Finder** | `os.app.Finder` (`finder`) | 文件浏览器与应用启动器，浏览 EwokOS VFS 目录与文件内容。 |
| **Settings** | `os.app.Settings` (`settings`) | 系统设置：主题、壁纸、显示缩放、Wi-Fi、蓝牙、输入法与 Shell 模式（`desktop` / `desktop-mobile`）。 |
| **Hello** | `os.app.Hello` (`hello`) | 原生 UI 组件展示与嵌入 Widget 示例应用。 |

---

## 2. 媒体、3D 与视觉应用

| 名称 | 实体 ID / shortId | 用途 |
| --- | --- | --- |
| **Music** | `os.app.Music` (`music`) | 音频播放器与实时频谱可视化（基于 `desk-audio` Subsurface）。 |
| **Video** | `os.app.Video` (`video`) | 高帧率视频播放器（基于 `desk-video` 零拷贝交换链）。 |
| **Studio3d** | `os.app.Studio3d` (`studio3d`) | 实时 3D 展示工作台（基于 `desk-3d` Subsurface）。 |
| **Prism** | `os.app.Prism` (`prism`) | Desk Protocol v1.2 空间合成器工作室（模糊、变换、抓帧与 Portal 演示）。 |

---

## 3. 桌面小组件与系统 Shell

- **Weather**（`os.widget.Weather` / `weather`，位于 `/apps/weather-widget`）：独立桌面天气小组件，支持 `ewok widget open weather`、`ewok widget state weather --json`、`ewok widget control weather ...`。
- **仓库扩展包**（位于宿主机 `~/Documents/ewokos-apps/`，如 `@ewok/worldclock-widget` -> `os.widget.WorldClock` / `worldclock`、`@ewok/notes` -> `os.app.Notes` / `notes`）：通过 `ewok pkg search` 发现、`ewok install worldclock`（或 `@ewok/worldclock-widget`）安装，再用 `ewok widget open worldclock` 启动。
- **Desktop / DesktopMobile**（`os.app.Desktop` / `os.app.DesktopMobile`）：桌面与移动端系统 Shell，通过 `ewok desktop shell desktop|desktop-mobile` 切换。

---

## 4. 组合操作示例

```sh
# 1. 查看系统与桌面状态
ewok system info --json
ewok desktop info --json

# 2. 切换主题并打开天气小组件
ewok desktop theme list
ewok desktop theme set macos dark
ewok desktop theme set win11 light
ewok widget open weather

# 3. 打开终端并调整窗口位置与大小
ewok app open terminal
ewok window list --json
ewok window move <winId> 120 80
ewok window resize <winId> 820 520

# 4. 搜索并安装仓库里的世界时钟小组件与便签应用
ewok pkg search
ewok install worldclock
ewok widget open worldclock
ewok install notes
ewok app open notes
```
