# EwokOS 原生包与应用开发参考（Package Spec v1 / NSH）

EwokOS 原生应用使用 TypeScript / TSX 编写，运行在纯原生 `/bin/nsh`（QuickJS-NG + Rust 布局/渲染引擎）之上，统一使用根目录 `package.json`（废除旧版 `nsh.json`）。

---

## 1. 推荐目录结构

```text
apps/<pkg>/
├── package.json                  # 唯一清单：name/version/files/entities[]
├── app/
│   └── App.tsx                   # App 实体入口（完整窗口应用）
├── widgets/
│   └── <name>/
│       └── <Name>Widget.tsx      # Widget 实体（可嵌入或独立桌面小组件）
├── service/
│   └── <name>Service.ts          # Service 实体（纯无 UI 逻辑与宿主调用）
├── skill/
│   └── SKILL.md                  # Skill 实体（给 Agent 阅读的操作手册）
└── assets/                       # 可选图片/SVG 资源
```

> 若仅开发**纯技能包**（如 `os.skill.EwokOS`），只需 `package.json` + `skill/SKILL.md`；若仅开发**独立桌面小组件**（如 `weather`、`worldclock`），可省略 `app/`，在 `widget` 实体上设 `"standalone": true`。

---

## 2. 四类实体 `package.json` 最小模板

### 2.1 完整 App + Widget + Service + Skill
```json
{
  "name": "@ewok/my-app",
  "version": "1.0.0",
  "description": "Example EwokOS native app",
  "files": ["app/", "widgets/", "service/", "skill/", "bundle.nshb"],
  "entities": [
    {
      "id": "os.service.MyApp",
      "type": "service",
      "name": "MyApp Service",
      "entry": "service/myService.ts",
      "runtime": "hosted",
      "singleton": true,
      "capabilities": { "host": ["ewok.fs.read", "ewok.fs.write"] }
    },
    {
      "id": "os.widget.MyApp",
      "type": "widget",
      "name": "MyApp Widget",
      "entry": "widgets/main/MyWidget.tsx",
      "dependsOn": ["os.service.MyApp"],
      "stateParams": [{ "key": "count", "type": "number" }],
      "controlParams": [{ "key": "increment", "description": "Increment counter" }]
    },
    {
      "id": "os.app.MyApp",
      "type": "app",
      "shortId": "my-app",
      "name": "MyApp",
      "role": "app",
      "entry": "app/App.tsx",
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
    },
    {
      "id": "os.skill.MyApp",
      "type": "skill",
      "name": "my-app",
      "entry": "skill/SKILL.md",
      "description": "Operate MyApp via ewok CLI."
    }
  ]
}
```

### 2.2 独立桌面小组件（Standalone Desktop Widget）
```json
{
  "id": "os.widget.WorldClock",
  "type": "widget",
  "shortId": "worldclock",
  "name": "World Clock",
  "standalone": true,
  "entry": "widgets/worldclock/WorldClockWidget.tsx",
  "window": { "title": "World Clock", "width": 240, "height": 150 },
  "capabilities": { "windows": true, "host": ["ewok.window.setBackdrop"] }
}
```
桌面小组件挂载 `<Window>` 时请设置 `level="desktopIcon"` 并绑定 `onPress`，`deskd` 会自动提供悬浮拖拽条与关闭按钮。

---

## 3. NSH TSX 编码关键规范（避坑清单）

1. **正确导入来源**：
   - `import { mount, signal, cleanup, View, Text, Scroll, Image, host } from "nsh";`
   - `import { Button, Input } from "nsh/base";`
   - `import { Window } from "nsh/desktop";`
   - 共享工具位于 `apps/shared/`：`createThemeStore`（`shared/theme`）、`createResponsive`（`shared/responsive`）、`useEntityControl`（`shared/control`）、`setupAppState`（`shared/state`）。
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
- **通过 npm 兼容包仓库安装第三方/自研包**：发布到配置的仓库（默认 `http://10.0.2.2:4873`）后在 EwokOS 执行 `ewok pkg search` 与 `ewok pkg install @ewok/<pkg>`。
