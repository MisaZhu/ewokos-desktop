# EwokOS CLI 完整操作参考 (`/bin/ewok`)

`/bin/ewok` 是 EwokOS 的统一系统控制入口，支持人类可读表格和 `--json` 机器可读输出（`{ ok, data, meta }` / `{ ok: false, error }`）。运行 `ewok help --schema` 可输出完整的命令 JSON Schema。

---

## 1. 应用管理 (`ewok app`)

| 命令 | 说明 | 示例 |
| --- | --- | --- |
| `ewok app list [--json]` | 列出全部已安装应用 | `ewok app list --json` |
| `ewok app desc <id>` | 查看应用元数据、权限与依赖 | `ewok app desc terminal` |
| `ewok app deps <id>` | 查看依赖树 | `ewok app deps ewok-agent` |
| `ewok app open <id>` | 通过 Zygote 启动应用 | `ewok app open finder` |
| `ewok app instances [id] [--json]` | 列出正在运行的应用实例与 PID/winId | `ewok app instances --json` |
| `ewok app state <id\|instanceId> [--json]` | 读取状态快照、托管子组件与可用 `controlParams` | `ewok app state terminal --json` |
| `ewok app control <target> <action> [kv]` | 向运行中的应用发送控制动作 | `ewok app control ewok-agent send text="你好"` |
| `ewok app close <id\|instanceId>` | 关闭应用实例 | `ewok app close finder` |
| `ewok app install / update / uninstall` | `ewok pkg` 的应用别称 | `ewok app install @ewok/notes` |

**传参格式**（按推荐顺序）：
1. `key=value`：`ewok app control weather setCity city=Beijing`
2. `--key value`：`ewok app control weather setCity --city Beijing`
3. `-p '<json>'`：单层简单 JSON 字符串

---

## 2. 小组件、服务与技能 (`ewok widget` / `service` / `skill`)

- **小组件 (`ewok widget`)**：`list`、`desc <id>`、`deps <id>`、`open <id> [--force]`、`close <id|instanceId>`、`instances [id]`、`state <id|instanceId>`、`control <target> <action> [kv]`、`install`、`update`、`uninstall`。
  - 启动未声明 `standalone: true` 的小组件时可加 `--force` 强制预览。
- **服务 (`ewok service`)**：`list`、`desc <id>`、`deps <id>`、`install <spec>`、`uninstall <pkg>`。
- **技能 (`ewok skill`)**：
  - `ewok skill list [--json]` — 列出所有已安装技能
  - `ewok skill desc <id>` — 查看技能元数据
  - `ewok skill read <id>` — 直接输出 `SKILL.md` 全文（支持实体 ID、技能名或包目录名）

---

## 3. 窗口管理 (`ewok window`)

所有窗口操作统一委托给特权 Shell 与 `deskd`，支持普通应用窗口与桌面小组件窗口：
```sh
ewok window list [--all] [--json]       # --all 包含隐藏/系统层窗口
ewok window focus <winId>
ewok window move <winId> <x> <y>
ewok window resize <winId> <w> <h>
ewok window bounds <winId> [x y w h]    # 缺省参数时查询当前几何边界
ewok window minimize <winId>
ewok window maximize <winId>
ewok window restore <winId>
ewok window close <winId>
```

---

## 4. 桌面与系统 (`ewok desktop` / `ewok system`)

```sh
ewok desktop info --json
ewok desktop theme list
ewok desktop theme get
ewok desktop theme set <theme-id> [light|dark|glass|glass-light|solid]  # 动态扫描 /etc/desk/themes/*.json 并切换风格
ewok desktop wallpaper list
ewok desktop wallpaper set <path>       # 如 /usr/system/wallpapers/xxx.jpg
ewok desktop shell desktop              # 桌面模式
ewok desktop shell desktop-mobile       # 移动端模式

ewok system info --json                 # 版本、运行时长、包/实体数、运行中实例数
ewok system procs --json                # 完整内核进程表（通过 SYS_GET_PROCS）
ewok system display --json              # 主屏逻辑/物理尺寸与 HiDPI scale
```

---

## 5. 包管理 (`ewok pkg`)

```sh
ewok pkg registry get                   # 查看当前仓库 URL（如 http://10.0.2.2:4873）
ewok pkg registry set <url>             # 切换包仓库地址（保存到 /etc/desk/pkg.json）
ewok pkg registry ping                  # 检测仓库连通性
ewok pkg search [query]                 # 搜索可用包
ewok pkg info <pkg>                     # 查看版本与实体信息
ewok pkg install <spec>                 # 从仓库（支持短名/实体ID/@scope/pkg）、本地 .tgz 或分形目录安装，自动校验簇内全部子实体与依赖
ewok pkg update [pkg]                   # 升级顶层包（不重复请求簇内子实体）
ewok pkg uninstall <pkg> [--force]      # 卸载包或整个簇，自动关闭子树内所有运行窗口
ewok pkg outdated                       # 检查顶层已安装包是否有更新
ewok pkg verify                         # 扫描 1/2 级全部分形 package.json 并校验入口文件与依赖图
```

---

## 6. 常见排错提示

- **`not_controllable`**：目标应用未调用 `useEntityControl`，但仍可通过 `ewok app state` 查看基础窗口信息并通过 `ewok window ...` 控制窗口。
- **`ambiguous_target`**：同类实体有多个运行实例，先用 `ewok app instances --json` 拿到精确 `instanceId`（如 `p172:os.app.Terminal#0`）再传给 `state` / `control` / `close`。
- **配置文件路径**：
  - 主题配置：`/etc/desk/theme.json`、`/etc/desk/themes/*.json`
  - Shell 模式：`/etc/desk/session.json`、`/etc/desk/shell.json`
  - 包仓库配置：`/etc/desk/pkg.json`
  - EwokAgent 配置：`/etc/desk/ewok-agent.json`（临时覆盖：`/tmp/ewok-agent.json`）
