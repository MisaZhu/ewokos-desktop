# EwokOS / Unkernel 原生 Rust 应用开发指南（零 NSH 依赖）

EwokOS 桌面生态统一定义了三种应用类型（`appType`）：

| `appType` | 运行方式 | 典型场景 |
|---|---|---|
| `rust` | 原生静态 ELF（零 NSH 依赖） | 纯后台服务 / CLI、高性能系统工具、自绘 GUI（`ewok-desk` / `tiny-skia` / `egui` / 3D） |
| `nsh` | `/bin/nsh` 托管的声明式 TSX/JS 包 | 标准桌面应用、小组件、宿主服务、技能包 |
| `c` | 原生 C/C++ 静态 ELF | 内核/驱动/轻量系统工具、Subsurface 媒体与 3D 引擎 |

---

## 分层架构

```
  [纯 Rust 服务 / CLI]          [自绘 Rust GUI App]          [/bin/nsh (TSX/JS)]
          │                             │                             │
          │                             ▼                             │
          │                 rust/ewok-desk (libdesk FFI + Canvas)     │
          ▼                             │                             ▼
  rust/ewok-rt (入口 / args / ready-file / service loop)     nsh-platform + nsh-runtime
          │                             │                             │
          └─────────────────────────────┴─────────────────────────────┘
                                        │
                                        ▼
  libs/ewok-rust-abi (musl_shim + musl_redefine.syms + ewok_rust.ld + rust_main_entry.c)
                                        │
                                        ▼
                         scripts/build-rust-app.sh
```

- **完全独立于 NSH**：`rust/ewok-rt` 与 `rust/ewok-desk` 不依赖任何 `nsh-*` crate、QuickJS 或 `oxc`。
- **共享同一底座**：`/bin/nsh` 与所有独立 `rust` 应用共用 `libs/ewok-rust-abi/`（`TPIDR_EL0` 统一 TLS、musl→EwokOS ABI/errno/socket 翻译、1 MiB 保护页大栈）。
- **一份代码多目标构建**：同一份 Rust 应用代码可直接编译为：
  - **EwokOS 原生 AArch64 ELF**（零 Linux `svc` 指令，自动做 `objdump` 审计）；
  - **Unkernel / Linux 静态 musl ELF**（零动态库依赖，支持 `aarch64` / `x86_64`）；
  - **宿主机原生二进制**（macOS / Linux 本地调试与 `deskd_host` 联调）。

---

## 1. 开发纯服务 / CLI 应用（`--mode service`）

仅依赖 `ewok-rt`，不链接任何图形或窗口库，产物体积最小：

```toml
[lib]
crate-type = ["staticlib", "rlib"]

[dependencies]
ewok-rt = { path = "../../../rust/ewok-rt" }
```

```rust
use ewok_rt::service::{StopFlag, publish_status, run_loop};

pub fn run(args: &[String]) -> i32 {
    let stop = StopFlag::new();
    run_loop(1000, Some(1), &stop, |tick| {
        let _ = publish_status("/tmp/my-svc.json", &format!("{{\"tick\":{tick}}}\n"));
        true
    });
    0
}

ewok_rt::entry!(run);
```

完整参考：`examples/rust/rust-service-demo/`。

---

## 2. 开发原生自绘桌面 GUI 应用（`--mode gui`）

依赖 `ewok-rt` + `ewok-desk`，直连 `/dev/desk`（`libdesk`），拿到共享内存双缓冲 `ARGB8888` 像素切片（可用内置 `Canvas` 绘制，也可直接交给 `tiny-skia`、`egui` 或自定义渲染器）：

```rust
use ewok_desk::{ColorScheme, DeskConn, Event, rgb};

pub fn run(_args: &[String]) -> i32 {
    let conn = DeskConn::connect(None).expect("connect deskd");
    let mut win = conn
        .window("My Rust App")
        .app_id("os.app.MyRustApp")
        .size(480, 320)
        .color_scheme(ColorScheme::Dark)
        .build()
        .expect("create window");

    win.canvas().clear(rgb(18, 22, 34));
    win.show().unwrap();
    win.present().unwrap();

    while let Ok(Some(ev)) = conn.wait_event(-1) {
        match ev {
            Event::Close { .. } => break,
            Event::Configure(conf) => {
                if win.apply_configure(conf).unwrap_or(false) {
                    win.canvas().clear(rgb(18, 22, 34));
                    let _ = win.present();
                }
            }
            _ => {}
        }
    }
    0
}

ewok_rt::entry!(run);
```

完整参考：`examples/rust/rust-paint-demo/`。

---

## 3. 构建命令

```sh
# 宿主机单元测试 + deskd_host 真集成测试
make rust-sdk-test

# 编译 Unkernel / Linux 静态 musl ELF（aarch64）
make rust-apps-linux

# 编译 EwokOS 原生 AArch64 ELF（需 aarch64-none-elf-gcc 与 EWOKOS_SDK）
make rust-apps-ewokos

# 编译自定义或外部仓库的 Rust 应用
./scripts/build-rust-app.sh \
  --target ewokos \           # 或 linux / host
  --mode gui \                # 纯服务用 service
  --package my-rust-app \
  --manifest-path /path/to/Cargo.toml \
  --out build/my-rust-app
```

---

## 4. 注册到桌面与 `ewok` CLI

支持两种注册方式，均统一声明 `"appType": "rust"`：

1. **系统内置应用（`/etc/desk/apps.json`）**：
   ```json
   {
     "id": "os.app.RustPaintDemo",
     "shortId": "rust-paint",
     "name": "Rust Paint",
     "role": "app",
     "appType": "rust",
     "path": "/bin/rust-paint-demo",
     "icon": "studio3d",
     "category": "utilities",
     "formFactors": ["desktop", "tablet", "mobile"],
     "orientation": "any",
     "launchMode": "singleInstance",
     "dockOrder": 55,
     "pinned": false,
     "accent": "#f97316",
     "native": true
   }
   ```
2. **独立包目录（`/apps/<slug>/package.json`）**：
   ```json
   {
     "name": "@ewok/rust-paint",
     "version": "0.1.0",
     "entities": [
       {
         "id": "os.app.RustPaintDemo",
         "type": "app",
         "appType": "rust",
         "shortId": "rust-paint",
         "name": "Rust Paint",
         "entry": "rust-paint-demo"
       }
     ]
   }
   ```
   放置编译好的可执行文件 `/apps/rust-paint/rust-paint-demo` 后，Launcher、设置页（徽章显示 `rust`）及 `ewok app open rust-paint` 均可直接发现并启动。
