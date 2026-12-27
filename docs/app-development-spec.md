# EwokOS 应用与包开发规范（Package Spec v1）

本文档是 EwokOS 原生应用生态的唯一开发与打包规范，定义基于标准 `package.json` 的统一包格式、四类实体模型（`app`、`widget`、`service`、`skill`）、目录结构、运行时加载机制、性能约束、安全边界以及远程包分发契约。

> **核心设计原则**
> 1. **统一 `package.json`，彻底废除 `nsh.json`**：无论纯 App、纯 Widget、纯 Service、纯 Skill 还是完整多实体产品，都只有根目录唯一的 `package.json`（扩展元数据统一位于 `"ewok"` 命名空间下），天然兼容 npm / Verdaccio / GitHub Packages 远程发布与安装。
> 2. **磁盘按产品聚合，运行时全局扁平**：源码与安装包按产品包聚合组织；系统扫描器将其中的 `entities[]` 拍平注册为全局唯一实体（`os.app.*`、`os.widget.*`、`os.service.*`、`os.skill.*`），彼此独立按需加载。
> 3. **与上游 `nsh` 升级完全解耦**：`desktop`（`ewokos/projects/nshdesk`）在自有适配层（`nsh/runtime` 与 `nsh/precompile`）内完成 `package.json` 解析，并向 `third_party/nsh` 传递内存态 `Bundle` / `Capabilities` / `MainWindowOptions` 对象，绝不依赖 `nsh` 内置的 `nsh.json` 读取器。未来升级 `third_party/nsh` 不会破坏 `package.json`。
> 4. **零运行时性能回退**：所有包在构建期通过 `nsh-precompile` 预编译为 QuickJS 字节码包 `bundle.nshb`；包内与共享模块使用真实文件系统相对路径，在 QuickJS 与宿主构建器中零额外拷贝、零额外进程开销。

---

## 1. 四类实体模型（Entity Taxonomy）

EwokOS 将应用能力严格划分为 **4 种封闭实体类型**：

| 类型 (`type`) | 实体 ID 前缀 | 职责与定位 | 生命周期与实例规则 | 是否有窗口 / UI |
| --- | --- | --- | --- | --- |
| **`app`** | `os.app.<Name>` | 完整应用窗口壳或系统 Shell（`role: "app" \| "shell"`），负责 `<Window>`、窗口布局、桌面图标与启动入口，组合内部的 `widget` 和 `service` | 每个用户应用运行在独立隔离的 OS 进程（`/bin/nsh --zygote` COW fork），随窗口关闭自动退出释放内存 | 是（独立 `<Window>`） |
| **`widget`** | `os.widget.<Name>` | 可嵌入、可复用的 UI 组件（也可通过 `standalone: true` + `window` 作为桌面独立小组件直接启动，如 `Weather`） | 可在任意 App、桌面 Shell、移动端卡片中多实例挂载；通过 `queryParams` / `stateParams` / `controlParams` 声明契约 | 是（组件级视图或独立小窗） |
| **`service`** | `os.service.<Name>` | 无窗口业务能力与状态/硬件桥接层（文件系统浏览、媒体播放控制、终端 PTY 会话、系统设置等） | 默认全会话单例（`singleton: true`），不依赖窗口；可被包内 Widget/App、跨应用 IPC、CLI、Agent 共用 | **否**（严格无 UI） |
| **`skill`** | `os.skill.<Name>` | 面向 AI Agent 与自动化工具的操作手册（标准 `SKILL.md`） | 纯声明式文档，**零代码加载、零进程、零内存开销** | 否 |

---

## 2. 统一 `package.json` 规范

每个包（位于 `/apps/<pkg>/package.json`，未来远程安装位于 `/data/packages/<scope>/<name>/package.json`）均遵循标准 npm `package.json` 顶层结构，并将 EwokOS 规范声明放在 `"ewok"` 命名空间内：

```json
{
  "name": "@ewok/music",
  "version": "1.0.0",
  "description": "Music player & audio visualizer for EwokOS",
  "files": [
    "app/",
    "service/",
    "widgets/",
    "skill/",
    "shared/",
    "assets/",
    "bundle.nshb"
  ],
  "dependencies": {},
  "engines": {
    "ewokos": ">=0.4.0",
    "nsh": ">=0.3.0"
  },
  "entities": [
    {
      "id": "os.service.Music",
      "type": "service",
      "name": "Music Service",
      "entry": "service/musicService.ts",
      "runtime": "hosted",
      "singleton": true,
      "description": "Audio library scanner and desk-audio subsurface playback controller",
      "capabilities": {
        "host": [
          "ewok.fs.list",
          "ewok.fs.read",
          "ewok.gpu.info",
          "ewok.subsurface.attach",
          "ewok.subsurface.cmd",
          "ewok.subsurface.status",
          "ewok.subsurface.detach",
          "ewok.lifecycle.setKeepAlive"
        ]
      },
      "actions": [
        { "key": "play", "description": "Start or resume playback" },
        { "key": "pause", "description": "Pause playback" },
        { "key": "selectTrack", "description": "Switch to a track by index or path" },
        { "key": "seek", "description": "Seek playback position in seconds" },
        { "key": "setVolume", "description": "Set output volume (0..100)" },
        { "key": "setVisualizer", "description": "Switch visualizer mode (spectrum/wave/aurora)" }
      ]
    },
    {
      "id": "os.widget.MusicPlayer",
      "type": "widget",
      "name": "Music Player Widget",
      "entry": "widgets/player/MusicPlayerWidget.tsx",
      "dependsOn": ["os.service.Music"],
      "queryParams": [
        { "key": "compact", "type": "boolean", "description": "Compact mobile/embedded layout" }
      ],
      "stateParams": [
        { "key": "playing", "type": "boolean" },
        { "key": "trackTitle", "type": "string" },
        { "key": "positionSec", "type": "number" },
        { "key": "volume", "type": "number" }
      ],
      "controlParams": [
        { "key": "togglePlay", "description": "Toggle play/pause" },
        { "key": "nextTrack", "description": "Skip to next track" },
        { "key": "prevTrack", "description": "Return to previous track" }
      ]
    },
    {
      "id": "os.app.Music",
      "type": "app",
      "shortId": "music",
      "name": "Music",
      "role": "app",
      "entry": "app/App.tsx",
      "icon": "music",
      "category": "media",
      "formFactors": ["desktop", "tablet", "mobile"],
      "orientation": "any",
      "launchMode": "singleInstance",
      "dockOrder": 20,
      "pinned": true,
      "accent": "#f43f5e",
      "dependsOn": ["os.service.Music", "os.widget.MusicPlayer"],
      "window": {
        "title": "Music — EwokOS Audio",
        "width": 1160,
        "height": 780,
        "minWidth": 360,
        "minHeight": 260
      },
      "capabilities": {
        "windows": true,
        "host": [
          "ewok.fs.list",
          "ewok.fs.read",
          "ewok.gpu.info",
          "ewok.window.setBackdrop",
          "ewok.subsurface.attach",
          "ewok.subsurface.cmd",
          "ewok.subsurface.status",
          "ewok.subsurface.detach",
          "ewok.state.save",
          "ewok.state.load",
          "ewok.lifecycle.setKeepAlive"
        ]
      }
    },
    {
      "id": "os.skill.Music",
      "type": "skill",
      "name": "music",
      "entry": "skill/SKILL.md",
      "description": "Browse local audio tracks, control playback, volume, and spectrum visualizer."
    }
  ]
}
```

### 2.1 顶层字段定义

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `name` | **是** | npm 兼容包名（建议 `@ewok/<pkg>` 或 `@scope/<pkg>`） |
| `version` | **是** | SemVer 版本号（如 `"1.0.0"`） |
| `dependencies` | 否 | 包级安装依赖（包名 → SemVer 范围），供远程安装器解析下载 |
| `engines` | 否 | 兼容的最低 `ewokos` / `nsh` 版本（标准 npm `engines` 字段） |
| `entities` | **是** | 实体声明数组（1 到 N 个，纯工具库包如 `@ewok/shared` 可为 `[]`），包内所有可发现能力均在此声明 |

### 2.2 实体公共字段（`entities[]`）

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `id` | **是** | 全局唯一实体 ID（`os.app.*`、`os.widget.*`、`os.service.*`、`os.skill.*`） |
| `type` | **是** | `"app" \| "widget" \| "service" \| "skill"` |
| `entry` | **是** | 相对包根目录的入口文件路径（如 `"app/App.tsx"`、`"widget/WeatherWidget.tsx"`、`"skill/SKILL.md"`） |
| `name` | 建议 | 展示名（`skill` 实体中应与 `SKILL.md` frontmatter 的 `name` 一致） |
| `description` | 建议 | 人类与 AI 可读的功能简述 |
| `dependsOn` | 否 | 运行时依赖的实体 ID 列表（可同包，也可跨包） |
| `capabilities` | 按需 | 默认拒绝（Default-Deny）；声明该实体需要的 `windows` 与 `host` 权限 |

### 2.3 四类实体专属字段

- **`app`**
  - `shortId`：短别名（如 `"music"`、`"finder"`），用于 Dock 匹配、CLI 快捷启动与日志。
  - `role`：`"app"`（默认）或 `"shell"`（受保护的系统桌面/移动 Shell，具备特权连接校验，不出现在普通应用列表）。
  - `icon` / `category` / `formFactors` / `orientation` / `launchMode` / `dockOrder` / `pinned` / `accent`：启动器与多形态展示元数据。
  - `hibernatable`：是否允许后台深度休眠（默认 `true`）。
  - `window`：主窗口默认几何参数（`title`、`width`、`height`、`minWidth`、`minHeight` 等），直接传给 `MainWindowOptions::from_json`。
- **`widget`**
  - `standalone`：若为 `true`，该 Widget 可脱离宿主 App 直接作为独立桌面小窗启动（如 `os.widget.Weather`），此时同时填写 `shortId`、`icon`、`window`、`capabilities` 等启动器字段。
  - `queryParams` / `stateParams` / `controlParams`：输入参数、公开状态、可控制动作契约。
- **`service`**
  - `singleton`：默认 `true`（全会话唯一实例）；显式 `false` 表示多会话服务。
  - `runtime`：`"hosted"`（默认，轻量服务，可在同进程或统一 Service Host 中托管）或 `"isolated"`（独立隔离进程）。
  - `actions`：无窗口服务暴露的标准动作列表（`{ key, description, params?, result? }`）。
- **`skill`**
  - 仅声明 `id`、`type: "skill"`、`name`、`entry`（指向 `SKILL.md`）与 `description`。**严禁**声明 `capabilities`、`window` 或可执行代码入口。

---

## 3. 分形目录结构约定（Route A 自相似规范）

EwokOS 采用 **分形实体目录结构（Fractal Entity Layout）**：
- 目录命名直接通过后缀区分实体类型：**`<name>/`（App）、`<name>-widget/`（Widget）、`<name>-service/`（Service）、`<name>-skill/`（Skill）**，**不再套一层多余的 `app/`、`widgets/`、`service/`、`skill/` 外壳目录**。
- 每个实体目录自带 `package.json` + 自身源码/文档，**放在 `/apps/` 顶层独立存在，与嵌套在某个 App / Widget 簇目录里面，内部结构完全自相似**：
  - 某个 App 可以**完全没有任何** `service`、`widget`、`skill`，只有 `package.json` + `App.tsx`；
  - 某个 `xx-service/`、`xx-widget/`、`xx-skill/` 可以单独放在 `/apps/` 顶层被全局复用，也可以直接放进某个 App 簇 `/apps/<app>/` 内聚打包；
  - 系统扫描器（`nsh/runtime`、`nsh-precompile`、`ewok` CLI）统一发现 **1 级 `/apps/<slug>/package.json`** 与 **2 级 `/apps/<cluster>/<sub-entity>/package.json`**，在注册表中全部拍平为平等的一等公民实体。

### 3.1 独立纯应用（无任何附属实体）
```text
apps/notes/
  package.json                 # 仅声明 os.app.Notes (entry: "Notes.tsx")
  Notes.tsx                    # 应用主窗口（标准大驼峰：<Name>.tsx）
  bundle.nshb                  # 构建期生成的 QuickJS 字节码包
```

### 3.2 应用簇（App 内聚组合子实体）
```text
apps/music/
  package.json                 # 声明 os.app.Music (entry: "Music.tsx")
  Music.tsx                    # 窗口壳 + 状态持久化 + 组合子实体
  bundle.nshb                  # 构建期生成的 QuickJS 字节码包
  assets/                      # 包内静态图片/资源（可选）
  music-service/
    package.json               # 声明 os.service.Music (entry: "MusicService.ts")
    MusicService.ts            # 无 UI 状态/业务/宿主 RPC 封装（标准大驼峰：<Name>Service.ts）
  music-player-widget/
    package.json               # 声明 os.widget.MusicPlayer (entry: "MusicPlayerWidget.tsx")
    MusicPlayerWidget.tsx      # 可嵌入 UI 组件（标准大驼峰：<Name>Widget.tsx）
  music-skill/
    package.json               # 声明 os.skill.Music (entry: "SKILL.md")
    SKILL.md                   # Agent 技能说明文档
```

### 3.3 顶层独立非 App 实体（纯 Widget / 纯 Service / 纯 Skill）
```text
apps/weather-widget/           # 独立桌面小组件（同样支持分形内嵌配套 service & skill）
  package.json                 # os.widget.Weather (standalone: true, entry: "WeatherWidget.tsx")
  WeatherWidget.tsx
  weather-service/             # package.json + WeatherService.ts
  weather-skill/               # package.json + SKILL.md

apps/ewokos-skill/             # 顶层独立 Skill
  package.json                 # os.skill.EwokOS (entry: "SKILL.md")
  SKILL.md
  references/
```

---

## 4. 模块路径与未来 `nsh` 升级兼容性

### 4.1 共享系统模块引用（真实相对路径）
系统公共库位于 `/apps/shared/`（`theme.ts`、`shell.ts`、`icons.ts`、`responsive.ts`、`state.ts`、`wallpapers.ts`、`AppIcon.tsx`、`ime.tsx`、`keyboard.tsx`、`entity.ts`）。

所有源码文件统一使用**真实的相对文件系统路径**导入共享库：
- 位于顶层实体根（如 `apps/music/Music.tsx`、`apps/weather-widget/WeatherWidget.tsx`）：`import { ... } from "../shared/theme";`
- 位于 2 级内嵌子实体（如 `apps/music/music-service/MusicService.ts`、`apps/music/music-player-widget/MusicPlayerWidget.tsx`）：`import { ... } from "../../shared/theme";`
- 同一簇内的同级引用（如 `music-player-widget/MusicPlayerWidget.tsx` 导入 `../music-service/MusicService`）与顶层独立存放时的相对路径**完全一致**。

**为什么必须这样写？**
1. 在宿主机 IDE / TypeScript / `nsh_bundler::bundle` 测试中，相对路径直接命中磁盘上的 `apps/shared/*.ts`，零临时目录拷贝、零 alias 魔术配置；
2. 在 EwokOS 运行时（QuickJS `normalize_chunk`）中，无论从 0 级、1 级还是 2 级子目录导入 `../shared/x`、`../../shared/x`、`../../../shared/x`，都会自动归一化为同一个 chunk ID `"../shared/x"`，**每个共享模块全包只编译与加载一次**，零重复内存占用。

### 4.2 未来升级上游 `nsh`（`third_party/nsh`）的隔离保证
- `nsh/precompile` 与 `nsh/runtime/src/tsx_loader.rs` 仅调用 `third_party/nsh` 的纯编译与数据结构 API（`nsh_bundler::compile_module`、`nsh_js::compile_chunk_bytecode`、`nsh_core::access::Capabilities::from_json_lenient`、`nsh_core::desktop::MainWindowOptions::from_json`）。
- **绝不**调用 `nsh` 内部扫描 `nsh.json` 的目录打包逻辑。
- 当入口文件位于子目录（如 `"app/App.tsx"`）时，预编译器与设备端加载器自动生成一行根入口 shim（`import "./app/App";`，约 20 字节），将包内全部源码以包相对路径注册为 QuickJS chunks。这样包内跨目录相对引用（如 `app/App.tsx` 导入 `../service/musicService` 和 `../widgets/player/MusicPlayerWidget`）在任何版本的 `nsh` QuickJS 加载器下都 100% 稳定工作。
- 对上游 `nsh` 的极少量补丁（目前仅 `patches/nsh/0001-term-resize-settle-anchor.patch`）统一收口在 `patches/nsh/`，升级时直接更新 `third_party/nsh` 子模块后运行 `make nsh-patches` 即可幂等重放。

---

## 5. 运行时服务与注册表 API

`/bin/nsh` 暴露以下发现与启动宿主接口：

- **`ewok.apps.list`**：扫描 `/apps/*/package.json`（加上原生 EwokOS X 应用与 `/etc/desk/apps.json`），提取所有可启动应用（`type: "app"` 及声明了 `standalone: true` 的 `type: "widget"`），支持按 `role` 与 `formFactor` 过滤。
- **`ewok.entities.list`**：扫描 `/apps/*/package.json`，返回全系统扁平化的实体注册表，涵盖全部 4 类实体（`app`、`widget`、`service`、`skill`），支持按 `type`、`package`、`id` 过滤，供 Shell、Finder、CLI 与 AI Agent 统一发现系统能力。
- **`ewok.sys.launch`**：按包路径（如 `/apps/music`）启动对应应用进程（通过 `/bin/nsh --zygote` COW fork 隔离进程）。

---

## 5.5 实体嵌套规范（`<Widget>` 与 `<Application>`）

跨包或同包嵌套统一通过共享组件 `apps/shared/embed.tsx` 提供的两个标准标签完成：

```tsx
import { Application, Widget } from "../../shared/embed";

// 嵌入 Widget（params 支持对象、Query String 或 JSON 字符串）
<Widget id="os.widget.Weather" params={{ scene: "rain", city: "上海" }} />
<Widget id="os.widget.Weather" params="scene=snow&city=东京" />

// 同级嵌入 Application（不创建嵌套 <Window>，直接内联渲染其主组件）
<Application id="os.app.Hello" params={{ tab: "controls" }} />
```

### 硬性约束（构建期与运行时双重拦截）
1. **层级单向原则（`widget` 严禁嵌套 `app`）**：
   - `app` → `<Widget />`：✅ 允许
   - `app` → `<Application />`：✅ 允许（同级嵌套）
   - `widget` → `<Widget />`：✅ 允许（同级嵌套）
   - `widget` → `<Application />`：❌ **严禁**（JS 渲染上下文栈、`Error().stack` 与 Rust `load_chunk` 宿主边界三重拒绝）
2. **严禁循环嵌套与循环引用**：
   - 运行时禁止任意自嵌或环状嵌套链（如 `A -> A`、`A -> B -> A`）；
   - 构建期（`nsh-precompile`）与加载期（`validate_entity_graph`）对全部 `package.json` 的 `dependsOn` 执行 DFS 环路与 `widget -> app` 校验，违规直接失败。
3. **独立运行与嵌入双模写法（`mountIfRoot`）**：
   - 所有可嵌入的 `widget` / `app` 入口默认导出纯组件（`export default function Xxx({ params })`）；
   - 需要像 `os.widget.Weather` 或 `os.app.Hello` 一样独立窗口运行时，使用 `mountIfRoot("<entityId>", () => <Window ...><Xxx /></Window>)`：作为根进程启动时自动挂载 `<Window>`，被 `<Widget>` / `<Application>` 嵌入时自动跳过，避免产生嵌套窗口。
   - **权限最小化**：嵌入实体运行在宿主进程 QuickJS VM 内，严格受限于宿主 `package.json` 声明的 `capabilities`，不可越权提权。
4. **强/弱依赖声明与缺失降级（兼顾开发者与使用者体验）**：
   - **构建期强依赖（`dependsOn`）**：声明的 `app` / `widget` / `service` 必须已存在；若缺失，`nsh-precompile` / `validate_entity_graph` 直接报错阻止打包，并提示若属可选依赖应迁至 `optionalDependsOn`。
   - **可选依赖（`optionalDependsOn`）**：允许目标包未安装；若已安装，依然强制校验 `widget -> app` 与防循环约束。
   - **运行时 UI 缺失展示（`<Widget>` / `<Application>`）**：绝不拖垮宿主进程。错误结构化为 `EmbedError.code`（`"not_found" | "policy_denied" | "cycle" | "type_mismatch" | "load_error"`）：
     - `not_found`（未安装/已移除）：默认展示中性柔和占位卡片（如 `Widget 暂不可用 · 未安装 os.widget.X`）并附带**「重试」**按钮（用户装回包后点击即可恢复，无需重启宿主）；
     - `policy_denied` / `cycle` / `type_mismatch`：展示醒目的 `Embed Blocked` 开发期诊断卡片；
     - 宿主可通过 `errorFallback={(err) => ...}` 自定义空态、引导安装或返回 `null` 静默隐藏可选挂件。
   - **跨包无 UI 服务（`tryLoadService` / `requireService`）**：通过 `apps/shared/entity.ts` 复用 `ext/svc.<id>.js` 动态通道按需加载；可选服务调用 `tryLoadService("os.service.X")` 在未安装时直接返回 `null` 优雅降级，强依赖调用 `requireService("os.service.X")` 抛出结构化 `ServiceError`。

---

## 5.6 实体状态与控制协议（WebOS 风格 `state` + `control` + `hosted[]`）

所有 App 与 Widget 均可通过 `apps/shared/control.ts` 提供的 `useEntityControl()` 向操作系统与 AI Agent 暴露实时状态与结构化控制动作，并自动形成递归嵌套的 **`hosted[]` 实例树**（例如 `os.app.Hello` 内嵌 `<Widget id="os.widget.Weather" region="weather" />`）：

```tsx
import { useEntityControl } from "../../shared/control";

const ctrl = useEntityControl({
  getState: () => ({ scene: svc.activeId(), city: current().city, temp: current().temp }),
  controlParams: [
    { key: "setScene", aliases: ["scene"], description: "Switch scene (sunny|rain|snow|night)" },
    { key: "setCity", aliases: ["city"], description: "Update displayed city" },
  ],
  control: (action, payload) => {
    if (action === "setCity") { /* ... */ return { ok: true, changed: true }; }
    return { ok: false, error: `unsupported action: ${action}` };
  },
});
// UI 点击改变状态后调用 ctrl.publishState() 实时同步快照
```

### 跨进程与嵌套路由规则（与 WebOS 一致）
1. **全局唯一 `instanceId`**：跨进程快照由 `/bin/nsh` 持久化于 `/tmp/nsh-ctrl/state.<pid>.json`，自动带进程前缀 `p<pid>:<entityId>#<seq>`（如 `p164:os.app.Hello#0`、`p164:os.widget.Weather#1`、`p170:os.widget.Weather#0`）。同一实体的独立窗口与内嵌实例天然隔离，互不串扰；按模糊 `entityId` 命中多个实例时返回 `ambiguous_target` 及 `candidates` 列表。
2. **三种控制路由方式**：
   - **直达叶子实例**：按 `instanceId` 直接控制任意嵌套 Widget（如 `p164:os.widget.Weather#1`）；
   - **显式宿主转子**：向宿主传 `targetWidget`（匹配 `instanceId` / `region` / `entityId` / 短名），返回 `{ ok, ..., widget: childResult }`；
   - **同名宿主优先、未匹配自动透传**：若宿主不声明该动作且恰好有一个嵌套子实体支持该动作，自动转发给该子实体；若有多个子实体支持，返回 `ambiguous_target`。
3. **乐观并发校验**：支持 `expectedRevision`，状态版本过旧时返回 `stale_state` 及最新 `revision` / `state`。
4. **CLI 与 Host Service 入口**：
   - CLI：`/bin/nsh --instances [entityId]`、`/bin/nsh --state <instanceId|entityId>`、`/bin/nsh --control <target> <action> [json] [--target-widget <w>] [--expected-revision <n>]`
   - Host Service（供 Shell / Agent App 调用）：`ewok.entity.instances`、`ewok.entity.state`、`ewok.entity.control`。

### 5.7 无 UI 作用域化实体绑定（`binding.json` + `useEntityBindings`）

任何 App 或复合 Widget 均可在不依赖 `Layout` 容器的前提下，以**严格递归作用域隔离**（“父实例只绑定 `self` 与直属 `children[]`”，多实例同屏零串台）的方式声明组件间自动联动：

- **声明式文件 `binding.json`**（推荐默认，放在对应 App/Widget 目录，支持 `binding.json` / `bindings.json` 自动发现，或在 `package.json` 实体项中显式指定 `"bindings": "binding.json"`）：
  ```json
  {
    "version": 1,
    "bindings": [
      {
        "id": "city-sync",
        "from": "weather.state.city",
        "to": "clock.control.setCity",
        "param": "city",
        "when": { "truthy": true },
        "syncInitial": true
      }
    ]
  }
  ```
  - 支持 `map`（多字段映射，含 `"$value"` 与 `"$state.<path>"`）、`params`（静态附加参数）、`when`（`defined`/`truthy`/`eq`/`neq`/`in`）、`debounceMs`、`throttleMs`、`fanOut`。
  - `nsh` JIT、构建期 `nsh-precompile`（`bundle.nshb`）及 `ewok pkg verify` 全链路自动校验并注入，挂载时零样板代码自动生效、卸载时自动销毁。
- **编程式 Hook `useEntityBindings`**（`apps/shared/bindings.ts`）：
  - 与 `binding.json` 共享同一套无 UI 引擎，额外支持 `filter`、`transform`（返回 `BINDING_SKIP` 跳过分发）、`pause()` / `resume()` / `syncNow()` / `getStats()` / `dispose()`。
  - 内置微任务合批、值去重、按目标实例隔离的因果路径防环（支持 `A <-> B` 双向往返联动与多跳环路抑制）及深度/单波次熔断保护。

---

## 6. 性能与工程硬性约束

1. **禁止将组件函数直接作为 `<Window>` 的函数子节点**：必须始终写 `<Window><App /></Window>`，**严禁**写 `<Window>{App}</Window>`。函数子节点会被 NSH 包装成响应式 `effect`，一旦在根视图读取主题/窗口信号，就会在每次主题切换时整棵重建、重复派生 `desk-audio` / `desk-video` / `desk-3d` / `/bin/shell` 子进程并泄漏定时器。
2. **所有副作用必须配对 `cleanup()`**：定时器（`setInterval`）、事件订阅（`host.on`）、Subsurface 挂载（`ewok.subsurface.attach` / `detach`）、终端 PTY 会话都必须在组件或服务销毁时清理，并加防重入保护。
3. **Subsurface 媒体/3D 引擎与服务解耦**：高帧率画面渲染（`desk-audio`、`desk-video`、`desk-3d`）通过对应的 `service/*Service.ts` 统一封装命令、状态轮询与清理逻辑，UI Widget 只消费细粒度响应式 signal，避免无关重绘。
4. **预编译字节码优先**：构建期通过 `nsh-precompile` 将每个可启动包编译为 `bundle.nshb`（`Strip::Source`），设备端启动直接加载 QuickJS 字节码，跳过 `oxc` 解析与编译。
5. **最小权限与零 `postinstall`**：每个实体仅声明实际调用的 `ewok.*` 能力；远程包安装严格禁止执行任意安装期脚本。

---

## 7. 远程包发布与安装（npm 兼容流程）

按本规范编写的包可直接发布到 npm Registry、GitHub Packages 或自建 Verdaccio：
1. 包内 `package.json` 遵循标准 npm 格式，顶层通过 `"entities"` 声明包内实体清单；
2. 纯 TSX/JS/Skill 包默认架构无关，发布前通过 `nsh-precompile`（或标准 JS bundler）产出可直接运行的字节码/JS 产物；
3. EwokOS 侧包管理器通过标准 HTTP Registry API 下载 `.tgz` → 校验完整性哈希与权限声明 → 解压到包目录 → 原子更新扁平实体注册表，即装即用。
