---
name: ewokos-skill
description: Master guide for operating EwokOS, using & controlling installed apps/widgets, managing packages, and developing native NSH & C applications on EwokOS.
---

# EwokOS 系统操作、应用使用与应用开发总指南

本技能面向运行在 EwokOS 内的 AI Agent（如 `EwokAgent`）及外部自动化代理，说明如何：
1. 用 `/bin/ewok` CLI 控制系统、窗口、桌面、进程与软件包；
2. 发现、启动、查询与控制已安装的应用与小组件；
3. 按 Package Spec v1 规范开发、调试、打包并安装原生 NSH 应用/小组件/服务/技能，以及使用 `libdesk` + `libdui` 开发原生 C 应用与 Subsurface 引擎。

---

## 1. 核心架构速览

- **四类实体（Entity Taxonomy）**：EwokOS 所有软件均由 `package.json` 的 `entities[]` 声明为 4 种标准实体，采用 **Route A 分形目录 + 标准大驼峰文件名**规范（**不再套多余的 `app/`、`widgets/`、`service/`、`skill/` 外壳目录**）：
  - `app`（`os.app.<Name>`）：目录 `<name>/`，入口 `<Name>.tsx`；独立进程（`/bin/nsh --zygote` COW fork）、带 `<Window>` 的应用或桌面 Shell；可完全独立存在（零子实体），也可作为簇目录内嵌子实体；
  - `widget`（`os.widget.<Name>`）：目录 `<name>-widget/`，入口 `<Name>Widget.tsx`；可嵌入 UI 组件，声明 `"standalone": true` 时也可作为独立桌面小组件启动；
  - `service`（`os.service.<Name>`）：目录 `<name>-service/`，入口 `<Name>Service.ts`；无窗口业务逻辑或硬件桥接服务；
  - `skill`（`os.skill.<Name>`）：目录 `<name>-skill/`，入口 `SKILL.md`；面向 Agent 的操作手册（零运行时内存开销）。
- **分形自相似发现**：每个实体目录自带 `package.json`，**放在 `/apps/` 顶层独立存在**与**直接嵌套在某 App / Widget 簇目录（`/apps/<cluster>/`）里**，内部文件结构完全一致。`nsh`、`nsh-precompile` 与 `ewok` CLI 统一扫描 1 级和 2 级实体并在注册表拍平为全局一等公民。
- **配置与状态位置**：系统级配置位于 `/etc/desk/*.json`，运行时控制快照位于 `/tmp/nsh-ctrl/`。
- **结构化输出**：所有 `ewok` 查询命令都支持 `--json`，Agent 自动化时优先加 `--json` 以便精确解析。

---

## 2. 如何操作 EwokOS（`ewok` CLI 核心命令）

### 2.1 应用与小组件生命周期与控制
```sh
ewok app list --json                            # 列出所有已安装应用
ewok app open <id|shortId>                      # 启动应用（如 terminal、finder、settings）
ewok app instances --json                       # 列出正在运行的应用实例
ewok app state <id|instanceId> --json           # 读取应用实时状态与 controlParams
ewok app control <target> <action> k=v          # 控制运行中的应用（推荐 key=value 传参）
ewok app close <id|instanceId>                  # 关闭应用实例

ewok widget list --json                         # 列出已安装小组件
ewok widget open <id|shortId>                   # 启动独立小组件（如 weather、worldclock）
ewok widget instances --json                    # 列出运行中的小组件实例
ewok widget state <id|instanceId> --json        # 读取小组件实时状态
ewok widget control <target> <action> k=v       # 控制小组件
ewok widget close <id|instanceId>               # 关闭小组件
```

### 2.2 技能、窗口、桌面与系统信息
```sh
ewok skill list --json                          # 列出所有已安装技能
ewok skill read <id|pkg>                        # 读取指定应用/系统的 SKILL.md

ewok window list --json                         # 列出所有窗口（含 winId 与几何尺寸）
ewok window focus <winId>                       # 聚焦窗口
ewok window move <winId> <x> <y>                # 移动窗口
ewok window resize <winId> <w> <h>              # 调整窗口大小
ewok window minimize|maximize|restore|close <winId>

ewok desktop info --json                        # 屏幕、主题、窗口总览
ewok desktop theme list                         # 列出可用主题
ewok desktop theme set <name>                   # 切换主题
ewok desktop wallpaper list                     # 列出壁纸
ewok desktop wallpaper set <path>               # 切换壁纸
ewok desktop shell desktop|desktop-mobile       # 切换桌面 / 移动端 Shell

ewok system info --json                         # 系统版本、运行时长、包/实体统计
ewok system procs --json                        # 内核进程列表
ewok system display --json                      # 主显示器分辨率与缩放比
```

### 2.3 包管理（npm 兼容仓库）
```sh
ewok pkg list --json                            # 已安装包列表
ewok pkg search [query]                         # 搜索远程仓库中的包
ewok pkg info <pkg>                             # 查看远程包元数据
ewok pkg install <spec>                         # 安装远程包（支持短名如 worldclock / @ewok/worldclock-widget / os.widget.WorldClock 或本地 .tgz/目录）
ewok pkg update [pkg]                           # 更新包
ewok pkg uninstall <pkg>                        # 卸载包并关闭其窗口
ewok pkg verify                                 # 校验全部 package.json、binding.json 与实体依赖图
ewok pkg registry [get|set <url>|ping]          # 查看/设置/测试包仓库地址
```

> **EwokOS `/bin/shell` 注意事项**：原生 `/bin/shell` 语法精简，尽量每条命令独立执行，避免依赖 `||`、`&&`、`>>` 或复杂子 shell 嵌套；给 `ewok app/widget control` 传参优先使用 `key=value`（如 `text="你好"`、`city=Shanghai`）。

---

## 3. 如何使用已安装的应用与小组件（标准工作流）

当用户要求操作某个具体应用时，按以下 4 步即可零猜测完成：
1. **发现实体**：运行 `ewok app list --json` 或 `ewok widget list --json`（也可以直接用 `entity_list` 工具查看已运行实例）。
2. **先读对应技能**：运行 `ewok skill read <shortId>`（如 `ewok skill read settings`、`ewok skill read weather`、`ewok skill read terminal`）了解该应用支持哪些操作与参数。
3. **启动并读状态**：若未运行，先 `ewok app open <shortId>`（或 `ewok widget open <shortId>`），再通过 `ewok app state <shortId> --json` 查看当前 `state` 与 `controlParams`。
4. **执行控制**：调用 `ewok app control <shortId> <action> k=v`（或在 `EwokAgent` 中直接调用 `entity_control` 工具）并复查状态确认生效。

---

## 4. 如何开发一个 EwokOS 原生包（快速要点）

1. **分形目录与大驼峰文件命名规范**（严禁使用旧版 `nsh.json`，**不再额外套 `app/`、`widgets/`、`service/`、`skill/` 目录**）：
   - **纯独立 App**（无任何附属实体）：`apps/<name>/package.json` + `apps/<name>/<Name>.tsx`
   - **App 簇**（内聚组合子实体）：`apps/<name>/` 根放 `package.json` + `<Name>.tsx`，子实体直接平放为 `<sub-name>-service/`（`package.json` + `<SubName>Service.ts`）、`<sub-name>-widget/`（`package.json` + `<SubName>Widget.tsx`）、`<sub-name>-skill/`（`package.json` + `SKILL.md`）
   - **顶层独立非 App 实体**：`apps/<name>-widget/`（`package.json` + `<Name>Widget.tsx`，亦可继续内嵌 `<name>-service/`、`<name>-skill/`）、`apps/<name>-service/`（`package.json` + `<Name>Service.ts`）、`apps/<name>-skill/`（`package.json` + `SKILL.md`）
   - **共享库相对导入**：顶层入口文件导入 `"../shared/..."`，簇内 2 级子实体导入 `"../../shared/..."`；同簇兄弟引用如 `"../<name>-service/<Name>Service"` 与独立存放时完全一致。
2. **关键导入规则（必须遵守）**：
   - `mount`, `signal`, `cleanup`, `View`, `Text`, `Scroll`, `host` 来自 `"nsh"`；
   - `Button`, `Input` 等基础控件来自 `"nsh/base"`；
   - `Window` 来自 `"nsh/desktop"`，且必须写 `<Window ...><MyWidget /></Window>`（不要传函数 `{MyWidget}`）；
   - 调用底层系统能力统一使用 `await host.call("ewok.<service>", args)`（并在 `package.json` 的 `capabilities.host` 声明）。
3. **接入实体控制契约**：使用 `apps/shared/control` 的 `useEntityControl({ region, getState, controlParams, control })`，让应用天然支持 `ewok app state/control` 与 Agent 自动化操控。
4. **无 UI 作用域化组件联动（`binding.json` + `useEntityBindings`）**：
   - 不需要 `Layout` 容器即可把多个嵌套 `<Widget region="..." />` 自动联动，且严格按“父实例只绑 `self` 与直属 `children[]`”隔离（同屏多实例绝不串台、严禁把组件内部联动放到 `/etc/desk/`）；
   - **纯声明式（推荐默认）**：在对应 App 或复合 Widget 目录放 `binding.json`（或 `package.json` 实体项中写 `"bindings": "binding.json"`），运行时/预编译自动注入并随挂载/卸载生效清理；
   - **编程式**：需要 JS `transform`/`filter`（支持 `BINDING_SKIP`）或动态 `pause()`/`resume()` 时，在组件里调用 `apps/shared/bindings` 的 `useEntityBindings(rules, opts)`。完整模板见 `/apps/ewokos-skill/references/app-dev.md`。
5. **桌面独立小组件**：目录命名为 `<name>-widget/`，在 `package.json` 给 `widget` 实体设 `"standalone": true` 且入口为 `<Name>Widget.tsx`，窗口使用 `level="desktopIcon"` 并提供 `onPress`，`deskd` 会自动渲染悬浮拖拽条和关闭按钮。
6. **构建与同步**：内置应用在宿主机执行 `make deploy-apps`（热同步至镜像，自动调用 `nsh-precompile` 编译 `bundle.nshb`）；外置应用直接放在宿主机 `~/Documents/ewokos-apps/`（由 `ewok-registry.py` 托管在 `http://10.0.2.2:4873`）后在 EwokOS 内执行 `ewok install <name>` 即可安装。
7. **原生 `c` 与 `rust` 应用**：应用类型统一分为 `rust`、`nsh`、`c`：
   - **`c` 应用（机内 `/bin/tcc` 或宿主机 `bin/<app>/`）**：`tcc /tmp/app.c -o /bin/myapp -ldesk -ldui`（CLI 省略 `-ldesk -ldui`），在 `/etc/desk/apps.json` 添加 `"appType": "c", "native": true` 即可 `ewok app open <shortId>`；
   - **`rust` 应用（零 NSH 依赖）**：纯服务依赖 `rust/ewok-rt`，自绘 GUI 额外依赖 `rust/ewok-desk`，通过 `./scripts/build-rust-app.sh --target ewokos|linux --mode service|gui` 编译并在 `/etc/desk/apps.json` 或 `/apps/<slug>/package.json` 声明 `"appType": "rust"`（详见 `docs/native-rust-dev.md`）。

---

## 5. 深入参考文档（按需用 `read_file` 读取）

需要完整命令参数、代码模板或各应用详解时，直接读取以下参考文件：
- `/apps/ewokos-skill/references/cli.md` — `ewok` CLI 全部子命令、参数与排错指南
- `/apps/ewokos-skill/references/app-dev.md` — NSH `package.json` 完整字段、`binding.json` / `useEntityBindings` 组件联动模板、App/Widget/Service 最小代码模板与 `ewok.*` 宿主服务全清单
- `/apps/ewokos-skill/references/native-c-dev.md` — 原生 C 应用与 Subsurface 引擎开发指南（`libdesk`/`libdui` API、最小窗口模板、`Makefile` 交叉编译与 `etc/desk/apps.json` 注册）
- `/apps/ewokos-skill/references/apps-guide.md` — EwokOS 内置应用与小组件功能说明与常用控制方式
