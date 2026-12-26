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

- **四类实体（Entity Taxonomy）**：EwokOS 所有软件都由根目录 `package.json` 的 `entities[]` 声明为 4 种实体：
  - `app`（`os.app.<Name>`）：独立进程（`/bin/nsh --zygote` COW fork）、带 `<Window>` 的应用或桌面 Shell；
  - `widget`（`os.widget.<Name>`）：可嵌入 UI 组件，声明 `"standalone": true` 时也可作为独立桌面小组件启动；
  - `service`（`os.service.<Name>`）：无窗口业务逻辑或硬件桥接服务；
  - `skill`（`os.skill.<Name>`）：面向 Agent 的 `SKILL.md` 操作手册（零运行时内存开销）。
- **包目录位置**：内置包位于 `/apps/<pkg>/`，通过 `ewok pkg install` 安装的包位于 `/apps/` 或用户包目录；系统级配置位于 `/etc/desk/*.json`，运行时控制快照位于 `/tmp/nsh-ctrl/`。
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
ewok pkg install <spec>                         # 安装远程包（如 @ewok/worldclock）或本地 .tgz/目录
ewok pkg update [pkg]                           # 更新包
ewok pkg uninstall <pkg>                        # 卸载包并关闭其窗口
ewok pkg verify                                 # 校验全部 package.json 与实体依赖图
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

1. **目录结构**（放在 `apps/<pkg>/`）：
   - `package.json`（唯一清单，严禁使用旧版 `nsh.json`）
   - `app/App.tsx`（完整应用窗口壳）
   - `widgets/<name>/<Name>Widget.tsx`（可复用或独立 UI 组件）
   - `service/<name>Service.ts`（无 UI 业务逻辑与宿主服务封装）
   - `skill/SKILL.md`（给 Agent 阅读的操作手册）
2. **关键导入规则（必须遵守）**：
   - `mount`, `signal`, `cleanup`, `View`, `Text`, `Scroll`, `host` 来自 `"nsh"`；
   - `Button`, `Input` 等基础控件来自 `"nsh/base"`；
   - `Window` 来自 `"nsh/desktop"`，且必须写 `<Window ...><MyWidget /></Window>`（不要传函数 `{MyWidget}`）；
   - 调用底层系统能力统一使用 `await host.call("ewok.<service>", args)`（并在 `package.json` 的 `capabilities.host` 声明）。
3. **接入实体控制契约**：使用 `apps/shared/control` 的 `useEntityControl({ region, getState, controlParams, control })`，让应用天然支持 `ewok app state/control` 与 Agent 自动化操控。
4. **桌面独立小组件**：在 `package.json` 给 `widget` 实体设 `"standalone": true`，窗口使用 `level="desktopIcon"` 并提供 `onPress`，`deskd` 会自动渲染悬浮拖拽条和关闭按钮。
5. **构建与同步**：宿主机执行 `make deploy-apps`（热同步至镜像，自动调用 `nsh-precompile` 编译 `bundle.nshb`），或打包发布至 npm 仓库后在 EwokOS 内 `ewok pkg install @ewok/<name>`。
6. **原生 C 应用（机内 `/bin/tcc` 或宿主机 `native/<app>/`）**：需要直接调用内核系统调用、硬件 `/dev/g2d` 或高性能原生渲染时，使用 `libdesk` + `libdui` 编写原生 C 应用：
   - **机内直接编译运行**：`tcc /tmp/app.c -o /bin/myapp -ldesk -ldui`（CLI 程序省略 `-ldesk -ldui`），在 `/etc/desk/apps.json` 添加 `"native": true` 条目后即可 `ewok app open <shortId>`；
   - **宿主机发行构建**：放在 `native/<app>/` 并经 `make ewokos && make deploy-image` 用 `aarch64-none-elf-gcc -O3` 交叉编译打包。

---

## 5. 深入参考文档（按需用 `read_file` 读取）

需要完整命令参数、代码模板或各应用详解时，直接读取以下参考文件：
- `/apps/ewokos-skill/skill/references/cli.md` — `ewok` CLI 全部子命令、参数与排错指南
- `/apps/ewokos-skill/skill/references/app-dev.md` — NSH `package.json` 完整字段、App/Widget/Service 最小代码模板与 `ewok.*` 宿主服务全清单
- `/apps/ewokos-skill/skill/references/native-c-dev.md` — 原生 C 应用与 Subsurface 引擎开发指南（`libdesk`/`libdui` API、最小窗口模板、`Makefile` 交叉编译与 `deploy/apps.json` 注册）
- `/apps/ewokos-skill/skill/references/apps-guide.md` — EwokOS 内置应用与小组件功能说明与常用控制方式
