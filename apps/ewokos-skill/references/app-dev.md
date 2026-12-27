# EwokOS 原生包与应用开发参考（Package Spec v1 / NSH）

EwokOS 原生应用使用 TypeScript / TSX 编写，运行在纯原生 `/bin/nsh`（QuickJS-NG + Rust 布局/渲染引擎）之上，统一使用根目录 `package.json`（废除旧版 `nsh.json`）。

---

## 1. 分形目录结构（Route A 自相似规范）

每个实体直接按后缀命名目录：**`<name>/`（App）、`<name>-widget/`（Widget）、`<name>-service/`（Service）、`<name>-skill/`（Skill）**，**不再套一层多余的 `app/`、`widgets/`、`service/`、`skill/` 外壳目录**。每个实体目录自带 `package.json`，既可以放在 `/apps/` 顶层独立存在，也可以嵌套在某个 App / Widget 簇目录里：

```text
# 1) 纯应用（没有任何 service/widget/skill）
apps/notes/
├── package.json                  # 声明 os.app.Notes (entry: "Notes.tsx")
└── Notes.tsx                     # 标准大驼峰：<Name>.tsx

# 2) 应用簇（App 内聚组合子实体）
apps/my-app/
├── package.json                  # 声明 os.app.MyApp (entry: "MyApp.tsx"，可选 "bindings": "binding.json")
├── binding.json                  # 可选：声明该 App 内部 self 与直属子 Widget 之间的无 UI 联动规则
├── MyApp.tsx                     # App 实体入口（完整窗口应用）
├── my-app-service/
│   ├── package.json              # 声明 os.service.MyApp (entry: "MyAppService.ts")
│   └── MyAppService.ts           # Service 实体（纯无 UI 逻辑与宿主调用）
├── my-app-widget/
│   ├── package.json              # 声明 os.widget.MyApp (entry: "MyAppWidget.tsx")
│   └── MyAppWidget.tsx           # Widget 实体（可嵌入或独立桌面小组件）
├── my-app-skill/
│   ├── package.json              # 声明 os.skill.MyApp (entry: "SKILL.md")
│   └── SKILL.md                  # Skill 实体（给 Agent 阅读的操作手册）
└── assets/                       # 可选图片/SVG 资源

# 3) 顶层独立非 App 实体（纯 Widget / 纯 Service / 纯 Skill）
apps/weather-widget/              # package.json (standalone: true) + WeatherWidget.tsx + weather-service/ + weather-skill/
apps/ewokos-skill/                # package.json + SKILL.md + references/
```

> **簇内维护 vs 簇外复用（完全等价）**：任何 `*-service/`、`*-widget/`、`*-skill/` 放在 App 簇内便于就近维护、移到 `/apps/` 顶层便于跨应用复用，且内部文件结构零改动。系统扫描器（`ewok` CLI、`nsh`、`nsh-precompile`）统一识别 1 级独立实体与 2 级簇内实体；编译器与运行时均自动进行跨目录相对导入传递收集（BFS），无论是簇内独立启动的 `standalone` Widget、顶层独立 App/Widget/Service，还是混合引用顶层共享 Service 的簇内应用，都能直接编译、嵌入与独立运行。

---

## 2. 四类实体 `package.json` 最小模板（分形自相似）

每个实体目录自带独立的 `package.json`，且入口文件采用**标准大驼峰命名**：
- App (`os.app.<Name>`) → `<Name>.tsx`
- Widget (`os.widget.<Name>`) → `<Name>Widget.tsx`
- Service (`os.service.<Name>`) → `<Name>Service.ts`
- Skill (`os.skill.<Name>`) → `SKILL.md`

### 2.1 纯独立 App（零附属子实体：`apps/notes/package.json`）
```json
{
  "name": "@ewok/notes",
  "version": "1.0.0",
  "description": "Lightweight Sticky Notes App for EwokOS",
  "license": "MIT",
  "entities": [
    {
      "id": "os.app.Notes",
      "type": "app",
      "shortId": "notes",
      "name": "Notes",
      "role": "app",
      "entry": "Notes.tsx",
      "window": { "title": "Notes", "width": 420, "height": 360 },
      "capabilities": { "windows": true }
    }
  ]
}
```

### 2.2 App 簇及其内嵌子实体（每个子实体各自独立 `package.json`）
1. **簇根 App**（`apps/my-app/package.json`，入口 `MyApp.tsx`）：
```json
{
  "name": "@ewok/my-app",
  "version": "1.0.0",
  "description": "Example EwokOS native app",
  "license": "MIT",
  "entities": [
    {
      "id": "os.app.MyApp",
      "type": "app",
      "shortId": "my-app",
      "name": "MyApp",
      "role": "app",
      "entry": "MyApp.tsx",
      "icon": "hello",
      "category": "utilities",
      "formFactors": ["desktop", "tablet", "mobile"],
      "launchMode": "singleInstance",
      "dockOrder": 20,
      "pinned": false,
      "accent": "#3b82f6",
      "dependsOn": ["os.service.MyApp", "os.widget.MyApp"],
      "window": { "title": "MyApp", "width": 640, "height": 480, "minWidth": 360, "minHeight": 300 },
      "capabilities": {
        "windows": true,
        "host": ["ewok.fs.read", "ewok.fs.write", "ewok.window.setBackdrop", "ewok.state.save", "ewok.state.load"]
      }
    }
  ]
}
```
2. **Service 子实体**（`apps/my-app/my-app-service/package.json`，入口 `MyAppService.ts`；也可独立放到 `apps/my-app-service/`）：
```json
{
  "name": "@ewok/my-app-service",
  "version": "1.0.0",
  "license": "MIT",
  "entities": [
    {
      "id": "os.service.MyApp",
      "type": "service",
      "name": "MyApp Service",
      "entry": "MyAppService.ts",
      "runtime": "hosted",
      "singleton": true,
      "capabilities": { "host": ["ewok.fs.read", "ewok.fs.write"] }
    }
  ]
}
```
3. **Widget 子实体**（`apps/my-app/my-app-widget/package.json`，入口 `MyAppWidget.tsx`；也可独立放到 `apps/my-app-widget/`）：
```json
{
  "name": "@ewok/my-app-widget",
  "version": "1.0.0",
  "license": "MIT",
  "entities": [
    {
      "id": "os.widget.MyApp",
      "type": "widget",
      "name": "MyApp Widget",
      "entry": "MyAppWidget.tsx",
      "dependsOn": ["os.service.MyApp"],
      "stateParams": [{ "key": "count", "type": "number" }],
      "controlParams": [{ "key": "increment", "description": "Increment counter" }]
    }
  ]
}
```
4. **Skill 子实体**（`apps/my-app/my-app-skill/package.json`，入口 `SKILL.md`；也可独立放到 `apps/my-app-skill/`）：
```json
{
  "name": "@ewok/my-app-skill",
  "version": "1.0.0",
  "license": "MIT",
  "entities": [
    {
      "id": "os.skill.MyApp",
      "type": "skill",
      "name": "my-app",
      "entry": "SKILL.md",
      "description": "Operate MyApp via ewok CLI."
    }
  ]
}
```

### 2.3 顶层独立桌面小组件（`apps/worldclock-widget/package.json`）
```json
{
  "name": "@ewok/worldclock-widget",
  "version": "1.0.2",
  "description": "World Clock Desktop Widget for EwokOS",
  "license": "MIT",
  "entities": [
    {
      "id": "os.widget.WorldClock",
      "type": "widget",
      "shortId": "worldclock",
      "name": "World Clock",
      "standalone": true,
      "entry": "WorldClockWidget.tsx",
      "window": { "title": "World Clock", "width": 260, "height": 156 },
      "capabilities": { "windows": true, "host": ["ewok.window.setBackdrop"] }
    }
  ]
}
```
桌面小组件挂载 `<Window>` 时请设置 `level="desktopIcon"` 并绑定 `onPress`，`deskd` 会自动提供悬浮拖拽条与关闭按钮。如需配套服务或技能文档，直接在该小组件目录下放 `worldclock-service/` 或 `worldclock-skill/` 即可。

---

## 3. NSH TSX 编码与模块导入规范（避坑清单）

1. **正确导入来源与相对路径**：
   - `import { mount, signal, cleanup, View, Text, Scroll, Image, host } from "nsh";`
   - `import { Button, Input } from "nsh/base";`
   - `import { Window } from "nsh/desktop";`
   - 共享库位于 `apps/shared/`（`theme`、`responsive`、`control`、`bindings`、`state`、`embed`、`icons` 等）：
     - **顶层入口**（如 `apps/my-app/MyApp.tsx`、`apps/worldclock-widget/WorldClockWidget.tsx`）：`import { ... } from "../shared/control";`
     - **簇内 2 级子实体**（如 `apps/my-app/my-app-widget/MyAppWidget.tsx`、`apps/my-app/my-app-service/MyAppService.ts`）：`import { ... } from "../../shared/theme";`
     - **同簇同级引用**（如 `my-app-widget/MyAppWidget.tsx` 引用 `../my-app-service/MyAppService`）：与独立移到 `/apps/` 顶层时路径完全一致。
2. **`<Window>` 子节点写法**：必须写 `<Window ...><MyWidget /></Window>`，**绝不要**写 `<Window>{MyWidget}</Window>`。
3. **响应式更新**：使用 `signal()` + 视图内函数插槽 `{() => { const t = tok(); ... }}`；清理定时器/连接必须放在 `cleanup(() => ...)` 中。
4. **宿主调用**：一律使用 `await host.call<T>("ewok.<service>", args)`，且每个用到的 `ewok.*` 必须在 `package.json` 的 `capabilities.host` 声明。
5. **写入沙箱**：`ewok.fs.write` 仅允许写入 `/etc/desk/` 和 `/tmp/`（单文件上限 256 KiB，禁止 `..` 路径穿越）。
6. **实体控制接入**：
```tsx
const ctrl = useEntityControl({
  region: props.region,
  getState: () => ({ count: count() }),
  controlParams: [{ key: "increment", description: "Increase count by 1" }],
  control: (action, payload) => {
    if (action === "increment") {
      count.set(count() + Number(payload.step ?? 1));
      ctrl.publishState();
      return { ok: true, changed: true };
    }
    return { ok: false, error: `unsupported action '${action}'` };
  },
});
```

7. **无 UI 作用域化实体绑定（`binding.json` + `useEntityBindings`）**：
   - **设计原则（必须遵守）**：
     - 无需任何 `Layout` 容器即可让多个子 `<Widget>` 自动通信；
     - 规则归属于“组合这组子组件的 App 或复合 Widget 本身”（随包发布，**不要**把组件内部联动写入 `/etc/desk/`）；
     - **严格作用域隔离**：每一层的规则只解析 `self`（当前组件实例自身）和当前实例的**直属子组件 `children[]`**（按 `region` → `entityId` → 唯一短名后缀匹配），同屏挂载多个相同复合 Widget 时 100% 隔离、互不串台；
     - 同一包目录只保留 `binding.json` 或 `bindings.json` 其中之一（若多实体共存，可在 `package.json` 对应实体项显式指定 `"bindings": "foo.binding.json"`，路径必须为包内安全相对路径，禁止 `..`）；
     - 所有被绑定的组件需调用 `useEntityControl(...)`，状态变化后调用 `ctrl.publishState()` 即可自动触发下游绑定。

   - **方式 A：纯声明式 `binding.json`（推荐默认，零样板代码）**
     放在 App 或复合 Widget 同目录（即使父 App 自己没调 `useEntityControl`，只要渲染了带 `region` 的子 `<Widget>` 也会自动生效，并支持异步子组件懒挂载自动 `syncInitial`）：
```json
{
  "version": 1,
  "bindings": [
    {
      "id": "weather-to-clock",
      "from": "weather.state.city",
      "to": "clock.control.setCity",
      "param": "city",
      "when": { "truthy": true },
      "syncInitial": true
    },
    {
      "id": "multi-field-map",
      "from": "picker.state",
      "to": "summary.control.setSummary",
      "map": { "city": "city", "code": "meta.code", "raw": "$value" },
      "params": { "source": "picker" },
      "debounceMs": 50
    },
    {
      "id": "child-to-parent-blackbox",
      "from": "clock.state.city",
      "to": "self.control.syncCity",
      "param": "city"
    }
  ]
}
```
     支持字段：`id`、`enabled`、`from`（`<target>.state` 或 `<target>.state.<path>`）、`to`（`<target>.control.<action>`）、`param`、`params`、`map`（支持 `"$value"` 与 `"$state.<path>"`）、`when`（`defined`/`truthy`/`eq`/`neq`/`in`）、`syncInitial`（默认 `true`）、`skipUndefined`（默认 `true`）、`fanOut`（默认 `false`，命中多个同 `entityId` 子组件时默认报 `ambiguous_target` 而非误派发）、`debounceMs`、`throttleMs`。

   - **方式 B：编程式 `useEntityBindings`（需要 JS 转换/过滤或动态控制时）**
     与 `binding.json` 共用同一无 UI 引擎，组件卸载时自动 `cleanup`；内置按目标隔离的因果路径防环，可直接写 `A <-> B` 往返双向绑定而不会死循环：
```tsx
import { BINDING_SKIP, useEntityBindings } from "../shared/bindings";

const bindings = useEntityBindings(
  [
    {
      id: "bi-a-to-b",
      from: "left.state.city",
      to: "right.control.setCity",
      param: "city",
      filter: (v) => typeof v === "string" && v.length > 0,
      transform: (v) => (v === "BLOCKED" ? BINDING_SKIP : String(v).trim()),
    },
    {
      id: "bi-b-to-a",
      from: "right.state.city",
      to: "left.control.setCity",
      param: "city",
    },
  ],
  {
    onError: (err) => console.warn(err.code, err.ruleId, err.message),
  },
);
// 可选运行期控制：bindings.pause() / bindings.resume() / bindings.syncNow() / bindings.getStats()
```

   - **校验与热更新**：`ewok pkg verify`、`nsh` 与 `nsh-precompile` 均会自动校验 `binding.json` 语法、端点格式、路径安全及显式 `os.*` 实体的 `stateParams`/`controlParams` 契约；修改 `binding.json` 会自动使旧 `bundle.nshb` 失效。

---

## 4. `ewok.*` 宿主服务全清单

| 分组 | 服务名 | 用途 |
| --- | --- | --- |
| 文件系统 | `ewok.fs.list` / `ewok.fs.read` / `ewok.fs.write` | 目录列举、读文件、写 `/etc/desk/` 与 `/tmp/` |
| 网络与流 | `ewok.net.info` / `ewok.net.probe` / `ewok.net.fetch` | 网络状态、TCP 探活、HTTP/HTTPS 请求（支持自定义 `headers`、`proxy`、chunked） |
| 流式通信 | `ewok.sse.{open,poll,close}` / `ewok.ws.{connect,send,poll,close}` | 非阻塞 GET/POST HTTP/HTTPS SSE 与 WebSocket |
| 系统与进程 | `ewok.sys.launch` / `ewok.sys.exec` / `ewok.runtime.info` / `ewok.gpu.info` | 启动包或二进制、执行 `/bin/shell -c`、运行时与 GPU 信息 |
| 实体协作 | `ewok.apps.list` / `ewok.entities.list` / `ewok.entity.{instances,state,control,publishState,controlReply}` | 发现与跨进程读写/控制所有运行中的 App/Widget |
| 窗口与桌面 | `ewok.window.*` / `ewok.wm.*` / `ewok.display.*` / `ewok.theme.*` / `ewok.session.*` | 窗口背景/几何/策略、显示器缩放、主题、Shell 切换 |
| 终端与媒体 | `ewok.term.{spawn,write,resize,close}` / `ewok.subsurface.{attach,cmd,status,detach}` | 原生 PTY 终端与零拷贝音视频/3D 子表面 |
| 状态与无线 | `ewok.state.{save,load}` / `ewok.lifecycle.setKeepAlive` / `ewok.wifi.*` / `ewok.bt.*` | 休眠状态持久化、保活、Wi-Fi 与蓝牙控制 |

---

## 5. 构建、测试与分发流程

- **本地预编译校验**（宿主机）：`./target/release/nsh-precompile apps /tmp/test-nshb`
- **热同步到现有镜像**（宿主机，<0.5s）：`make deploy-apps`（或 `./scripts/sync-image-apps.sh build/deploy/root_aarch64-desk.img`）
- **完整构建镜像**（宿主机）：`make deploy-image`
- **在 EwokOS 内验证**：
  ```sh
  ewok pkg verify
  ewok app list --json
  ewok app open <shortId>
  ewok app state <shortId> --json
  ```
- **通过 npm 兼容包仓库安装第三方/自研包**：按相同分形规范放入宿主机 `~/Documents/ewokos-apps/`（由 `ewok-registry.py` 托管在 `http://10.0.2.2:4873`，自动聚合簇内子实体），在 EwokOS 内执行 `ewok pkg search` 与 `ewok install <shortId|@ewok/pkg|entityId>` 即可安装；支持 `ewok uninstall <pkg>` 自动关闭簇内全部运行窗口并卸载。
