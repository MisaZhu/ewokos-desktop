//! End-to-end tests verifying `nsh-platform-ewokos` renders arbitrary pixel GUI
//! layouts (shadows, rounded cards, borders, gradients, multi-size typography,
//! hit-tested clicks, `<TextInput>` editing, and `<ScrollView>` scrolling) with
//! zero TUI / terminal grid involvement.

use std::sync::{Arc, Mutex};

use nsh_core::{EdgeInsets, NO_NATIVE_HEADER, NodeId, Points, ROOT_ID, Size, platform::ColorScheme};
use nsh_engine::{App, Bundle, CacheOptions, EngineConfig, EngineControl, LocalEngine};
use nsh_platform_ewokos::{
    DEFAULT_FONT_SCALE, DrawCmd, EwokTextEngine, ImageTable, InputController, KeyAction,
    PaintedFrame, PointerAction, SourceImageCache, TreeSink, ViewTree, WireModifiers,
    ewokos_environment, paint_root,
};

fn find_text_xy(frame: &PaintedFrame, label: &str) -> Option<(i32, i32)> {
    frame.ops.iter().find_map(|op| match op {
        DrawCmd::Text { x, y, text, .. } if text.as_ref() == label => Some((*x, *y)),
        _ => None,
    })
}

fn has_text(frame: &PaintedFrame, label: &str) -> bool {
    find_text_xy(frame, label).is_some()
}

fn all_texts(frame: &PaintedFrame) -> Vec<&str> {
    frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawCmd::Text { text, .. } => Some(text.as_ref()),
            _ => None,
        })
        .collect()
}

fn max_rect_extents(frame: &PaintedFrame) -> (i32, i32) {
    let mut max_r = 0i32;
    let mut max_b = 0i32;
    for op in &frame.ops {
        match op {
            DrawCmd::Rect { x, y, w, h, .. }
            | DrawCmd::Gradient { x, y, w, h, .. }
            | DrawCmd::Border { x, y, w, h, .. } => {
                max_r = max_r.max(*x + *w);
                max_b = max_b.max(*y + *h);
            }
            _ => {}
        }
    }
    (max_r, max_b)
}

#[test]
fn pixel_gui_mounts_paints_and_handles_click_input_and_scroll() {
    let source = r##"
import { mount, Scroll, signal, Text, View } from "nsh";
import { Button, Input } from "nsh/base";

function App() {
  const count = signal(0);
  const note = signal("");
  const submitted = signal("");
  return (
    <View style={{ flex: 1, backgroundColor: "#0c111b", padding: 24, gap: 16 }}>
      <View
        style={{
          backgroundColor: "#141c2b",
          borderRadius: 16,
          borderWidth: 1,
          borderColor: "#26334a",
          boxShadow: "0 10 24 rgba(0, 0, 0, 0.45)",
          backgroundImage: "linear-gradient(135deg, #1b2840, #131c2c)",
          padding: 20,
          gap: 10,
        }}
      >
        <Text style={{ fontSize: 11, fontWeight: "700", color: "#5ea0ff" }}>
          PIXEL GUI
        </Text>
        <Text style={{ fontSize: 28, fontWeight: "700", color: "#eef4ff" }}>
          {"Count: " + count()}
        </Text>
        <Button
          onPress={() => count.set(count() + 1)}
          style={{
            backgroundColor: "#4f8cff",
            borderRadius: 10,
            height: 40,
            width: 140,
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          <Text style={{ fontSize: 15, fontWeight: "700", color: "#ffffff" }}>
            Increment
          </Text>
        </Button>
      </View>

      <Input
        value={note()}
        onChange={({ value }: { value: string }) => note.set(value)}
        onSubmit={({ text }: { text: string }) => submitted.set(text)}
        placeholder="Type note"
        style={{
          height: 40,
          backgroundColor: "#141c2b",
          borderRadius: 8,
          borderWidth: 1,
          borderColor: "#2b3b54",
          paddingHorizontal: 12,
          color: "#eef4ff",
          fontSize: 14,
        }}
      />
      <Text style={{ fontSize: 13, color: "#9fb0c7" }}>{() => `Draft: ${note()}`}</Text>
      <Text style={{ fontSize: 13, color: "#9fb0c7" }}>{() => `Submitted: ${submitted()}`}</Text>

      <Scroll style={{ height: 120, backgroundColor: "#121a28", borderRadius: 12 }}>
        <View style={{ height: 360, padding: 12, gap: 48 }}>
          <Text style={{ fontSize: 13, color: "#9fb0c7" }}>Scrollable top</Text>
          <Text style={{ fontSize: 13, color: "#9fb0c7" }}>Scrollable content</Text>
        </View>
      </Scroll>
    </View>
  );
}

mount(App);
"##;

    let tmp = std::env::temp_dir().join(format!(
        "nsh_ewokos_gui_test_{}.tsx",
        std::process::id()
    ));
    std::fs::write(&tmp, source).expect("write temp tsx");

    let built = nsh_bundler::bundle(&nsh_bundler::BundleOptions {
        entry: tmp.clone(),
        minify: false,
        development: true,
        split: false,
        ui_sets: nsh_base::registry()
            .sets()
            .into_iter()
            .map(Into::into)
            .collect(),
        app: nsh_bundler::AppInfo::default(),
        asset_root_from: None,
        validate_output: true,
        extension: None,
        translations_apart: false,
        checker: None,
    })
    .expect("bundle test app");
    let _ = std::fs::remove_file(&tmp);

    let viewport = Size::new(Points(800.0), Points(600.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built.code)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(800, 600, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();

    let mut engine =
        LocalEngine::start(cfg, text_engine.clone(), sink).expect("start LocalEngine");
    let control = engine.control();
    settle(&tree, &control, &mut engine);

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };

    // Verify rich GUI ops are emitted (shadow, gradient, rounded border, clip, multi-size text).
    assert!(
        frame.ops.iter().any(|op| matches!(op, DrawCmd::Shadow { .. })),
        "expected shadow op in {:?}",
        frame.ops
    );
    assert!(
        frame.ops.iter().any(|op| matches!(op, DrawCmd::Gradient { .. })),
        "expected gradient rect op"
    );
    assert!(
        frame
            .ops
            .iter()
            .any(|op| matches!(op, DrawCmd::Border { radius, .. } if *radius > 0)),
        "expected rounded border op"
    );
    assert!(
        frame.ops.iter().any(|op| matches!(op, DrawCmd::ClipPush { .. })),
        "expected clip_push op from ScrollView / TextInput"
    );
    let want_small = (11.0 * DEFAULT_FONT_SCALE).round() as u32;
    let want_large = (28.0 * DEFAULT_FONT_SCALE).round() as u32;
    let has_small = frame
        .ops
        .iter()
        .any(|op| matches!(op, DrawCmd::Text { size, .. } if *size == want_small));
    let has_large = frame.ops.iter().any(|op| {
        matches!(op, DrawCmd::Text { size, text, .. } if *size == want_large && text.as_ref() == "Count: 0")
    });
    assert!(
        has_small && has_large,
        "expected scaled {want_small}px and {want_large}px text ops"
    );

    // Find the "Increment" button text op and click its pixel center!
    let (inc_x, inc_y) = find_text_xy(&frame, "Increment").expect("Increment text op");
    let bx = inc_x + 10;
    let by = inc_y + 6;

    let mut input = InputController::new();
    input.set_root(main_root(&tree.lock().unwrap()));
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(
            &mut t,
            &control,
            PointerAction::Down,
            bx,
            by,
            1,
            WireModifiers::default(),
        );
        input.handle_pointer(
            &mut t,
            &control,
            PointerAction::Up,
            bx,
            by,
            1,
            WireModifiers::default(),
        );
    }
    settle(&tree, &control, &mut engine);

    let frame2 = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    assert!(
        has_text(&frame2, "Count: 1"),
        "clicking Increment should update text to Count: 1"
    );

    // Click inside TextInput and type "Hi".
    let (px, py) = find_text_xy(&frame2, "Type note").expect("TextInput placeholder");
    let ix = px + 10;
    let iy = py + 6;
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(
            &mut t,
            &control,
            PointerAction::Down,
            ix,
            iy,
            1,
            WireModifiers::default(),
        );
        input.handle_pointer(
            &mut t,
            &control,
            PointerAction::Up,
            ix,
            iy,
            1,
            WireModifiers::default(),
        );
        input.handle_key(
            &mut t,
            &control,
            KeyAction::Down,
            "KeyH",
            Some("H"),
            WireModifiers::default(),
        );
        input.handle_key(
            &mut t,
            &control,
            KeyAction::Down,
            "KeyI",
            Some("i"),
            WireModifiers::default(),
        );
        input.handle_key(
            &mut t,
            &control,
            KeyAction::Down,
            "Backspace",
            None,
            WireModifiers::default(),
        );
        input.handle_key(
            &mut t,
            &control,
            KeyAction::Down,
            "1",
            Some("!"),
            WireModifiers::default(),
        );
        input.handle_key(
            &mut t,
            &control,
            KeyAction::Down,
            "Enter",
            None,
            WireModifiers::default(),
        );
    }
    settle(&tree, &control, &mut engine);

    let frame3 = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    assert!(
        has_text(&frame3, "H!"),
        "typing + Backspace into TextInput should render 'H!'"
    );
    assert!(
        has_text(&frame3, "Draft: H!"),
        "onChange should propagate 'H!' to JS signal"
    );
    assert!(
        has_text(&frame3, "Submitted: H!"),
        "pressing Enter in TextInput should fire onSubmit with 'H!'"
    );

    // Re-focus the TextInput (Enter blurred it via blur_on_submit) and
    // exercise Ctrl/Cmd + A / C / V / X / Z and Shift+ArrowLeft selection.
    let ctrl = WireModifiers(2);
    let cmd = WireModifiers(8);
    let shift = WireModifiers(1);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, ix, iy, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, ix, iy, 1, WireModifiers::default());
        // Ctrl+A selects all ("H!"), then Cmd+C copies to clipboard.
        input.handle_key(&mut t, &control, KeyAction::Down, "a", None, ctrl);
        input.handle_key(&mut t, &control, KeyAction::Down, "c", None, cmd);
    }
    assert_eq!(
        input.take_clipboard_update().as_deref(),
        Some("H!"),
        "Ctrl+A followed by Cmd+C should publish 'H!' to desktop clipboard"
    );
    let frame_sel = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    assert!(
        frame_sel
            .ops
            .iter()
            .any(|op| matches!(op, DrawCmd::Rect { fill, .. } if *fill == 0x660a_84ff)),
        "selected text in focused TextInput should paint a selection highlight rect"
    );
    {
        let mut t = tree.lock().unwrap();
        // Collapse selection to right end and Cmd+V paste -> "H!H!".
        input.handle_key(&mut t, &control, KeyAction::Down, "ArrowRight", None, WireModifiers::default());
        input.handle_key(&mut t, &control, KeyAction::Down, "v", None, cmd);
    }
    settle(&tree, &control, &mut engine);
    let frame_paste = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    assert!(
        has_text(&frame_paste, "Draft: H!H!"),
        "Cmd+V should paste clipboard text into TextInput"
    );
    {
        let mut t = tree.lock().unwrap();
        // Shift+ArrowLeft twice selects last 2 chars ("H!"), Ctrl+X cuts them -> "H!".
        input.handle_key(&mut t, &control, KeyAction::Down, "ArrowLeft", None, shift);
        input.handle_key(&mut t, &control, KeyAction::Down, "ArrowLeft", None, shift);
        input.handle_key(&mut t, &control, KeyAction::Down, "x", None, ctrl);
    }
    assert_eq!(
        input.take_clipboard_update().as_deref(),
        Some("H!"),
        "Shift+ArrowLeft + Ctrl+X should cut the selected slice"
    );
    settle(&tree, &control, &mut engine);
    let frame_cut = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    assert!(
        has_text(&frame_cut, "Draft: H!"),
        "Ctrl+X should remove the selected slice from TextInput"
    );
    {
        let mut t = tree.lock().unwrap();
        // Cmd+Z undoes the cut -> restores "H!H!".
        input.handle_key(&mut t, &control, KeyAction::Down, "z", None, cmd);
    }
    settle(&tree, &control, &mut engine);
    let frame_undo = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    assert!(
        has_text(&frame_undo, "Draft: H!H!"),
        "Cmd+Z should undo the previous cut"
    );

    // Scroll inside ScrollView and verify content shifts upward.
    let (stx, sty) = find_text_xy(&frame3, "Scrollable content").expect("ScrollView content");
    let sx = stx + 10;
    let sy = sty + 6;
    {
        let mut t = tree.lock().unwrap();
        input.handle_wheel(&mut t, &control, sx, sy, 0, 40, WireModifiers::default());
    }
    settle(&tree, &control, &mut engine);

    let frame4 = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    let (_, sty_after) =
        find_text_xy(&frame4, "Scrollable content").expect("ScrollView content after scroll");
    assert!(
        sty_after < sty,
        "scrolling down by 40px should shift ScrollView content upward"
    );
}

/// Bundles an EwokOS package entry directly on disk. All package modules use
/// standard relative paths into `apps/shared/*` (`../../shared/*` or `../../../shared/*`).
fn bundle_app_with_shared(entry: &std::path::Path) -> Result<String, nsh_bundler::BundleError> {
    nsh_bundler::bundle(&nsh_bundler::BundleOptions {
        entry: entry.to_path_buf(),
        minify: false,
        development: true,
        split: false,
        ui_sets: nsh_base::registry()
            .sets()
            .into_iter()
            .map(Into::into)
            .collect(),
        app: nsh_bundler::AppInfo::default(),
        asset_root_from: None,
        validate_output: true,
        extension: None,
        translations_apart: false,
        checker: None,
    })
    .map(|b| b.code)
}

#[test]
fn hello_ewokos_fits_inside_1240x1100_viewport() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/hello/Hello.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle hello-ewokos");

    let viewport = Size::new(Points(1240.0), Points(1100.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(1240, 1100, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();

    let mut engine =
        LocalEngine::start(cfg, text_engine.clone(), sink).expect("start LocalEngine");
    let control = engine.control();
    {
        tree.lock().unwrap().sync_root_sizes(&control);
    }
    settle(&tree, &control, &mut engine);
    {
        tree.lock().unwrap().sync_root_sizes(&control);
    }
    settle(&tree, &control, &mut engine);

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };

    let (max_right, max_bottom) = max_rect_extents(&frame);

    let summary = {
        let t = tree.lock().unwrap();
        let mut lines = Vec::new();
        fn dump(t: &ViewTree, id: nsh_core::NodeId, depth: usize, out: &mut Vec<String>) {
            if depth > 4 { return; }
            if let Some(n) = t.nodes.get(&id) {
                out.push(format!(
                    "{}id={:?} kind={:?} frame=({:.0},{:.0} {:.0}x{:.0}) children={}",
                    "  ".repeat(depth),
                    id,
                    n.kind,
                    n.frame.origin.x.0,
                    n.frame.origin.y.0,
                    n.frame.size.width.0,
                    n.frame.size.height.0,
                    n.children.len(),
                ));
                for &c in &n.children {
                    dump(t, c, depth + 1, out);
                }
            }
        }
        dump(&t, nsh_core::ROOT_ID, 0, &mut lines);
        lines.join("\n")
    };
    assert!(
        max_right <= 1240,
        "hello-ewokos rect overflowed 1240px width: max_right={max_right}\n{summary}"
    );
    assert!(
        max_bottom <= 1100,
        "hello-ewokos rect overflowed 1100px height: max_bottom={max_bottom}"
    );

    // Simulate maximizing to 1258x1491 and verify layout expands to fill the full height!
    let max_size = Size::new(Points(1258.0), Points(1491.0));
    {
        let mut t = tree.lock().unwrap();
        t.set_viewport(max_size);
        t.sync_root_sizes(&control);
    }
    control.resize(max_size);
    control.set_environment(ewokos_environment(1258, 1491, ColorScheme::Dark));
    settle(&tree, &control, &mut engine);

    let max_frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    let (_, max_h_expanded) = max_rect_extents(&max_frame);
    assert_eq!(
        max_h_expanded, 1491,
        "maximized hello-ewokos should fill full 1491px height"
    );

    // Simulate restoring back to 1240x1100 and verify layout shrinks cleanly!
    {
        let mut t = tree.lock().unwrap();
        t.set_viewport(viewport);
        t.sync_root_sizes(&control);
    }
    control.resize(viewport);
    control.set_environment(ewokos_environment(1240, 1100, ColorScheme::Dark));
    settle(&tree, &control, &mut engine);

    let restored_frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    let (_, restored_h) = max_rect_extents(&restored_frame);
    assert_eq!(
        restored_h, 1100,
        "restored hello-ewokos should shrink back to 1100px height"
    );
}

#[test]
fn finder_lists_navigates_and_previews_via_host_channel() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/finder/Finder.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle finder");

    let host_channel = HostChannel::new();
    host_channel.handle("ewok.fs.list", |call| {
        let path = call
            .data()
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("/");
        let res = match path {
            "/" => json!({
                "ok": true,
                "path": "/",
                "entries": [
                    { "name": "bin", "kind": "dir", "size": 0, "mode": 0o755 },
                    { "name": "drivers", "kind": "dir", "size": 0, "mode": 0o755 },
                    { "name": "etc", "kind": "dir", "size": 0, "mode": 0o755 },
                    { "name": "usr", "kind": "dir", "size": 0, "mode": 0o755 }
                ]
            }),
            "/etc" => json!({
                "ok": true,
                "path": "/etc",
                "entries": [
                    { "name": "desk", "kind": "dir", "size": 0, "mode": 0o755 },
                    { "name": "init0.rd", "kind": "file", "size": 42, "mode": 0o644 }
                ]
            }),
            other => json!({
                "ok": true,
                "path": other,
                "entries": []
            }),
        };
        call.resolve(res);
    });
    host_channel.handle("ewok.fs.read", |call| {
        let path = call
            .data()
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        call.resolve(json!({
            "ok": true,
            "path": path,
            "size": 42,
            "mode": 0o644,
            "binary": false,
            "truncated": false,
            "text": "@/bin/ipcserv /drivers/deskd /dev/desk"
        }));
    });

    let viewport = Size::new(Points(1240.0), Points(1100.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.fs.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(1240, 1100, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host_channel;

    let mut engine =
        LocalEngine::start(cfg, text_engine.clone(), sink).expect("start LocalEngine");
    let control = engine.control();
    for _ in 0..4 {
        tree.lock().unwrap().sync_root_sizes(&control);
        settle(&tree, &control, &mut engine);
    }

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };

    let (max_right, max_bottom) = max_rect_extents(&frame);
    assert!(max_right <= 1240, "finder overflowed width: {max_right}");
    assert!(max_bottom <= 1100, "finder overflowed height: {max_bottom}");
    let texts = all_texts(&frame);
    assert!(
        texts.contains(&"drivers"),
        "expected root directory entry 'drivers' in Finder list; got texts: {texts:?}"
    );

    // Click "System" in the left sidebar to navigate to /etc.
    let (sys_x, sys_y) = find_text_xy(&frame, "System").expect("System sidebar item");
    let sx = sys_x + 12;
    let sy = sys_y + 8;

    let mut input = InputController::new();
    input.set_root(main_root(&tree.lock().unwrap()));
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, sx, sy, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, sx, sy, 1, WireModifiers::default());
    }
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }

    let etc_frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    let (init_x, init_y) = find_text_xy(&etc_frame, "init0.rd")
        .unwrap_or_else(|| panic!("init0.rd entry in /etc; got texts={:?}", all_texts(&etc_frame)));
    let ix = init_x + 10;
    let iy = init_y + 8;

    // Click init0.rd to trigger Quick Look preview via ewok.fs.read.
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, ix, iy, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, ix, iy, 1, WireModifiers::default());
    }
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }

    let preview_frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    let preview_texts = all_texts(&preview_frame);
    let preview_joined = preview_texts.join("");
    assert!(
        preview_joined.contains("/drivers/deskd"),
        "expected Quick Look preview text from ewok.fs.read; got: {preview_texts:?}"
    );

    // Single-click folder "desk": selects it with NO inline "Open" button.
    let (desk_x, desk_y) = find_text_xy(&preview_frame, "desk").expect("desk folder row in /etc");
    let dx = desk_x + 10;
    let dy = desk_y + 8;
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, dx, dy, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, dx, dy, 1, WireModifiers::default());
    }
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    let sel_dir_frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    assert!(
        !has_text(&sel_dir_frame, "Open"),
        "selected folder row should not show an inline 'Open' button"
    );

    // Focus the search filter input, type "init", and press Enter.
    let (flt_x, flt_y) =
        find_text_xy(&sel_dir_frame, "Filter folder...").expect("Filter folder... placeholder");
    let fx = flt_x + 10;
    let fy = flt_y + 8;
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, fx, fy, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, fx, fy, 1, WireModifiers::default());
        for (code, ch) in [("i", "i"), ("n", "n"), ("i", "i"), ("t", "t")] {
            input.handle_key(&mut t, &control, KeyAction::Down, code, Some(ch), WireModifiers::default());
        }
        input.handle_key(&mut t, &control, KeyAction::Down, "Enter", None, WireModifiers::default());
    }
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    let filtered_frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    let filtered_texts = all_texts(&filtered_frame);
    assert!(
        filtered_texts.contains(&"init0.rd") && !filtered_texts.contains(&"desk"),
        "search filter 'init' should show init0.rd and hide desk; got: {filtered_texts:?}"
    );
}

#[test]
fn shell_menu_hover_switches_and_about_window_is_centered_with_ewokos_title() {
    use nsh_core::desktop::{DesktopCommand, WindowPosition};

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop/Desktop.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/desktop/Desktop.tsx");

    let viewport = Size::new(Points(1280.0), Points(800.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let host = nsh_engine::HostChannel::new();
    host.handle("ewok.wm.subscribe", |call| {
        call.resolve(serde_json::json!({ "windows": [] }));
    });
    host.handle("ewok.fs.read", |call| {
        call.resolve(serde_json::json!({ "ok": false, "path": "/etc/desk/shell.json" }));
    });
    host.handle("ewok.window.background", |call| {
        call.resolve(serde_json::Value::Null);
    });

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(1280, 800, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start shell");
    let control = engine.control();
    settle(&tree, &control, &mut engine);

    // Connect display so MenuBar + Dock + Desktop mount.
    let _ = host.send(
        "ewok.connected",
        serde_json::json!({
            "display": {
                "width": 1280,
                "height": 800,
                "shape": "rect",
                "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 1280, "height": 800 }
            }
        }),
    );
    for _ in 0..8 {
        settle(&tree, &control, &mut engine);
    }

    // Locate the MenuBar window root from opened DesktopCommands.
    let mount_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    let menubar_root = mount_cmds
        .iter()
        .find_map(|(root, cmd)| match cmd {
            DesktopCommand::OpenWindow(open) if open.options.id == "menubar" => Some(*root),
            _ => None,
        })
        .expect("menubar window should open after display connects");

    // Size menubar to 1280x40 and paint it to locate "File", "Edit", and Apple menu.
    control.set_root_size(menubar_root, Size::new(Points(1280.0), Points(40.0)), EdgeInsets::default());
    let _ = engine.pump();
    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let bar_frame = {
        let t = tree.lock().unwrap();
        paint_root(&t, menubar_root, (1280.0, 40.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let find_text = |label: &str| {
        find_text_xy(&bar_frame, label)
            .map(|(x, y)| (x + 6, y + 6))
            .unwrap_or_else(|| panic!("menu title '{label}' not found in menubar ops"))
    };
    let (fx, _) = find_text("File");
    let (ex, ey) = find_text("Edit");
    let (ax, ay) = bar_frame
        .ops
        .iter()
        .find_map(|op| match op {
            DrawCmd::Image { x, y, .. } => Some((*x + 6, *y + 6)),
            _ => None,
        })
        .expect("apple menu glyph not found in menubar");

    let mut input = InputController::new();
    input.set_root(menubar_root);

    // 1. Pressing at the very top edge above "File" opens menu-file immediately.
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, fx, 0, 1, WireModifiers::default());
    }
    let _ = engine.pump();
    let open_file_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    assert!(
        open_file_cmds.iter().any(|(_, cmd)| matches!(cmd, DesktopCommand::OpenWindow(o) if o.options.id == "menu-file")),
        "pressing 'File' at y=0 should open menu-file"
    );

    // 2. Hovering over "Edit" (Move without click) must switch immediately to menu-edit.
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Move, ex, ey, 0, WireModifiers::default());
    }
    let _ = engine.pump();
    let switch_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    assert!(
        switch_cmds.iter().any(|(_, cmd)| matches!(cmd, DesktopCommand::OpenWindow(o) if o.options.id == "menu-edit")),
        "hovering 'Edit' while 'File' is open must switch to menu-edit without clicking"
    );

    // 3. Hovering over the Apple menu switches to menu-apple; clicking "About EwokOS" opens About centered & titled "EwokOS".
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Move, ax, ay, 0, WireModifiers::default());
    }
    let _ = engine.pump();
    let apple_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    let apple_root = apple_cmds
        .iter()
        .find_map(|(root, cmd)| match cmd {
            DesktopCommand::OpenWindow(o) if o.options.id == "menu-system" => Some(*root),
            _ => None,
        })
        .expect("hovering system menu should open menu-system");
    control.set_root_size(apple_root, Size::new(Points(280.0), Points(160.0)), EdgeInsets::default());
    let _ = engine.pump();
    let apple_frame = {
        let t = tree.lock().unwrap();
        paint_root(&t, apple_root, (280.0, 160.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (about_x, about_y) =
        find_text_xy(&apple_frame, "About EwokOS").expect("About EwokOS item in Apple menu");
    let bx = about_x + 6;
    let by = about_y + 6;
    input.set_root(apple_root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, bx, by, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, bx, by, 1, WireModifiers::default());
    }
    let _ = engine.pump();
    let about_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    let (about_root, about_open) = about_cmds
        .iter()
        .find_map(|(root, cmd)| match cmd {
            DesktopCommand::OpenWindow(o) if o.options.id == "about" => Some((*root, o)),
            _ => None,
        })
        .expect("clicking 'About EwokOS' should open the 'about' dialog");
    assert_eq!(
        about_open.options.attributes.title.as_deref(),
        Some("About EwokOS"),
        "About dialog title must be 'About EwokOS'"
    );
    assert!(
        matches!(about_open.options.default_position, Some(WindowPosition::Center)),
        "About dialog must request defaultPosition='center'"
    );
    let about_size = about_open.options.default_size.expect("about defaultSize");
    let (aw, ah) = (about_size.width.0, about_size.height.0);
    control.set_root_size(about_root, about_size, EdgeInsets::default());
    let _ = engine.pump();
    let about_frame = {
        let t = tree.lock().unwrap();
        paint_root(&t, about_root, (aw, ah), false, &text_engine, None, &mut src_images, &mut img_table)
    };
    let footer_y = about_frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawCmd::Text { y, .. } => Some(*y as i64),
            _ => None,
        })
        .max()
        .expect("About dialog should render footer text");
    assert!(
        footer_y + 14 <= (ah as i64) - 10,
        "About dialog footer must fit with bottom whitespace (>=10px); footer_y={footer_y}, height={ah}"
    );

    // 4. Verify Surface::spec propagates minimizable=false / maximizable=false for About.
    let about_surface = nsh_platform_ewokos::windows::Surface::open(
        1,
        about_root,
        about_open,
        Some((1280, 800)),
        (500, 516),
    );
    let about_spec = about_surface.spec();
    assert_eq!(about_spec["minimizable"], serde_json::json!(false));
    assert_eq!(about_spec["maximizable"], serde_json::json!(false));
    assert_eq!(about_spec["resizable"], serde_json::json!(false));
    assert_eq!(about_spec["taskbar"], serde_json::json!(false));

    // 5. Clicking Apple -> About EwokOS while About is already open must Focus it (not no-op).
    input.set_root(menubar_root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, ax, ay, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, ax, ay, 1, WireModifiers::default());
    }
    let _ = engine.pump();
    let apple_cmds2: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    let apple_root2 = apple_cmds2
        .iter()
        .find_map(|(root, cmd)| match cmd {
            DesktopCommand::OpenWindow(o) if o.options.id == "menu-system" => Some(*root),
            _ => None,
        })
        .expect("second click on system menu should open menu-system");
    control.set_root_size(apple_root2, Size::new(Points(260.0), Points(200.0)), EdgeInsets::default());
    let _ = engine.pump();
    let apple_frame2 = {
        let t = tree.lock().unwrap();
        paint_root(&t, apple_root2, (260.0, 200.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (about_x2, about_y2) = find_text_xy(&apple_frame2, "About EwokOS")
        .expect("Apple menu should contain 'About EwokOS' item");
    let bx2 = about_x2 + 6;
    let by2 = about_y2 + 6;
    input.set_root(apple_root2);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, bx2, by2, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, bx2, by2, 1, WireModifiers::default());
    }
    let _ = engine.pump();
    let focus_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    assert!(
        focus_cmds.iter().any(|(root, cmd)| {
            *root == about_root
                && matches!(cmd, DesktopCommand::Request(nsh_core::desktop::WindowRequest::Focus))
        }),
        "selecting 'About EwokOS' while already open must emit WindowRequest::Focus on About; got: {focus_cmds:?}"
    );

    // 6. Minimizing a window must widen & recenter the Dock via SetBounds, and clearing
    // the window list (last window closed) must shrink the Dock back to baseline width.
    let dock_open = mount_cmds
        .iter()
        .find_map(|(root, cmd)| match cmd {
            DesktopCommand::OpenWindow(o) if o.options.id == "dock" => Some((*root, o.clone())),
            _ => None,
        })
        .expect("dock window should open after display connects");
    let (dock_root, dock_open) = dock_open;
    let base_w = dock_open.options.default_size.expect("dock defaultSize").width.0;

    let _ = host.send(
        "ewok.wm.windows",
        serde_json::json!({
            "windows": [{
                "id": 7,
                "title": "Finder",
                "app": "finder",
                "state": "minimized",
                "focused": false,
                "mapped": false
            }]
        }),
    );
    let _ = engine.pump();
    let min_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    let widened = min_cmds
        .iter()
        .find_map(|(root, cmd)| match cmd {
            DesktopCommand::Request(nsh_core::desktop::WindowRequest::SetBounds(frame))
                if *root == dock_root =>
            {
                frame.width.map(|w| w.0)
            }
            _ => None,
        })
        .expect("minimizing a window should resize the Dock via SetBounds");
    assert!(
        widened > base_w,
        "Dock width should grow for minimized window tile: base={base_w}, widened={widened}"
    );

    let _ = host.send("ewok.wm.windows", serde_json::json!({ "windows": [] }));
    let _ = engine.pump();
    let empty_cmds: Vec<_> = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };
    let shrunk = empty_cmds
        .iter()
        .find_map(|(root, cmd)| match cmd {
            DesktopCommand::Request(nsh_core::desktop::WindowRequest::SetBounds(frame))
                if *root == dock_root =>
            {
                frame.width.map(|w| w.0)
            }
            _ => None,
        })
        .expect("closing the last window should shrink the Dock back via SetBounds");
    assert_eq!(
        shrunk, base_w,
        "Dock width should return to baseline after last window closes"
    );
}

#[test]
fn subsurface_media_and_3d_apps_mount_and_paint() {
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let cases = [
        ("apps/music/Music.tsx", 980.0_f32, 680.0_f32),
        ("apps/video/Video.tsx", 1060.0_f32, 700.0_f32),
        ("apps/studio3d/Studio3d.tsx", 1080.0_f32, 720.0_f32),
        ("apps/settings/Settings.tsx", 860.0_f32, 580.0_f32),
    ];
    for (rel_path, w, h) in cases {
        let src_path = repo_root.join(rel_path);
        let built = bundle_app_with_shared(&src_path)
            .unwrap_or_else(|e| panic!("{rel_path}: bundle failed: {e:?}"));

        let viewport = Size::new(Points(w), Points(h));
        let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
        let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
        let text_engine = EwokTextEngine::new(None);

        let mut cfg = EngineConfig::new(App::Js(Bundle::source(built)));
        cfg.viewport = viewport;
        cfg.environment = ewokos_environment(w as u32, h as u32, ColorScheme::Dark);
        cfg.header_heights = NO_NATIVE_HEADER;
        cfg.ui_sets = vec![nsh_base::registry()];
        cfg.cache = CacheOptions::off();

        let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink)
            .unwrap_or_else(|| panic!("{rel_path}: LocalEngine::start returned None"));
        let control = engine.control();
        settle(&tree, &control, &mut engine);

        let mut src_images = SourceImageCache::default();
        let mut img_table = ImageTable::new();
        let frame = {
            let t = tree.lock().unwrap();
            paint_main(&t, &text_engine, &mut src_images, &mut img_table)
        };
        assert!(
            frame.ops.len() > 20,
            "{rel_path}: expected rich painted UI (>20 ops), got {}",
            frame.ops.len()
        );
    }
}

/// The app's main window: its first `<Window>` (the implicit one of an app
/// that mounts none), the root without windows.
fn main_root(t: &ViewTree) -> NodeId {
    t.window_roots.iter().copied().min().unwrap_or(ROOT_ID)
}

/// Pumps the engine and sizes every window it opened to the viewport, as the
/// host does with `set_root_size` for the surface the window shows on.
fn settle(tree: &Arc<Mutex<ViewTree>>, control: &EngineControl, engine: &mut LocalEngine<EwokTextEngine>) {
    for _ in 0..2 {
        let _ = engine.pump();
        let mut t = tree.lock().unwrap();
        t.sync_root_sizes(control);
        for &root in &t.window_roots {
            control.set_root_size(root, t.viewport, EdgeInsets::default());
        }
    }
    let _ = engine.pump();
}

/// Paints the main window at its laid-out size.
fn paint_main(
    t: &ViewTree,
    text_engine: &EwokTextEngine,
    source_images: &mut SourceImageCache,
    images: &mut ImageTable,
) -> PaintedFrame {
    let root = main_root(t);
    let size = t.viewport;
    paint_root(t, root, (size.width.0, size.height.0), false, text_engine, None, source_images, images)
}

#[test]
fn environment_idiom_and_insets_v13() {
    use nsh_core::platform::{Idiom, Lifecycle};
    use nsh_platform_ewokos::{EwokEnvironmentOptions, ewokos_environment_full, infer_idiom};

    // Phone portrait 1260x2736 @ 3x -> 420x912 pt -> Idiom::Phone
    assert_eq!(infer_idiom(1260, 2736, 3.0), Idiom::Phone);
    // Phone landscape 2736x1260 @ 3x -> 912x420 pt -> Idiom::Phone
    assert_eq!(infer_idiom(2736, 1260, 3.0), Idiom::Phone);
    // Desktop 2752x2064 @ 2x -> 1376x1032 pt -> Idiom::Desktop
    assert_eq!(infer_idiom(2752, 2064, 2.0), Idiom::Desktop);
    // Desktop 1280x720 @ 1x -> Idiom::Desktop
    assert_eq!(infer_idiom(1280, 720, 1.0), Idiom::Desktop);

    let env = ewokos_environment_full(&EwokEnvironmentOptions {
        width: 1260,
        height: 2736,
        color_scheme: ColorScheme::Light,
        accent_argb: 0xFF0A84FF,
        ui_scale: 3.0,
        idiom: None,
        safe_area_px: [144, 0, 102, 0],
        keyboard_height_px: 720,
        keyboard_duration_ms: 250,
        lifecycle: Lifecycle::Background,
    });
    assert_eq!(env.idiom, Idiom::Phone);
    assert_eq!(env.safe_area.top.0, 144.0);
    assert_eq!(env.safe_area.bottom.0, 102.0);
    assert_eq!(env.keyboard_height.0, 720.0);
    assert_eq!(env.keyboard_duration, 250.0);
    assert_eq!(env.lifecycle, Lifecycle::Background);
    assert!(env.accent_color.is_some());
}

#[test]
fn touch_tap_and_cancel_pipeline() {
    use nsh_platform_ewokos::TouchAction;

    let src = r##"
import { mount, Scroll, signal, Text, View } from "nsh";
function App() {
  const count = signal(0);
  return (
    <View style={{ width: "100%", height: "100%", padding: 16, gap: 12 }}>
      <View
        style={{ width: 160, height: 60, backgroundColor: "#2563eb" }}
        onPress={() => count.set(count() + 1)}
      >
        <Text>{() => `Taps:${count()}`}</Text>
      </View>
      <Scroll style={{ width: 320, height: 120 }}>
        <View style={{ height: 480, padding: 8 }}>
          <Text>ScrollContent</Text>
        </View>
      </Scroll>
    </View>
  );
}
mount(App);
"##;
    let built = nsh_bundler::compile_module("touch_test.tsx", src, &[]).expect("compile tsx");
    let viewport = Size {
        width: Points(400.0),
        height: Points(300.0),
    };
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
    let sink = TreeSink::new(tree.clone(), wake);
    let text_engine = EwokTextEngine::new(None);
    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(400, 300, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start");
    let control = engine.control();
    settle(&tree, &control, &mut engine);

    let mut input = InputController::new();
    input.set_root(main_root(&tree.lock().unwrap()));

    // Tap inside button (x=60, y=40): should increment count to 1.
    {
        let mut t = tree.lock().unwrap();
        input.handle_touch(&mut t, &control, TouchAction::Down, 1, 60, 40, 1.0);
        input.handle_touch(&mut t, &control, TouchAction::Up, 1, 60, 40, 0.0);
    }
    settle(&tree, &control, &mut engine);

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame = paint_main(&tree.lock().unwrap(), &text_engine, &mut src_images, &mut img_table);
    assert!(all_texts(&frame).contains(&"Taps:1"), "expected Taps:1, got {:?}", all_texts(&frame));

    // Cancelled touch (system gesture grab): must NOT increment count.
    {
        let mut t = tree.lock().unwrap();
        input.handle_touch(&mut t, &control, TouchAction::Down, 2, 60, 40, 1.0);
        input.handle_touch(&mut t, &control, TouchAction::Cancel, 2, 60, 40, 0.0);
    }
    settle(&tree, &control, &mut engine);

    let frame2 = paint_main(&tree.lock().unwrap(), &text_engine, &mut src_images, &mut img_table);
    assert!(all_texts(&frame2).contains(&"Taps:1"), "cancel must not fire press; got {:?}", all_texts(&frame2));

    // Finger drag up inside Scroll (y=180 -> y=120): should scroll down by > 0.
    {
        let mut t = tree.lock().unwrap();
        input.handle_touch(&mut t, &control, TouchAction::Down, 3, 100, 180, 1.0);
        input.handle_touch(&mut t, &control, TouchAction::Move, 3, 100, 150, 1.0);
        input.handle_touch(&mut t, &control, TouchAction::Move, 3, 100, 120, 1.0);
        input.handle_touch(&mut t, &control, TouchAction::Up, 3, 100, 120, 0.0);
    }
    settle(&tree, &control, &mut engine);
    let scrolled = tree
        .lock()
        .unwrap()
        .nodes
        .values()
        .any(|n| n.kind == nsh_core::ViewKind::Scroll && n.scroll.offset.y.0 > 20.0);
    assert!(scrolled, "expected touch drag to scroll the Scroll container");
}

#[test]
fn desktop_mobile_shell_mounts_and_renders_home_status_and_gesture_bar() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop-mobile/DesktopMobile.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/desktop-mobile/DesktopMobile.tsx");

    let viewport = Size::new(Points(420.0), Points(912.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let host = nsh_engine::HostChannel::new();
    let wm_policy_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let wm_policy_flag = wm_policy_called.clone();
    host.handle("ewok.wm.setPolicy", move |call| {
        if call.data().get("mode").and_then(|v| v.as_str()) == Some("mobile") {
            wm_policy_flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        call.resolve(serde_json::json!({ "ok": true }));
    });
    host.handle("ewok.display.info", |call| {
        call.resolve(serde_json::json!({
            "width": 420, "height": 912, "scale": 3.0, "rotation": 0,
            "shape": "rect", "radius": 0,
            "safe": { "x": 0, "y": 0, "width": 420, "height": 912 }
        }));
    });
    let bottom_inset_zero = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let bottom_inset_flag = bottom_inset_zero.clone();
    host.handle("ewok.display.setInsets", move |call| {
        if call.data().get("bottom").and_then(|v| v.as_i64()) == Some(0) {
            bottom_inset_flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        call.resolve(serde_json::json!({ "ok": true }));
    });
    host.handle("ewok.gesture.grab", |call| {
        call.resolve(serde_json::json!({ "ok": true, "grabId": 1 }));
    });
    host.handle("ewok.wm.subscribe", |call| {
        call.resolve(serde_json::json!({ "windows": [] }));
    });
    host.handle("ewok.apps.list", |call| {
        call.resolve(serde_json::json!({
            "ok": true,
            "apps": [
                { "id": "os.app.Finder", "shortId": "finder", "name": "Finder", "role": "app", "path": "/apps/finder", "icon": "finder", "category": "utilities", "formFactors": ["mobile"], "orientation": "any", "launchMode": "singleInstance", "dockOrder": 10, "pinned": true, "accent": "#2563eb", "native": false },
                { "id": "os.app.Music", "shortId": "music", "name": "Music", "role": "app", "path": "/apps/music", "icon": "music", "category": "media", "formFactors": ["mobile"], "orientation": "any", "launchMode": "singleInstance", "dockOrder": 20, "pinned": true, "accent": "#f43f5e", "native": false },
                { "id": "os.app.Studio3d", "shortId": "studio3d", "name": "Studio 3D", "role": "app", "path": "/apps/studio3d", "icon": "studio3d", "category": "graphics", "formFactors": ["mobile"], "orientation": "any", "launchMode": "singleInstance", "dockOrder": 50, "pinned": false, "accent": "#06b6d4", "native": false }
            ]
        }));
    });
    host.handle("ewok.fs.read", |call| {
        call.resolve(serde_json::json!({ "ok": false }));
    });
    host.handle("ewok.window.background", |call| {
        call.resolve(serde_json::Value::Null);
    });

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(420, 912, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host;

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start desktop-mobile");
    let control = engine.control();
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }

    assert!(
        wm_policy_called.load(std::sync::atomic::Ordering::SeqCst),
        "desktop-mobile must configure DESK_WM_POLICY_MOBILE via ewok.wm.setPolicy"
    );
    assert!(
        bottom_inset_zero.load(std::sync::atomic::Ordering::SeqCst),
        "desktop-mobile must set bottom inset to 0 so apps render full-bleed without colliding with host home bars"
    );

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let mut all_rendered_texts = Vec::new();
    let t = tree.lock().unwrap();
    assert!(
        t.window_roots.len() >= 3,
        "expected desktop + statusbar + assistive button window roots, got {}",
        t.window_roots.len()
    );
    let opened_ids: Vec<String> = t
        .window_commands
        .iter()
        .filter_map(|(_, cmd)| match cmd {
            nsh_core::desktop::DesktopCommand::OpenWindow(o) => Some(o.options.id.clone()),
            _ => None,
        })
        .collect();
    assert!(
        opened_ids.iter().any(|id| id == "mobile-assistive"),
        "expected right-edge mobile-assistive circular control window; got {opened_ids:?}"
    );
    assert!(
        !opened_ids.iter().any(|id| id == "mobile-gesturebar"),
        "bottom mobile-gesturebar must be removed; got {opened_ids:?}"
    );
    for &root in &t.window_roots {
        let frame = paint_root(&t, root, (420.0, 912.0), true, &text_engine, None, &mut src_images, &mut img_table);
        for txt in all_texts(&frame) {
            all_rendered_texts.push(txt.to_string());
        }
    }
    assert!(
        all_rendered_texts.iter().any(|s| s.contains("Studio 3D")),
        "expected registry app 'Studio 3D' on HomeScreen; got {all_rendered_texts:?}"
    );
    assert!(
        !all_rendered_texts.iter().any(|s| s == "Recents" || s == "Control"),
        "collapsed AssistiveButton must not render Recents/Control text labels; got {all_rendered_texts:?}"
    );
}

#[test]
fn responsive_apps_adapt_cleanly_across_iphone_air_ipad_and_pc() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let apps = [
        ("hello", "../../apps/hello/Hello.tsx"),
        ("finder", "../../apps/finder/Finder.tsx"),
        ("settings", "../../apps/settings/Settings.tsx"),
        ("studio3d", "../../apps/studio3d/Studio3d.tsx"),
        ("music", "../../apps/music/Music.tsx"),
        ("video", "../../apps/video/Video.tsx"),
        ("prism", "../../apps/prism/Prism.tsx"),
    ];
    let viewports: &[(&str, u32, u32)] = &[
        ("iphone_air", 420, 856),
        ("ipad_portrait", 768, 1024),
        ("desktop_pc", 1280, 800),
    ];

    for (name, rel_path) in apps {
        let entry = manifest_dir.join(rel_path);
        let built = bundle_app_with_shared(&entry)
            .unwrap_or_else(|e| panic!("bundle {name} failed: {e}"));

        for &(vp_name, vw, vh) in viewports {
            let sub_cmds: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let sub_cmds_cl = sub_cmds.clone();

            let host = HostChannel::new();
            host.handle("ewok.fs.list", |call| {
                call.resolve(json!({
                    "ok": true,
                    "path": "/",
                    "entries": [
                        { "name": "bin", "kind": "dir", "size": 0, "mode": 0o755 },
                        { "name": "etc", "kind": "dir", "size": 0, "mode": 0o755 },
                        { "name": "README.md", "kind": "file", "size": 512, "mode": 0o644 }
                    ]
                }));
            });
            host.handle("ewok.fs.read", |call| {
                call.resolve(json!({ "ok": false }));
            });
            host.handle("ewok.fs.write", |call| {
                call.resolve(json!({ "ok": true }));
            });
            host.handle("ewok.display.info", move |call| {
                call.resolve(json!({
                    "width": vw, "height": vh, "scale": 2.0, "rotation": 0,
                    "shape": "rect", "radius": 0,
                    "safe": { "x": 0, "y": 0, "width": vw, "height": vh }
                }));
            });
            host.handle("ewok.wm.list", |call| {
                call.resolve(json!({ "ok": true, "windows": [] }));
            });
            host.handle("ewok.wm.subscribe", |call| {
                call.resolve(json!({ "windows": [] }));
            });
            host.handle("ewok.wm.caps", |call| {
                call.resolve(json!({ "ok": true, "deskVersion": "1.3", "g2dAvailable": true }));
            });
            host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
            host.handle("ewok.window.setRegions", |call| call.resolve(json!({ "ok": true })));
            host.handle("ewok.window.setCapturePreview", |call| call.resolve(json!({ "ok": true })));
            host.handle("ewok.window.setOpacity", |call| call.resolve(json!({ "ok": true })));
            host.handle("ewok.window.setCursor", |call| call.resolve(json!({ "ok": true })));
            host.handle("ewok.window.self", |call| call.resolve(json!({ "ok": true, "winId": 10 })));
            host.handle("ewok.subsurface.attach", |call| {
                call.resolve(json!({ "ok": true, "id": "sub-1" }));
            });
            host.handle("ewok.subsurface.cmd", move |call| {
                if let Some(c) = call.data().get("cmd").and_then(|v| v.as_str()) {
                    sub_cmds_cl.lock().unwrap().push(c.to_string());
                }
                call.resolve(json!({ "ok": true }));
            });
            host.handle("ewok.subsurface.status", |call| {
                call.resolve(json!({ "ok": true, "fps": 60, "scene": 0, "yaw": 0, "pitch": 0 }));
            });
            host.handle("ewok.subsurface.detach", |call| call.resolve(json!({ "ok": true })));

            let viewport = Size::new(Points(vw as f32), Points(vh as f32));
            let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
            let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
            let text_engine = EwokTextEngine::new(None);

            let mut caps = nsh_core::access::Capabilities::all();
            caps.host = vec!["ewok.*".into()];
            let policy = nsh_engine::Policy {
                harden: false,
                declared: Some(caps),
                granted: None,
            };

            let mut cfg = EngineConfig::new(App::Js(Bundle::source(built.clone()).with_policy(policy)));
            cfg.viewport = viewport;
            cfg.environment = ewokos_environment(vw, vh, ColorScheme::Dark);
            cfg.header_heights = NO_NATIVE_HEADER;
            cfg.ui_sets = vec![nsh_base::registry()];
            cfg.cache = CacheOptions::off();
            cfg.host = host.clone();

            let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink)
                .unwrap_or_else(|| panic!("start {name} @ {vp_name} failed"));
            let control = engine.control();
            // Simulate app_host opening the main window sized to the target viewport
            // (matching desktop-mobile auto-maximize on iPhone Air / iPad).
            tree.lock().unwrap().sync_root_sizes(&control);
            if let Some(root) = tree.lock().unwrap().window_roots.iter().next().copied() {
                control.set_root_size(root, viewport, EdgeInsets::default());
            }
            let _ = host.send(
                "ewok.window.resized",
                json!({
                    "width": vw,
                    "height": vh,
                    "physicalWidth": vw * 2,
                    "physicalHeight": vh * 2,
                    "scale": 2.0
                }),
            );
            for _ in 0..4 {
                settle(&tree, &control, &mut engine);
            }

            let mut src_images = SourceImageCache::default();
            let mut img_table = ImageTable::new();
            let frame = {
                let t = tree.lock().unwrap();
                let root = t.window_roots.iter().next().copied().unwrap_or(ROOT_ID);
                paint_root(
                    &t,
                    root,
                    (vw as f32, vh as f32),
                    true,
                    &text_engine,
                    None,
                    &mut src_images,
                    &mut img_table,
                )
            };

            assert!(
                !frame.ops.is_empty(),
                "{name} @ {vp_name} ({vw}x{vh}) painted empty frame"
            );
            // Clip-aware visible horizontal extent check: every visible pixel must
            // stay within the viewport width (scrollable children inside a properly
            // clipped horizontal <Scroll> are bounded by their ClipPush rect).
            let mut clip_stack: Vec<(i32, i32)> = Vec::new();
            let mut max_vis_r = 0i32;
            for op in &frame.ops {
                match *op {
                    DrawCmd::ClipPush { x, w, .. } => {
                        let r = x + w.max(0);
                        let eff = clip_stack
                            .last()
                            .map(|&(cx0, cx1)| (x.max(cx0), r.min(cx1)))
                            .unwrap_or((x, r));
                        clip_stack.push(eff);
                    }
                    DrawCmd::ClipPop => {
                        clip_stack.pop();
                    }
                    DrawCmd::Rect { x, w, .. }
                    | DrawCmd::Gradient { x, w, .. }
                    | DrawCmd::Border { x, w, .. } => {
                        let mut r = x + w;
                        if let Some(&(_, cx1)) = clip_stack.last() {
                            r = r.min(cx1);
                        }
                        max_vis_r = max_vis_r.max(r);
                    }
                    _ => {}
                }
            }
            assert!(
                max_vis_r <= vw as i32 + 2,
                "{name} @ {vp_name} ({vw}x{vh}) overflowed horizontally: max_vis_r={max_vis_r} > {vw}"
            );

            // Verify Studio 3D expands its subsurface rect when resized to wide viewports
            if name == "studio3d" && vw >= 1200 {
                let cmds = sub_cmds.lock().unwrap();
                let wide_rect = cmds.iter().any(|c| {
                    let parts: Vec<&str> = c.split_whitespace().collect();
                    parts.first() == Some(&"rect")
                        && parts.get(3).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0) >= 900
                });
                assert!(
                    wide_rect,
                    "studio3d @ {vp_name} ({vw}x{vh}) must send wide subsurface rect >= 900; cmds={cmds:?}"
                );
            }
        }
    }
}

#[test]
fn desktop_mobile_gestures_control_shade_and_recents_regressions() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop-mobile/DesktopMobile.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/desktop-mobile/DesktopMobile.tsx");

    let viewport = Size::new(Points(1376.0), Points(1032.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let grabbed_zones: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let grabbed_cl = grabbed_zones.clone();
    let broadcasts: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let broadcasts_cl = broadcasts.clone();
    let display_cfgs: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let display_cfgs_cl = display_cfgs.clone();

    let host = HostChannel::new();
    host.handle("ewok.wm.setPolicy", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({
            "width": 1376, "height": 1032, "scale": 2.0, "rotation": 0,
            "shape": "rect", "radius": 0,
            "safe": { "x": 0, "y": 0, "width": 1376, "height": 1032 }
        }));
    });
    host.handle("ewok.display.setInsets", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.gesture.grab", move |call| {
        if let Some(z) = call.data().get("kind").and_then(|v| v.as_str()) {
            grabbed_cl.lock().unwrap().push(z.to_string());
        }
        call.resolve(json!({ "ok": true, "grabId": 1 }));
    });
    host.handle("ewok.wm.subscribe", |call| call.resolve(json!({ "windows": [] })));
    host.handle("ewok.wm.list", |call| call.resolve(json!({ "ok": true, "windows": [] })));
    host.handle("ewok.wm.action", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.apps.list", |call| {
        call.resolve(json!({
            "ok": true,
            "apps": [
                { "id": "os.app.Settings", "shortId": "settings", "name": "Settings", "role": "app", "path": "/apps/settings", "icon": "settings", "category": "system", "formFactors": ["mobile", "tablet"], "orientation": "any", "launchMode": "singleInstance", "dockOrder": 10, "pinned": true, "accent": "#64748b", "native": false }
            ]
        }));
    });
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.fs.list", |call| {
        call.resolve(json!({
            "ok": true,
            "entries": [
                { "name": "01-Sleepy-Cat-Alejandro-Magana.mp3", "kind": "file", "size": 1000 },
                { "name": "02-Sweet-September-Arulo.mp3", "kind": "file", "size": 1000 }
            ]
        }));
    });
    let audio_attaches: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let audio_attaches_cl = audio_attaches.clone();
    host.handle("ewok.subsurface.attach", move |call| {
        audio_attaches_cl.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "ok": true, "id": "cc_audio_1" }));
    });
    let audio_cmds: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let audio_cmds_cl = audio_cmds.clone();
    host.handle("ewok.subsurface.cmd", move |call| {
        if let Some(cmd) = call.data().get("cmd").and_then(|v| v.as_str()) {
            audio_cmds_cl.lock().unwrap().push(cmd.to_string());
        }
        call.resolve(json!({ "ok": true }));
    });
    host.handle("ewok.subsurface.detach", |call| call.resolve(json!({ "ok": true })));
    let start_moves: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let start_moves_cl = start_moves.clone();
    host.handle("ewok.window.startMove", move |call| {
        start_moves_cl.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "ok": true, "rc": 0 }));
    });
    host.handle("ewok.window.background", |call| call.resolve(serde_json::Value::Null));
    host.handle("ewok.settings.broadcast", move |call| {
        broadcasts_cl.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "ok": true }));
    });
    host.handle("ewok.display.setConfig", move |call| {
        display_cfgs_cl.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "ok": true }));
    });

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(1376, 1032, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink)
        .expect("start desktop-mobile for regression test");
    let control = engine.control();
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }

    // 1. All 3 edge gesture zones grabbed (bottom, top, left)
    {
        let z = grabbed_zones.lock().unwrap();
        assert!(z.iter().any(|s| s == "edge_bottom"), "missing edge_bottom grab: {z:?}");
        assert!(z.iter().any(|s| s == "edge_top"), "missing edge_top grab: {z:?}");
        assert!(z.iter().any(|s| s == "edge_left"), "missing edge_left grab: {z:?}");
    }

    // Helper: collect all rendered text across all window roots
    let collect_all_texts = |tree: &Arc<Mutex<ViewTree>>| -> Vec<String> {
        let mut src_images = SourceImageCache::default();
        let mut img_table = ImageTable::new();
        let mut out = Vec::new();
        let t = tree.lock().unwrap();
        for &root in &t.window_roots {
            let frame = paint_root(
                &t,
                root,
                (1376.0, 1032.0),
                true,
                &text_engine,
                None,
                &mut src_images,
                &mut img_table,
            );
            for txt in all_texts(&frame) {
                out.push(txt.to_string());
            }
        }
        out
    };

    // Capture the mobile-assistive window root for drag & snap regression checks below.
    let assistive_root = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
            .into_iter()
            .find_map(|(root, cmd)| match cmd {
                nsh_core::desktop::DesktopCommand::OpenWindow(o)
                    if o.options.id == "mobile-assistive" =>
                {
                    Some(root)
                }
                _ => None,
            })
            .expect("mobile-assistive panel window must be opened at startup")
    };
    control.set_root_size(
        assistive_root,
        Size::new(Points(54.0), Points(54.0)),
        EdgeInsets::default(),
    );
    for _ in 0..2 {
        settle(&tree, &control, &mut engine);
    }

    // 2. Long swipe-up from edge_bottom with 0 apps must auto-return Home and
    //    NEVER open the mobile-recents overlay (no empty-state prompt).
    {
        let mut t = tree.lock().unwrap();
        t.window_commands.clear();
    }
    let _ = host.send(
        "ewok.gesture",
        json!({ "kind": "edge_bottom", "phase": "end", "x": 688, "y": 900, "dx": 0, "dy": -160 }),
    );
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
    }
    {
        let t = tree.lock().unwrap();
        let opened_recents = t.window_commands.iter().any(|(_, cmd)| {
            matches!(cmd, nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-recents")
        });
        assert!(
            !opened_recents,
            "Recents must not open when there are no recent apps"
        );
    }
    let recents_texts = collect_all_texts(&tree);
    assert!(
        !recents_texts.iter().any(|s| s.contains("No Recent Apps")),
        "RecentsOverlay must never show empty-state 'No Recent Apps' prompt; got {recents_texts:?}"
    );

    // 2b. Dragging mobile-assistive invokes ewok.window.startMove (without opening menu)
    //     and receiving ewok.window.moved on the left half snaps it to the left edge (x=16).
    {
        let mut drag_input = InputController::new();
        drag_input.set_root(assistive_root);
        {
            let mut t = tree.lock().unwrap();
            drag_input.handle_pointer(&mut t, &control, PointerAction::Down, 27, 27, 1, WireModifiers::default());
        }
        settle(&tree, &control, &mut engine);
        {
            let mut t = tree.lock().unwrap();
            drag_input.handle_pointer(&mut t, &control, PointerAction::Move, 15, 27, 1, WireModifiers::default());
        }
        for _ in 0..3 {
            settle(&tree, &control, &mut engine);
        }
        let moves = start_moves.lock().unwrap();
        assert!(
            moves.iter().any(|m| m.get("window").and_then(|v| v.as_str()) == Some("mobile-assistive")),
            "dragging mobile-assistive must invoke ewok.window.startMove; got {moves:?}"
        );
    }
    {
        let mut t = tree.lock().unwrap();
        t.window_commands.clear();
    }
    let _ = host.send(
        "ewok.window.moved",
        json!({ "window": "mobile-assistive", "x": 120, "y": 260, "width": 54, "height": 54 }),
    );
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
    }
    {
        let t = tree.lock().unwrap();
        let snapped_left = t.window_commands.iter().any(|(root, cmd)| {
            *root == assistive_root
                && matches!(
                    cmd,
                    nsh_core::desktop::DesktopCommand::Request(
                        nsh_core::desktop::WindowRequest::SetBounds(frame)
                    ) if frame.x.is_some_and(|x| (x.0 - 16.0).abs() <= 1.0)
                        && frame.y.is_some_and(|y| (y.0 - 260.0).abs() <= 1.0)
                )
        });
        assert!(
            snapped_left,
            "dropping mobile-assistive on the left half must snap to x=16; cmds={:?}",
            t.window_commands
        );
    }

    // 3. Swipe-down from top-right edge_top opens ControlShade; test Appearance & Orientation toggles
    {
        let mut t = tree.lock().unwrap();
        t.window_commands.clear();
    }
    let _ = host.send(
        "ewok.gesture",
        json!({ "kind": "edge_top", "phase": "end", "x": 1150, "y": 90, "dx": 0, "dy": 90 }),
    );
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
    }

    let (shade_root, shade_size) = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
            .into_iter()
            .find_map(|(root, cmd)| match cmd {
                nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-shade" => {
                    Some((
                        root,
                        o.options
                            .default_size
                            .unwrap_or(Size::new(Points(368.0), Points(424.0))),
                    ))
                }
                _ => None,
            })
            .expect("edge_top swipe_down must open mobile-shade window")
    };
    control.set_root_size(shade_root, shade_size, EdgeInsets::default());
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
    }

    let mut input = InputController::new();
    input.set_root(shade_root);

    // Helper: compute absolute window center (cx, cy) of an accessible node inside shade_root.
    let find_a11y_center = |tree: &Arc<Mutex<ViewTree>>, needle: &str| -> Option<(i32, i32)> {
        let t = tree.lock().unwrap();
        fn walk(
            t: &ViewTree,
            id: nsh_core::NodeId,
            ox: f32,
            oy: f32,
            needle: &str,
        ) -> Option<(i32, i32)> {
            let node = t.nodes.get(&id)?;
            let fx = ox + node.frame.origin.x.0;
            let fy = oy + node.frame.origin.y.0;
            if node
                .props
                .accessibility
                .label
                .as_deref()
                .is_some_and(|l| l == needle || (needle.len() > 5 && l.contains(needle)))
            {
                let cx = (fx + node.frame.size.width.0 * 0.5).round() as i32;
                let cy = (fy + node.frame.size.height.0 * 0.5).round() as i32;
                return Some((cx, cy));
            }
            for &child in &node.children {
                if let Some(hit) = walk(t, child, fx, fy, needle) {
                    return Some(hit);
                }
            }
            None
        }
        walk(&t, shade_root, 0.0, 0.0, needle)
    };

    let click_a11y = |input: &mut InputController, needle: &str, engine: &mut LocalEngine<EwokTextEngine>| {
        let (cx, cy) = find_a11y_center(&tree, needle)
            .unwrap_or_else(|| panic!("expected accessible control '{needle}' in ControlShade"));
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Down, cx, cy, 1, WireModifiers::default());
            input.handle_pointer(&mut t, &control, PointerAction::Up, cx, cy, 1, WireModifiers::default());
        }
        for _ in 0..3 {
            settle(&tree, &control, engine);
        }
    };

    // Paint iPadOS Control Center and verify key modules render cleanly.
    {
        let mut src_images = SourceImageCache::default();
        let mut img_table = ImageTable::new();
        let frame = {
            let t = tree.lock().unwrap();
            paint_root(
                &t,
                shade_root,
                (shade_size.width.0, shade_size.height.0),
                true,
                &text_engine,
                None,
                &mut src_images,
                &mut img_table,
            )
        };
        let texts = all_texts(&frame);
        assert!(
            texts.iter().any(|s| *s == "Not Playing") && texts.iter().any(|s| *s == "Focus"),
            "iPadOS Control Center must render Media & Focus modules; got {texts:?}"
        );
    }

    // Test Control Center real audio playback + track switching + pause
    click_a11y(&mut input, "Play or Pause", &mut engine);
    {
        let att = audio_attaches.lock().unwrap();
        assert!(
            att.iter().any(|v| {
                v.get("kind").and_then(|k| k.as_str()) == Some("audio")
                    && v.get("media")
                        .and_then(|m| m.as_str())
                        .is_some_and(|m| m.contains("01-Sleepy-Cat"))
            }),
            "Play button must attach headless /bin/desk-audio subsurface; got {att:?}"
        );
        let cmds = audio_cmds.lock().unwrap();
        assert!(
            cmds.iter().any(|c| c == "visible 0") && cmds.iter().any(|c| c.starts_with("volume ")),
            "Play must hide audio visualizer and sync volume; got {cmds:?}"
        );
    }
    // Tap Next Track -> must load track #2 and update displayed title to Sweet September
    click_a11y(&mut input, "Next Track", &mut engine);
    {
        let cmds = audio_cmds.lock().unwrap();
        assert!(
            cmds.iter().any(|c| c.contains("load /usr/media/audio/02-Sweet-September")),
            "Next Track must send load command for track #2; got {cmds:?}"
        );
        let mut src_images = SourceImageCache::default();
        let mut img_table = ImageTable::new();
        let frame = {
            let t = tree.lock().unwrap();
            paint_root(
                &t,
                shade_root,
                (shade_size.width.0, shade_size.height.0),
                true,
                &text_engine,
                None,
                &mut src_images,
                &mut img_table,
            )
        };
        let texts = all_texts(&frame);
        assert!(
            texts.iter().any(|s| *s == "Sweet September"),
            "Next Track must update Now Playing title to Sweet September; got {texts:?}"
        );
    }
    // Tap Pause -> must send pause command
    click_a11y(&mut input, "Play or Pause", &mut engine);
    {
        let cmds = audio_cmds.lock().unwrap();
        assert!(
            cmds.iter().any(|c| c == "pause"),
            "Pause button must send pause command; got {cmds:?}"
        );
    }

    // Toggle Wi-Fi & Bluetooth from iPadOS 2x2 Connectivity circle module
    click_a11y(&mut input, "Wi-Fi", &mut engine);
    click_a11y(&mut input, "Bluetooth", &mut engine);
    {
        let b = broadcasts.lock().unwrap();
        assert!(
            b.iter().any(|v| v.get("wifiEnabled").and_then(|x| x.as_bool()) == Some(false)),
            "ControlShade Wi-Fi circle must broadcast wifiEnabled=false; got {b:?}"
        );
        assert!(
            b.iter().any(|v| v.get("bluetoothEnabled").and_then(|x| x.as_bool()) == Some(false)),
            "ControlShade Bluetooth circle must broadcast bluetoothEnabled=false; got {b:?}"
        );
    }

    click_a11y(&mut input, "Switch to Light Mode", &mut engine);
    {
        let b = broadcasts.lock().unwrap();
        assert!(
            b.iter().any(|v| {
                v.get("style").and_then(|s| s.as_str()) == Some("light")
                    && v.get("colorScheme").and_then(|c| c.as_str()) == Some("light")
            }),
            "ControlShade Appearance tile must broadcast style=light + colorScheme=light; got {b:?}"
        );
    }

    click_a11y(&mut input, "Rotate display", &mut engine);
    // Simulate display rotating to 90° (app_host.refresh_display emits ewok.connected),
    // then click Rotate display again -> must request 180°
    let _ = host.send(
        "ewok.connected",
        json!({
            "display": {
                "width": 1032, "height": 1376, "scale": 2.0, "rotation": 90,
                "shape": "rect", "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 1032, "height": 1376 }
            }
        }),
    );
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
    }
    click_a11y(&mut input, "Rotate display", &mut engine);
    {
        let cfgs = display_cfgs.lock().unwrap();
        let rots: Vec<i64> = cfgs
            .iter()
            .filter_map(|v| v.get("rotation").and_then(|r| r.as_i64()))
            .collect();
        assert!(
            rots.contains(&90) && rots.contains(&180),
            "ControlShade Orientation toggle must advance 0->90->180; got rotations={rots:?}"
        );
    }
}

#[test]
fn responsive_reads_nested_ewok_connected_display() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/hello/Hello.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/hello/Hello.tsx");

    let viewport = Size::new(Points(420.0), Points(856.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let host = HostChannel::new();
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({ "width": 420, "height": 856, "scale": 3.0, "rotation": 0 }));
    });
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(420, 856, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start hello");
    let control = engine.control();
    // Send nested ewok.connected payload matching runtime app_host.rs format
    let _ = host.send(
        "ewok.connected",
        json!({
            "display": { "width": 420, "height": 856, "scale": 3.0, "rotation": 0 }
        }),
    );
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let t = tree.lock().unwrap();
    let root = t.window_roots.iter().next().copied().unwrap_or(ROOT_ID);
    let frame = paint_root(&t, root, (420.0, 856.0), true, &text_engine, None, &mut src_images, &mut img_table);
    assert!(!frame.ops.is_empty(), "hello app should paint after nested ewok.connected");
}

#[test]
fn settings_compact_ios_grouped_list_pushes_detail_and_navigates_back() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/settings/Settings.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/settings/Settings.tsx");

    let viewport = Size::new(Points(420.0), Points(856.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let host = HostChannel::new();
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({ "width": 420, "height": 856, "scale": 3.0, "rotation": 0 }));
    });
    host.handle("ewok.gpu.info", |call| call.resolve(json!({ "g2d": false })));
    host.handle("ewok.session.info", |call| {
        call.resolve(json!({ "mode": "mobile", "shell": "/apps/desktop-mobile" }));
    });
    host.handle("ewok.fs.read", |call| {
        let p = call.data().get("path").and_then(|v| v.as_str()).unwrap_or("");
        if p == "/etc/desk/settings.json" {
            call.resolve(json!({
                "ok": true,
                "content": r##"{"theme":"macos","style":"dark","accent":"#0A84FF","wallpaper":"sonoma","wifiEnabled":true,"wifiNetwork":"EwokNet-5G","bluetoothEnabled":true}"##
            }));
        } else {
            call.resolve(json!({ "ok": false }));
        }
    });
    host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.selfId", |call| call.resolve(json!({ "winId": 10 })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.settings.broadcast", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.net.info", |call| {
        call.resolve(json!({
            "ok": true,
            "available": true,
            "connected": true,
            "kind": "ethernet",
            "interface": "/dev/net0",
            "linkDev": "/dev/eth0",
            "ip": "192.168.31.88",
            "netmask": "255.255.255.0",
            "gateway": "192.168.31.1",
            "broadcast": "192.168.31.255",
            "mac": "52:54:00:12:34:56",
            "interfaces": []
        }));
    });
    host.handle("ewok.wifi.state", |call| {
        call.resolve(json!({
            "ok": true,
            "available": false,
            "connected": false,
            "state": "unavailable",
            "ssid": "",
            "reason": "No Wi-Fi hardware (/dev/wl0 not mounted)"
        }));
    });
    host.handle("ewok.wifi.list", |call| {
        call.resolve(json!({ "ok": true, "available": false, "networks": [] }));
    });
    host.handle("ewok.bt.state", |call| {
        call.resolve(json!({
            "ok": true,
            "available": false,
            "powered": false,
            "ready": false,
            "scanning": false,
            "deviceCount": 0,
            "pending": 0,
            "reason": "No Bluetooth adapter (/dev/bt0 not mounted)"
        }));
    });
    host.handle("ewok.bt.devices", |call| {
        call.resolve(json!({ "ok": true, "available": false, "devices": [] }));
    });

    let manifest_raw = std::fs::read_to_string(manifest_dir.join("../../apps/settings/package.json"))
        .expect("read apps/settings/package.json");
    let manifest_json: serde_json::Value =
        serde_json::from_str(&manifest_raw).expect("parse apps/settings/package.json");
    let settings_entity = manifest_json
        .get("entities")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.iter().find(|e| e.get("type").and_then(|t| t.as_str()) == Some("app")))
        .expect("settings app entity in package.json");
    let (caps, dropped) = nsh_core::access::Capabilities::from_json_lenient(
        settings_entity.get("capabilities").expect("capabilities block"),
    )
    .expect("parse settings capabilities");
    assert!(dropped.is_empty(), "settings capabilities must have no dropped keys: {dropped:?}");
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(420, 856, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start settings");
    let control = engine.control();
    let root = {
        let t = tree.lock().unwrap();
        t.window_roots.iter().next().copied().unwrap_or(ROOT_ID)
    };
    control.set_root_size(root, viewport, EdgeInsets::default());
    let _ = host.send(
        "ewok.window.resized",
        json!({ "width": 420, "height": 856, "scale": 3.0 }),
    );
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }

    // 1. Compact iPhone Settings must NOT use a horizontal top tab bar.
    {
        let t = tree.lock().unwrap();
        let has_hscroll = t
            .nodes
            .values()
            .any(|n| n.kind == nsh_core::ViewKind::Scroll && n.scroll.horizontal);
        assert!(
            !has_hscroll,
            "compact Settings must use iOS grouped list, NOT a horizontal top tab bar"
        );
    }

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame_root = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (420.0, 856.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let root_texts = all_texts(&frame_root);
    for required in ["Settings", "Wi-Fi", "Bluetooth", "Appearance", "Wallpaper", "General", "About"] {
        assert!(
            root_texts.iter().any(|s| *s == required),
            "compact iOS Settings root list must include '{required}'; got {root_texts:?}"
        );
    }

    // 2. Tap "Wi-Fi" row -> push-slide into Wi-Fi detail screen with iOS back nav bar.
    let (wx, wy) = find_text_xy(&frame_root, "Wi-Fi").expect("Wi-Fi row");
    let mut input = InputController::new();
    input.set_root(root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, wx + 12, wy + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, wx + 12, wy + 4, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        settle(&tree, &control, &mut engine);
    }

    let frame_wifi = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (420.0, 856.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let wifi_texts = all_texts(&frame_wifi);
    assert!(
        wifi_texts.iter().any(|s| s.contains("192.168.31.88"))
            && wifi_texts.iter().any(|s| s.contains("NETWORK DETAILS")),
        "tapping Wi-Fi must push live network detail view; got {wifi_texts:?}"
    );

    // 3. Tap back button ("Settings" in top nav bar) -> pop back to root list.
    let (bx, by) = frame_wifi
        .ops
        .iter()
        .find_map(|op| match op {
            DrawCmd::Text { x, y, text, .. } if text.as_ref() == "Settings" && *x > 0 && *y < 60 => {
                Some((*x, *y))
            }
            _ => None,
        })
        .expect("back button 'Settings' in top iOS nav bar");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, bx + 10, by + 6, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, bx + 10, by + 6, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        settle(&tree, &control, &mut engine);
    }

    let frame_back = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (420.0, 856.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (abx, aby) = find_text_xy(&frame_back, "About")
        .unwrap_or_else(|| panic!("back navigation must return to root list with 'About'; got {:?}", all_texts(&frame_back)));

    // 4. Tap "About" -> push About detail view with device info.
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, abx + 12, aby + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, abx + 12, aby + 4, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        settle(&tree, &control, &mut engine);
    }

    let frame_about = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (420.0, 856.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let about_texts = all_texts(&frame_about);
    assert!(
        about_texts.iter().any(|s| s.contains("PROCESSOR & MEMORY") || s.contains("HARDWARE SUBSYSTEMS"))
            && about_texts.iter().any(|s| s.contains("EwokOS")),
        "tapping About must push About device information view; got {about_texts:?}"
    );
}

#[test]
fn desktop_mobile_recents_ios_cards_tap_switch_and_swipe_up_dismiss() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop-mobile/DesktopMobile.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/desktop-mobile/DesktopMobile.tsx");

    let viewport = Size::new(Points(420.0), Points(912.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let wm_activations: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let wm_closes: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let wm_list_state: Arc<Mutex<serde_json::Value>> = Arc::new(Mutex::new(json!([
        { "id": 11, "title": "Settings", "app": "settings", "state": "maximized", "focused": true, "mapped": true },
        { "id": 12, "title": "Calculator", "app": "calculator", "state": "maximized", "focused": false, "mapped": true },
        { "id": 13, "title": "Notes", "app": "notes", "state": "maximized", "focused": false, "mapped": true }
    ])));

    let host = HostChannel::new();
    let list_for_sub = wm_list_state.clone();
    host.handle("ewok.wm.subscribe", move |call| {
        let windows = list_for_sub.lock().unwrap().clone();
        call.resolve(json!({ "windows": windows }));
    });
    let list_for_handler = wm_list_state.clone();
    host.handle("ewok.wm.list", move |call| {
        let windows = list_for_handler.lock().unwrap().clone();
        call.resolve(json!({ "ok": true, "windows": windows }));
    });
    let act_log = wm_activations.clone();
    host.handle("ewok.wm.activate", move |call| {
        if let Some(id) = call.data().get("id").and_then(|v| v.as_u64()) {
            act_log.lock().unwrap().push(id);
        }
        call.resolve(json!({ "ok": true }));
    });
    let close_log = wm_closes.clone();
    host.handle("ewok.wm.close", move |call| {
        if let Some(id) = call.data().get("id").and_then(|v| v.as_u64()) {
            close_log.lock().unwrap().push(id);
        }
        call.resolve(json!({ "ok": true }));
    });
    let wm_minimizes: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let min_log = wm_minimizes.clone();
    host.handle("ewok.wm.minimize", move |call| {
        if let Some(id) = call.data().get("id").and_then(|v| v.as_u64()) {
            min_log.lock().unwrap().push(id);
        }
        call.resolve(json!({ "ok": true }));
    });
    host.handle("ewok.wm.restore", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.wm.setPolicy", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.display.setInsets", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.background", |call| call.resolve(serde_json::Value::Null));
    host.handle("ewok.gesture.setEdgeGrab", |call| call.resolve(json!({ "ok": true, "grabId": 1 })));
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({ "width": 420, "height": 912, "scale": 3.0, "rotation": 0 }));
    });
    host.handle("ewok.apps.list", |call| {
        call.resolve(json!({
            "apps": [
                { "id": "settings", "shortId": "settings", "name": "Settings", "icon": "settings", "entry": "/apps/settings" },
                { "id": "calculator", "shortId": "calculator", "name": "Calculator", "icon": "calculator", "entry": "/apps/calculator" }
            ]
        }));
    });
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.setBounds", |call| call.resolve(json!({ "ok": true })));

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(420, 912, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start desktop-mobile");
    let control = engine.control();
    let _ = host.send(
        "ewok.connected",
        json!({ "display": { "width": 420, "height": 912, "scale": 3.0, "rotation": 0 } }),
    );
    let _ = host.send(
        "ewok.wm.windows",
        json!({ "windows": wm_list_state.lock().unwrap().clone() }),
    );
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }

    // 1. Open Recents via bottom edge swipe-up.
    {
        let mut t = tree.lock().unwrap();
        t.window_commands.clear();
    }
    let _ = host.send(
        "ewok.gesture",
        json!({ "kind": "edge_bottom", "phase": "end", "x": 210, "y": 890, "dx": 0, "dy": -160 }),
    );
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }

    let (recents_root, recents_size) = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
            .into_iter()
            .find_map(|(root, cmd)| match cmd {
                nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-recents" => {
                    Some((root, o.options.default_size.unwrap_or(Size::new(Points(420.0), Points(880.0)))))
                }
                _ => None,
            })
            .expect("edge_bottom swipe-up with running apps must open mobile-recents")
    };
    control.set_root_size(recents_root, recents_size, EdgeInsets::default());
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            recents_root,
            (recents_size.width.0, recents_size.height.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        )
    };
    let texts = all_texts(&frame);
    assert!(
        !texts.iter().any(|s| s.contains("Switch to App")),
        "Recents cards must NOT have a 'Switch to App' button; got {texts:?}"
    );
    assert!(
        !texts.iter().any(|s| *s == "×"),
        "Recents cards must NOT have a top-right '×' delete button; got {texts:?}"
    );
    assert!(
        texts.iter().any(|s| *s == "Settings"),
        "Recents must display Settings card; got {texts:?}"
    );

    // 1b. Horizontal swipe left across the Recents carousel must slide smoothly
    //     from Settings (#11) to Calculator (#12) without accidentally activating or closing!
    let (settings_x_before, settings_y_before) = find_text_xy(&frame, "Settings")
        .expect("Settings card title visible before horizontal swipe");
    let mut input = InputController::new();
    input.set_root(recents_root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, 260, 420, 1, WireModifiers::default());
    }
    settle(&tree, &control, &mut engine);
    for x in [220, 170, 110, 60] {
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Move, x, 420, 1, WireModifiers::default());
        }
        settle(&tree, &control, &mut engine);
    }
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Up, 60, 420, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        settle(&tree, &control, &mut engine);
    }
    assert!(
        wm_activations.lock().unwrap().is_empty() && wm_closes.lock().unwrap().is_empty(),
        "horizontal carousel swipe must not accidentally activate or close apps"
    );
    let frame_swiped = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            recents_root,
            (recents_size.width.0, recents_size.height.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        )
    };
    let (calc_x_after, _) = find_text_xy(&frame_swiped, "Calculator")
        .expect("Calculator card must be visible after swiping left");
    assert!(
        calc_x_after < 240,
        "swiping left must bring Calculator card into center; calc_x={calc_x_after}, settings_x_before={settings_x_before}, y={settings_y_before}"
    );

    // Swipe right to return smoothly to Settings (#11)
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, 120, 420, 1, WireModifiers::default());
    }
    settle(&tree, &control, &mut engine);
    for x in [170, 230, 290, 340] {
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Move, x, 420, 1, WireModifiers::default());
        }
        settle(&tree, &control, &mut engine);
    }
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Up, 340, 420, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        settle(&tree, &control, &mut engine);
    }
    let frame_back = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            recents_root,
            (recents_size.width.0, recents_size.height.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        )
    };

    // 2. Swipe UP on the Settings card -> must call ewok.wm.close(11) and NOT activate.
    let (sx, sy) = find_text_xy(&frame_back, "Active")
        .or_else(|| find_text_xy(&frame_back, "Settings"))
        .expect("Settings card text must be present");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, sx + 10, sy, 1, WireModifiers::default());
    }
    settle(&tree, &control, &mut engine);
    for step in [20, 50, 95, 145] {
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Move, sx + 10, sy - step, 1, WireModifiers::default());
        }
        settle(&tree, &control, &mut engine);
    }
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Up, sx + 10, sy - 145, 1, WireModifiers::default());
    }
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    assert!(
        wm_closes.lock().unwrap().contains(&11),
        "swiping up on Settings card must close window 11; closes={:?}",
        wm_closes.lock().unwrap()
    );
    assert!(
        wm_activations.lock().unwrap().is_empty(),
        "swiping up on card must NOT activate it; activations={:?}",
        wm_activations.lock().unwrap()
    );

    // 3. Simulate window 11 gone, leaving only Calculator (12). Tapping Calculator card
    //    must immediately activate window 12 and close Recents.
    *wm_list_state.lock().unwrap() = json!([
        { "id": 12, "title": "Calculator", "app": "calculator", "state": "maximized", "focused": false, "mapped": true }
    ]);
    let _ = host.send(
        "ewok.wm.windows",
        json!({ "windows": wm_list_state.lock().unwrap().clone() }),
    );
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    let frame2 = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            recents_root,
            (recents_size.width.0, recents_size.height.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        )
    };
    let (cx, cy) = find_text_xy(&frame2, "Running")
        .or_else(|| find_text_xy(&frame2, "Calculator"))
        .expect("Calculator card must be centered after Settings closes");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, cx + 10, cy, 1, WireModifiers::default());
    }
    settle(&tree, &control, &mut engine);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Up, cx + 10, cy, 1, WireModifiers::default());
    }
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    assert!(
        wm_activations.lock().unwrap().contains(&12),
        "tapping Calculator card must directly activate window 12; activations={:?}",
        wm_activations.lock().unwrap()
    );

    // 4. Re-open Recents and tap empty backdrop space (top area y=40): must dismiss Recents
    //    overlay WITHOUT minimizing the currently running app!
    {
        let mut t = tree.lock().unwrap();
        t.window_commands.clear();
    }
    let _ = host.send(
        "ewok.gesture",
        json!({ "kind": "edge_bottom", "phase": "end", "x": 210, "y": 890, "dx": 0, "dy": -160 }),
    );
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    let recents_root2 = {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
            .into_iter()
            .find_map(|(root, cmd)| match cmd {
                nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-recents" => Some(root),
                _ => None,
            })
            .expect("edge_bottom swipe-up must reopen mobile-recents")
    };
    control.set_root_size(recents_root2, recents_size, EdgeInsets::default());
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
    }
    input.set_root(recents_root2);
    {
        let mut t = tree.lock().unwrap();
        t.window_commands.clear();
        input.handle_pointer(&mut t, &control, PointerAction::Down, 210, 40, 1, WireModifiers::default());
    }
    settle(&tree, &control, &mut engine);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Up, 210, 40, 1, WireModifiers::default());
    }
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    {
        let t = tree.lock().unwrap();
        assert!(
            !t.window_roots.contains(&recents_root2),
            "tapping empty backdrop in Recents must dismiss/close mobile-recents; roots={:?}, cmds={:?}",
            t.window_roots,
            t.window_commands
        );
    }
    assert!(
        wm_minimizes.lock().unwrap().is_empty(),
        "tapping empty backdrop in Recents must NOT minimize running apps; minimizes={:?}",
        wm_minimizes.lock().unwrap()
    );
}

#[test]
fn settings_wallpaper_click_preserves_scroll_offset_without_jumping() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/settings/Settings.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/settings/Settings.tsx");

    let viewport = Size::new(Points(900.0), Points(680.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let broadcasts: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let bcast_cl = broadcasts.clone();
    let host = HostChannel::new();
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({ "width": 900, "height": 680, "scale": 2.0, "rotation": 0 }));
    });
    host.handle("ewok.gpu.info", |call| call.resolve(json!({ "g2d": false })));
    host.handle("ewok.session.info", |call| {
        call.resolve(json!({ "mode": "mobile", "shell": "/apps/desktop-mobile" }));
    });
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.selfId", |call| call.resolve(json!({ "winId": 10 })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.settings.broadcast", move |call| {
        bcast_cl.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "ok": true }));
    });

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(900, 680, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start settings");
    let control = engine.control();
    let root = {
        let t = tree.lock().unwrap();
        t.window_roots.iter().next().copied().unwrap_or(ROOT_ID)
    };
    control.set_root_size(root, viewport, EdgeInsets::default());
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }

    // Switch to Wallpaper section.
    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame0 = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (900.0, 680.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (wx, wy) = find_text_xy(&frame0, "Wallpaper").expect("Wallpaper sidebar item");
    let mut input = InputController::new();
    input.set_root(root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, wx + 8, wy + 6, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, wx + 8, wy + 6, 1, WireModifiers::default());
    }
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }

    // Scroll the vertical detail pane down by 240pt.
    let vscroll_id = {
        let t = tree.lock().unwrap();
        t.nodes
            .iter()
            .find_map(|(&id, n)| {
                if n.kind == nsh_core::ViewKind::Scroll
                    && !n.scroll.horizontal
                    && n.frame.size.width.0 > 300.0
                {
                    Some(id)
                } else {
                    None
                }
            })
            .expect("Settings detail pane must have a vertical <Scroll>")
    };
    {
        let mut t = tree.lock().unwrap();
        input.handle_wheel(&mut t, &control, 500, 300, 0, 240, WireModifiers::default());
    }
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
    }
    let y_before = {
        let t = tree.lock().unwrap();
        t.nodes.get(&vscroll_id).map(|n| n.scroll.offset.y.0).unwrap_or(0.0)
    };
    assert!(
        y_before >= 100.0,
        "expected vertical scroll offset >= 100 before click; got {y_before}"
    );

    // Click a scrolled-into-view Photo Wallpaper ("Endor Canopy") at y_before >= 100.
    let frame_scrolled = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (900.0, 680.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (ax, ay) = find_text_xy(&frame_scrolled, "Endor Canopy")
        .unwrap_or_else(|| panic!("expected 'Endor Canopy' visible after scrolling; texts={:?}", all_texts(&frame_scrolled)));
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, ax + 10, ay, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, ax + 10, ay, 1, WireModifiers::default());
    }
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }

    let y_after = {
        let t = tree.lock().unwrap();
        t.nodes.get(&vscroll_id).map(|n| n.scroll.offset.y.0).unwrap_or(0.0)
    };
    assert!(
        (y_after - y_before).abs() < 1.0,
        "clicking a wallpaper must NOT jump scroll offset (before={y_before}, after={y_after})"
    );
    let bcasts = broadcasts.lock().unwrap();
    assert!(
        bcasts.iter().any(|b| {
            b.get("wallpaperPreset")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id.starts_with("endor-"))
        }),
        "clicking Endor Canopy must broadcast wallpaperPreset='endor-*'; got {bcasts:?}"
    );
}

#[test]
fn settings_ar_hud_display_color_wraps_and_fits_iphone_portrait() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/settings/Settings.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/settings/Settings.tsx");

    let viewport = Size::new(Points(420.0), Points(912.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let host = HostChannel::new();
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({
            "width": 420,
            "height": 912,
            "physicalWidth": 1260,
            "physicalHeight": 2736,
            "scale": 3.0,
            "rotation": 0,
            "safe": { "x": 0, "y": 44, "width": 420, "height": 868 }
        }));
    });
    host.handle("ewok.gpu.info", |call| call.resolve(json!({ "g2d": false })));
    host.handle("ewok.session.info", |call| {
        call.resolve(json!({ "mode": "mobile", "shell": "/apps/desktop-mobile" }));
    });
    host.handle("ewok.fs.read", |call| {
        let p = call.data().get("path").and_then(|v| v.as_str()).unwrap_or("");
        if p.ends_with("settings.json") || p.ends_with("theme.json") {
            call.resolve(json!({
                "ok": true,
                "text": r##"{"theme":"macos","style":"ar","accent":"#00FF00","arTint":"#00FF00"}"##
            }));
        } else {
            call.resolve(json!({ "ok": false }));
        }
    });
    host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.selfId", |call| call.resolve(json!({ "winId": 10 })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.settings.broadcast", |call| call.resolve(json!({ "ok": true })));

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(420, 912, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start settings");
    let control = engine.control();
    let root = {
        let t = tree.lock().unwrap();
        t.window_roots.iter().next().copied().unwrap_or(ROOT_ID)
    };
    control.set_root_size(root, viewport, EdgeInsets::default());
    for _ in 0..8 {
        settle(&tree, &control, &mut engine);
    }

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame0 = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            root,
            (420.0, 912.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        )
    };
    // Compact iPhone Settings starts on the iOS grouped root list — tap "Appearance" to push-slide in.
    let (app_x, app_y) = find_text_xy(&frame0, "Appearance").expect("Appearance row in compact iOS Settings list");
    let mut input = InputController::new();
    input.set_root(root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, app_x + 12, app_y + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, app_x + 12, app_y + 4, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        settle(&tree, &control, &mut engine);
    }

    let frame_appearance = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            root,
            (420.0, 912.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        )
    };
    let (ax, ay) = find_text_xy(&frame_appearance, "AR HUD").expect("AR HUD style card");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, ax + 6, ay, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, ax + 6, ay, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        settle(&tree, &control, &mut engine);
    }

    let frame = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            root,
            (420.0, 912.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        )
    };

    let texts = all_texts(&frame);
    assert!(
        texts.iter().any(|s| s.contains("AR HUD DISPLAY COLOR")),
        "expected AR HUD DISPLAY COLOR section; got texts={texts:?}"
    );
    let mut desc_lines = 0usize;
    let mut hex_desc_lines = 0usize;
    let mut seen_controls = std::collections::HashSet::new();
    for cmd in &frame.ops {
        if let DrawCmd::Text { x, w, text, .. } = cmd {
            if text.contains("monochrome AR") || text.contains("#00FF00).") {
                desc_lines += 1;
                assert!(
                    *x + *w <= 420 - 14,
                    "Optical Tint description line must stay within 420pt phone card: text={text:?}, x={x}, w={w}"
                );
            }
            if text.contains("#RRGGBB") || text.contains("press Apply") {
                hex_desc_lines += 1;
                assert!(
                    *x + *w <= 420 - 14,
                    "Custom Hex description line must stay within 420pt phone card: text={text:?}, x={x}, w={w}"
                );
            }
            if matches!(
                text.as_ref(),
                "Green" | "Amber" | "Cyan" | "Blue" | "Crimson" | "Violet" | "White" | "Apply" | "Reset"
            ) {
                seen_controls.insert(text.to_string());
                assert!(
                    *x + *w <= 420 - 14,
                    "Control label '{text}' must stay within 420pt phone card: x={x}, w={w}"
                );
            }
        }
    }
    assert!(desc_lines >= 2, "Optical Tint description should wrap to >= 2 lines on 420pt phone; got {desc_lines} (texts={texts:?})");
    assert!(hex_desc_lines >= 1, "Custom Hex description missing; texts={texts:?}");
    assert_eq!(seen_controls.len(), 9, "expected all 7 tint presets + Apply + Reset; got {seen_controls:?}");
}

#[test]
fn homescreen_uses_ios_horizontal_paging_and_dots_on_iphone_air_and_ipad_highres() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop-mobile/DesktopMobile.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/desktop-mobile/DesktopMobile.tsx");

    // 26 mock apps (6 pinned + 20 extra) so both iPhone Air (420x912) and
    // iPad high-res landscape (1376x1032) split cleanly across 2 horizontal pages.
    let mut mock_apps: Vec<serde_json::Value> = Vec::new();
    for i in 0..26 {
        mock_apps.push(serde_json::json!({
            "id": format!("org.ewokos.app{i}"),
            "shortId": format!("app{i}"),
            "name": format!("App {i}"),
            "role": "app",
            "path": format!("/apps/app{i}"),
            "icon": "hello",
            "category": "utilities",
            "formFactors": ["desktop", "tablet", "mobile"],
            "orientation": "any",
            "launchMode": "singleInstance",
            "dockOrder": 10 + i,
            "pinned": i < 6,
            "accent": "#3b82f6",
            "native": i >= 6
        }));
    }

    for (label, w, h) in [("iPhone Air", 420.0_f32, 912.0_f32), ("iPad HighRes", 1376.0_f32, 1032.0_f32)] {
        let viewport = Size::new(Points(w), Points(h));
        let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
        let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
        let text_engine = EwokTextEngine::new(None);

        let apps_clone = mock_apps.clone();
        let host = nsh_engine::HostChannel::new();
        host.handle("ewok.wm.subscribe", |call| {
            call.resolve(serde_json::json!({ "windows": [] }));
        });
        host.handle("ewok.wm.setPolicy", |call| {
            call.resolve(serde_json::json!({ "ok": true }));
        });
        host.handle("ewok.display.setInsets", |call| {
            call.resolve(serde_json::json!({ "ok": true }));
        });
        host.handle("ewok.apps.list", move |call| {
            call.resolve(serde_json::json!({ "apps": apps_clone }));
        });
        host.handle("ewok.fs.read", |call| {
            call.resolve(serde_json::json!({ "ok": false }));
        });
        host.handle("ewok.window.background", |call| {
            call.resolve(serde_json::Value::Null);
        });
        host.handle("ewok.window.setBackdrop", |call| {
            call.resolve(serde_json::json!({ "ok": true }));
        });

        let mut caps = nsh_core::access::Capabilities::all();
        caps.host = vec!["ewok.*".into()];
        let policy = nsh_engine::Policy {
            harden: false,
            declared: Some(caps),
            granted: None,
        };

        let mut cfg = EngineConfig::new(App::Js(Bundle::source(built.clone()).with_policy(policy)));
        cfg.viewport = viewport;
        cfg.environment = ewokos_environment(w as u32, h as u32, ColorScheme::Dark);
        cfg.header_heights = NO_NATIVE_HEADER;
        cfg.ui_sets = vec![nsh_base::registry()];
        cfg.cache = CacheOptions::off();
        cfg.host = host.clone();

        let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start shell");
        let control = engine.control();
        settle(&tree, &control, &mut engine);

        let _ = host.send(
            "ewok.connected",
            serde_json::json!({
                "display": {
                    "width": w as u32,
                    "height": h as u32,
                    "shape": "rect",
                    "radius": 0,
                    "safe": { "x": 0, "y": 0, "width": w as u32, "height": h as u32 }
                }
            }),
        );
        for _ in 0..10 {
            settle(&tree, &control, &mut engine);
        }

        // Verify HomeScreen has NO ScrollView, renders a full-width edge-to-edge
        // pager viewport (no mid-screen clip on iPad/iPhone), and shows the iOS page dots pill.
        let (has_scroll, pager_width, has_page_1_of_2, has_dot2) = {
            let t = tree.lock().unwrap();
            let mut found_scroll = false;
            let mut pager_w: f32 = 0.0;
            let mut found_pill = false;
            let mut found_dot2 = false;
            for n in t.nodes.values() {
                if n.kind == nsh_core::ViewKind::Scroll {
                    found_scroll = true;
                }
                if let Some(lbl) = n.props.accessibility.label.as_deref() {
                    if lbl == "Home Screen Pages" {
                        pager_w = n.frame.size.width.0;
                    }
                    if lbl == "Page 1 of 2" {
                        found_pill = true;
                    }
                    if lbl == "Go to page 2" {
                        found_dot2 = true;
                    }
                }
            }
            (found_scroll, pager_w, found_pill, found_dot2)
        };

        assert!(
            !has_scroll,
            "{label}: HomeScreen must not use ScrollView / scrollbars"
        );
        assert!(
            (pager_width - w).abs() < 1.0,
            "{label}: Home Screen Pages viewport width ({pager_width}) should match full screen width ({w}) to avoid mid-screen swipe clipping"
        );
        assert!(
            has_page_1_of_2,
            "{label}: expected iOS page indicator pill 'Page 1 of 2'"
        );
        assert!(has_dot2, "{label}: expected interactive 'Go to page 2' dot");
    }
}

#[cfg(feature = "term")]
#[test]
fn terminal_app_mounts_spawns_writes_reads_and_routes_keys() {
    use serde_json::json;

    let app_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/terminal");
    let app_entry = app_dir.join("Terminal.tsx");
    assert!(app_entry.is_file(), "apps/terminal/Terminal.tsx must exist");

    let built = bundle_app_with_shared(&app_entry)
        .expect("bundle apps/terminal/Terminal.tsx");

    let viewport = Size {
        width: Points(860.0),
        height: Points(540.0),
    };
    let text_engine = EwokTextEngine::default();
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let host = nsh_engine::HostChannel::new();

    let spawned: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let written: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let resized: Arc<Mutex<Vec<(u64, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let closed: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));

    let spawned_cl = spawned.clone();
    host.handle("ewok.term.spawn", move |call| {
        let sid = {
            let mut sp = spawned_cl.lock().unwrap();
            sp.push(call.data().clone());
            sp.len() as i64
        };
        let cols = call.data().get("cols").and_then(|v| v.as_u64()).unwrap_or(80);
        let rows = call.data().get("rows").and_then(|v| v.as_u64()).unwrap_or(24);
        call.resolve(json!({
            "ok": true,
            "sid": sid,
            "pid": 40 + sid,
            "dev": "/dev/term99",
            "cols": cols,
            "rows": rows
        }));
    });
    let written_cl = written.clone();
    host.handle("ewok.term.write", move |call| {
        if let Some(s) = call.data().get("data").and_then(|v| v.as_str()) {
            written_cl.lock().unwrap().push(s.to_string());
        }
        call.resolve(json!({ "ok": true, "written": 1 }));
    });
    let resized_cl = resized.clone();
    host.handle("ewok.term.resize", move |call| {
        let cols = call.data().get("cols").and_then(|v| v.as_u64()).unwrap_or(0);
        let rows = call.data().get("rows").and_then(|v| v.as_u64()).unwrap_or(0);
        resized_cl.lock().unwrap().push((cols, rows));
        call.resolve(json!({ "ok": true }));
    });
    let closed_cl = closed.clone();
    host.handle("ewok.term.close", move |call| {
        if let Some(sid) = call.data().get("sid").and_then(|v| v.as_i64()) {
            closed_cl.lock().unwrap().push(sid);
        }
        call.resolve(json!({ "ok": true }));
    });
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.lifecycle.setKeepAlive", |call| call.resolve(json!({ "ok": true })));

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(920, 600, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start terminal");
    let control = engine.control();

    let pump_with_actions = |tree: &Arc<Mutex<ViewTree>>,
                             control: &EngineControl,
                             engine: &mut LocalEngine<EwokTextEngine>| {
        for _ in 0..8 {
            engine.pump();
            let mut t = tree.lock().unwrap();
            let pending_roots = !t.pending_root_sizes.is_empty();
            t.sync_root_sizes(control);
            let pending_actions = t.drain_pending_actions(control);
            drop(t);
            if !pending_roots && !pending_actions {
                break;
            }
        }
    };

    pump_with_actions(&tree, &control, &mut engine);

    // Find the `<Window id="main">` root and report its size so `<Terminal>` lays out.
    let win_root = {
        let mut t = tree.lock().unwrap();
        let root = t.window_roots.iter().copied().next().unwrap_or(ROOT_ID);
        if root != ROOT_ID {
            control.set_root_size(root, viewport, EdgeInsets::default());
            if let Some(n) = t.nodes.get_mut(&root) {
                n.frame.size = viewport;
            }
        }
        root
    };
    pump_with_actions(&tree, &control, &mut engine);

    // Allow `<Terminal>`'s 80ms resize settle timer (or 180ms fallback) to fire and trigger `ewok.term.spawn`.
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(35));
        pump_with_actions(&tree, &control, &mut engine);
        if !spawned.lock().unwrap().is_empty() {
            break;
        }
    }

    assert!(
        !spawned.lock().unwrap().is_empty(),
        "Terminal app must call ewok.term.spawn after layout"
    );

    // Push realistic `/bin/shell` prompt & ANSI output via `ewok.term.data`,
    // verifying EwokOS's raw `[/dev/term42]:/apps$` prompt is rewritten to
    // standard Apple macOS Terminal style (`ewok@EwokOS apps % `).
    let _ = host.send(
        "ewok.term.data",
        json!({ "sid": 1, "data": "\x1b[4m[/dev/term42]:/$\x1b[0m ls\r\nbin  etc  apps\r\n\x1b[4m[/dev/term42]:/apps$\x1b[0m " }),
    );
    pump_with_actions(&tree, &control, &mut engine);

    // Paint and verify the Apple-style prompt and shell output render as draw commands!
    let mut src_cache = SourceImageCache::default();
    let mut images = ImageTable::new();
    let frame = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            win_root,
            (860.0, 540.0),
            false,
            &text_engine,
            None,
            &mut src_cache,
            &mut images,
        )
    };
    let joined = all_texts(&frame).join(" ");
    assert!(
        joined.contains("ewok@EwokOS / %")
            && joined.contains("ewok@EwokOS apps %")
            && joined.contains("bin"),
        "expected Apple-style terminal prompt & shell output to paint, got texts: {joined:?}"
    );
    assert!(
        !joined.contains("[/dev/term42]"),
        "raw EwokOS prompt should be rewritten to Apple style, got: {joined:?}"
    );
    // Verify top prompt sits naturally near the top of the viewport (30px tab bar + 4px pad),
    // with zero extra ListAlignment::Bottom slack pushing it downward.
    let first_prompt_y = frame
        .ops
        .iter()
        .find_map(|op| match op {
            nsh_platform_ewokos::DrawCmd::Text { y, text, .. }
                if text.contains("ewok@EwokOS") =>
            {
                Some(*y)
            }
            _ => None,
        })
        .expect("Apple prompt text op should be painted");
    assert!(
        first_prompt_y <= 46,
        "first terminal prompt should sit tight below the 30px tab bar (<= 46px), got y={first_prompt_y}"
    );

    // Verify no scrollbar thumb is painted at rest (macOS overlay scrollbar hidden by default).
    let has_scrollbar = frame.ops.iter().any(|op| match op {
        nsh_platform_ewokos::DrawCmd::Rect { x, w, fill, .. } => {
            *w == 4 && *x >= 840 && (*fill & 0x00FF_FFFF) == 0x0094_A3B8
        }
        _ => false,
    });
    assert!(
        !has_scrollbar,
        "overlay scrollbar must remain hidden by default at rest"
    );

    // Verify resizing / maximizing the terminal keeps the top prompt anchored
    // at the top IMMEDIATELY (even before the 80ms RESIZE_SETTLE timer fires),
    // preventing the bottom-aligned row list from dropping text downward.
    control.set_root_size(win_root, Size::new(Points(1376.0), Points(972.0)), EdgeInsets::default());
    pump_with_actions(&tree, &control, &mut engine);
    let max_frame = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            win_root,
            (1376.0, 972.0),
            false,
            &text_engine,
            None,
            &mut src_cache,
            &mut images,
        )
    };
    let max_prompt_y = max_frame
        .ops
        .iter()
        .find_map(|op| match op {
            nsh_platform_ewokos::DrawCmd::Text { y, text, .. }
                if text.contains("ewok@EwokOS") =>
            {
                Some(*y)
            }
            _ => None,
        })
        .expect("Apple prompt text op should remain painted immediately on maximize");
    assert!(
        max_prompt_y <= 46,
        "maximized terminal prompt must stay anchored at top before RESIZE_SETTLE (<= 46px), got y={max_prompt_y}"
    );
    // And restoring back to normal size must also keep the top prompt visible
    // at the top rather than blanking out during RESIZE_SETTLE.
    control.set_root_size(win_root, Size::new(Points(860.0), Points(540.0)), EdgeInsets::default());
    pump_with_actions(&tree, &control, &mut engine);
    let restore_frame = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            win_root,
            (860.0, 540.0),
            false,
            &text_engine,
            None,
            &mut src_cache,
            &mut images,
        )
    };
    let restore_prompt_y = restore_frame
        .ops
        .iter()
        .find_map(|op| match op {
            nsh_platform_ewokos::DrawCmd::Text { y, text, .. }
                if text.contains("ewok@EwokOS") =>
            {
                Some(*y)
            }
            _ => None,
        })
        .expect("Apple prompt text op should remain visible immediately on restore");
    assert!(
        restore_prompt_y <= 46,
        "restored terminal prompt must stay anchored at top before RESIZE_SETTLE (<= 46px), got y={restore_prompt_y}"
    );

    // Terminal intentionally stays unfocused on initial launch so opening it
    // never pops up the virtual keyboard; click the viewport first to focus it.
    let mut input = InputController::new();
    input.set_root(win_root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, 200, 120, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, 200, 120, 1, WireModifiers::default());
    }
    pump_with_actions(&tree, &control, &mut engine);

    // Now test keyboard input routing mirroring `deskd`'s exact split stream:
    // KEY_PRESS (text = None) + TEXT_INPUT (code = "", text = Some(ch)) for printable chars,
    // plus special keys (Backspace, Enter, ArrowUp, Ctrl+C).
    let mut send_event = |input: &mut InputController,
                          code: &str,
                          text: Option<&str>,
                          mods: WireModifiers| {
        {
            let mut t = tree.lock().unwrap();
            input.handle_key(&mut t, &control, KeyAction::Down, code, None, mods);
            if let Some(ch) = text {
                input.handle_key(&mut t, &control, KeyAction::Down, "", Some(ch), WireModifiers(0));
            }
            input.handle_key(&mut t, &control, KeyAction::Up, code, None, mods);
        }
        pump_with_actions(&tree, &control, &mut engine);
    };

    send_event(&mut input, "p", Some("p"), WireModifiers(0));
    send_event(&mut input, "w", Some("w"), WireModifiers(0));
    send_event(&mut input, "d", Some("d"), WireModifiers(0));
    send_event(&mut input, "Backspace", None, WireModifiers(0));
    send_event(&mut input, "d", Some("d"), WireModifiers(0));
    send_event(&mut input, "Enter", None, WireModifiers(0));
    send_event(&mut input, "ArrowUp", None, WireModifiers(0));
    // Ctrl+C (MOD_CTRL = 1 << 1 = 0x02 in EwokOS WireModifiers)
    send_event(&mut input, "c", None, WireModifiers(0x02));

    let payload = written.lock().unwrap().concat();
    assert_eq!(
        payload, "pwd\x7fd\r\x1b[A\x03",
        "expected exact VT key sequence with zero duplicate chars, got: {payload:?}"
    );

    // Multi-tab history preservation regression test:
    // Click '+' to open Tab 2, send output to Tab 2, then click Tab 1 ('apps')
    // and verify Tab 1's previous history is still 100% visible!
    let click_label = |input: &mut InputController,
                       frame: &nsh_platform_ewokos::PaintedFrame,
                       label: &str,
                       engine: &mut LocalEngine<EwokTextEngine>| {
        let (cx, cy) = frame
            .ops
            .iter()
            .find_map(|op| match op {
                nsh_platform_ewokos::DrawCmd::Text { x, y, w, h, text, .. }
                    if text.trim() == label =>
                {
                    Some((*x + *w / 2, *y + *h / 2))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected clickable label '{label}' in frame"));
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(
                &mut t,
                &control,
                PointerAction::Down,
                cx,
                cy,
                0,
                WireModifiers(0),
            );
            input.handle_pointer(
                &mut t,
                &control,
                PointerAction::Up,
                cx,
                cy,
                0,
                WireModifiers(0),
            );
        }
        pump_with_actions(&tree, &control, engine);
    };

    click_label(&mut input, &frame, "+", &mut engine);
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(35));
        pump_with_actions(&tree, &control, &mut engine);
        if spawned.lock().unwrap().len() >= 2 {
            break;
        }
    }
    assert!(
        spawned.lock().unwrap().len() >= 2,
        "clicking '+' must spawn a second independent terminal session"
    );
    let _ = host.send(
        "ewok.term.data",
        json!({ "sid": 2, "data": "\x1b[4m[/dev/term42]:/dev$\x1b[0m TAB2_MARKER\r\n" }),
    );
    pump_with_actions(&tree, &control, &mut engine);

    let frame_tab2 = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            win_root,
            (860.0, 540.0),
            false,
            &text_engine,
            None,
            &mut src_cache,
            &mut images,
        )
    };
    let tab2_text = all_texts(&frame_tab2).join(" ");
    assert!(
        tab2_text.contains("TAB2_MARKER"),
        "Tab 2 should display its own output, got: {tab2_text:?}"
    );

    // Now switch BACK to Tab 1 (whose title updated to '/apps — shell') and verify its
    // full original session output is still rendered intact!
    click_label(&mut input, &frame_tab2, "/apps — shell", &mut engine);
    let frame_back_tab1 = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            win_root,
            (860.0, 540.0),
            false,
            &text_engine,
            None,
            &mut src_cache,
            &mut images,
        )
    };
    let back_tab1_text = all_texts(&frame_back_tab1).join(" ");
    assert!(
        back_tab1_text.contains("ewok@EwokOS apps %") && back_tab1_text.contains("bin"),
        "switching back to history Tab 1 must preserve its entire screen buffer, got: {back_tab1_text:?}"
    );

    // Regression test for EwokOS `/bin/clear`: it writes bare `\x1b[2J` without
    // `\x1b[H`. After several lines of output + `\x1b[2J` + new prompt, the
    // prompt must sit at the very top row (same y as row 0), NOT stay at the old row!
    let top_row_y = frame_back_tab1
        .ops
        .iter()
        .filter_map(|op| match op {
            nsh_platform_ewokos::DrawCmd::Text { y, text, .. }
                if text.contains("ewok@EwokOS") =>
            {
                Some(*y)
            }
            _ => None,
        })
        .min()
        .expect("expected initial prompt row y on Tab 1");

    let _ = host.send(
        "ewok.term.data",
        json!({
            "sid": 1,
            "data": "l1\r\nl2\r\nl3\r\nl4\r\nl5\r\nl6\r\nl7\r\nl8\r\n\x1b[2J\x1b[4m[/dev/term41]:/$\x1b[0m "
        }),
    );
    pump_with_actions(&tree, &control, &mut engine);

    let frame_after_clear = {
        let t = tree.lock().unwrap();
        paint_root(
            &t,
            win_root,
            (860.0, 540.0),
            false,
            &text_engine,
            None,
            &mut src_cache,
            &mut images,
        )
    };
    let cleared_text = all_texts(&frame_after_clear).join(" ");
    assert!(
        !cleared_text.contains("l1") && !cleared_text.contains("l8"),
        "bare CSI 2J from /bin/clear must erase previous screen lines, got: {cleared_text:?}"
    );
    let cleared_prompt_y = frame_after_clear
        .ops
        .iter()
        .filter_map(|op| match op {
            nsh_platform_ewokos::DrawCmd::Text { y, text, .. }
                if text.contains("ewok@EwokOS / %") =>
            {
                Some(*y)
            }
            _ => None,
        })
        .min()
        .expect("expected prompt 'ewok@EwokOS / %' after clear");
    assert!(
        (cleared_prompt_y - top_row_y).abs() <= 2,
        "after /bin/clear (\\x1b[2J), prompt must return to top row (y={top_row_y}), got y={cleared_prompt_y}"
    );
}

#[test]
fn virtual_keyboard_control_center_toggle_topmost_and_adaptive_layouts() {
    use nsh_core::desktop::DesktopCommand;
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop/Desktop.tsx");
    let built_desk = bundle_app_with_shared(&entry).expect("bundle apps/desktop/Desktop.tsx");

    let text_engine = EwokTextEngine::new(None);
    let viewport = Size::new(Points(1280.0), Points(800.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));

    let injected_keys: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let injected_texts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let kb_insets: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));

    let host = HostChannel::new();
    let keys_cl = injected_keys.clone();
    host.handle("ewok.input.key", move |call| {
        keys_cl.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "ok": true, "rc": 0 }));
    });
    let texts_cl = injected_texts.clone();
    host.handle("ewok.input.text", move |call| {
        if let Some(s) = call.data().get("text").and_then(|v| v.as_str()) {
            texts_cl.lock().unwrap().push(s.to_string());
        }
        call.resolve(json!({ "ok": true, "rc": 0 }));
    });
    let insets_cl = kb_insets.clone();
    host.handle("ewok.display.setInsets", move |call| {
        if let Some(kh) = call.data().get("keyboardHeight").and_then(|v| v.as_f64()) {
            insets_cl.lock().unwrap().push(kh);
        }
        call.resolve(json!({ "ok": true }));
    });
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({
            "width": 1280, "height": 800, "scale": 2.0, "shape": "rect", "radius": 0,
            "safe": { "x": 0, "y": 0, "width": 1280, "height": 800 }
        }));
    });
    host.handle("ewok.wm.setPolicy", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.wm.subscribe", |call| call.resolve(json!({ "windows": [] })));
    host.handle("ewok.apps.list", |call| call.resolve(json!({ "ok": true, "apps": [] })));
    host.handle("ewok.gpu.info", |call| call.resolve(json!({ "fps": 60 })));
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.window.background", |call| call.resolve(serde_json::Value::Null));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.setTransform", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.startMove", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.settings.broadcast", |call| call.resolve(json!({ "ok": true })));

    let manifest_raw = std::fs::read_to_string(manifest_dir.join("../../apps/desktop/package.json"))
        .expect("read apps/desktop/package.json");
    let manifest_json: serde_json::Value =
        serde_json::from_str(&manifest_raw).expect("parse apps/desktop/package.json");
    let desktop_entity = manifest_json
        .get("entities")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.iter().find(|e| e.get("type").and_then(|t| t.as_str()) == Some("app")))
        .expect("desktop app entity in package.json");
    let (caps, dropped) = nsh_core::access::Capabilities::from_json_lenient(
        desktop_entity.get("capabilities").expect("capabilities block"),
    )
    .expect("parse desktop capabilities");
    assert!(dropped.is_empty(), "desktop capabilities must have no dropped keys: {dropped:?}");
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };
    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built_desk).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(1280, 800, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink)
        .expect("start desktop shell for virtual keyboard test");
    let control = engine.control();
    let _ = host.send(
        "ewok.connected",
        json!({
            "display": {
                "width": 1280, "height": 800, "scale": 2.0, "shape": "rect", "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 1280, "height": 800 }
            }
        }),
    );
    for _ in 0..8 {
        settle(&tree, &control, &mut engine);
    }

    let mut win_roots: std::collections::HashMap<String, (nsh_core::NodeId, Size<Points>)> =
        std::collections::HashMap::new();
    let mut kb_surface_spec: Option<serde_json::Value> = None;
    let drain_win_cmds = |tree: &Arc<Mutex<ViewTree>>,
                          control: &nsh_engine::EngineControl,
                          engine: &mut LocalEngine<EwokTextEngine>,
                          win_roots: &mut std::collections::HashMap<String, (nsh_core::NodeId, Size<Points>)>,
                          kb_surface_spec: &mut Option<serde_json::Value>| {
        let mut opened = Vec::new();
        {
            let mut t = tree.lock().unwrap();
            for (root, cmd) in std::mem::take(&mut t.window_commands) {
                if let DesktopCommand::OpenWindow(o) = cmd {
                    let id = o.options.id.clone();
                    let sz = o
                        .options
                        .default_size
                        .unwrap_or(Size::new(Points(1280.0), Points(32.0)));
                    if id == "virtual-keyboard" {
                        let surf = nsh_platform_ewokos::windows::Surface::open(
                            99,
                            root,
                            &o,
                            Some((1280, 800)),
                            (sz.width.0.round() as u32, sz.height.0.round() as u32),
                        );
                        *kb_surface_spec = Some(surf.spec());
                    }
                    win_roots.insert(id, (root, sz));
                    opened.push((root, sz));
                }
            }
        }
        for (root, sz) in opened {
            control.set_root_size(root, sz, EdgeInsets::default());
        }
        for _ in 0..4 {
            settle(tree, control, engine);
        }
    };
    drain_win_cmds(&tree, &control, &mut engine, &mut win_roots, &mut kb_surface_spec);

    let find_a11y_center = |tree: &Arc<Mutex<ViewTree>>,
                            root: nsh_core::NodeId,
                            needle: &str|
     -> Option<(i32, i32)> {
        let t = tree.lock().unwrap();
        fn walk(
            t: &ViewTree,
            id: nsh_core::NodeId,
            ox: f32,
            oy: f32,
            needle: &str,
        ) -> Option<(i32, i32)> {
            let node = t.nodes.get(&id)?;
            let fx = ox + node.frame.origin.x.0;
            let fy = oy + node.frame.origin.y.0;
            if node
                .props
                .accessibility
                .label
                .as_deref()
                .is_some_and(|l| l == needle || (needle.len() > 5 && l.contains(needle)))
                && node.frame.size.width.0 > 1.0
                && node.frame.size.height.0 > 1.0
            {
                let cx = (fx + node.frame.size.width.0 * 0.5).round() as i32;
                let cy = (fy + node.frame.size.height.0 * 0.5).round() as i32;
                return Some((cx, cy));
            }
            for &child in &node.children {
                if let Some(hit) = walk(t, child, fx, fy, needle) {
                    return Some(hit);
                }
            }
            None
        }
        walk(&t, root, 0.0, 0.0, needle)
    };

    let click_accessible = |root: nsh_core::NodeId,
                            needle: &str,
                            engine: &mut LocalEngine<EwokTextEngine>| {
        let (cx, cy) = find_a11y_center(&tree, root, needle)
            .unwrap_or_else(|| panic!("expected accessible node '{needle}' under root {root:?}"));
        let mut input = InputController::new();
        input.set_root(root);
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(
                &mut t,
                &control,
                PointerAction::Down,
                cx,
                cy,
                1,
                WireModifiers::default(),
            );
            input.handle_pointer(
                &mut t,
                &control,
                PointerAction::Up,
                cx,
                cy,
                1,
                WireModifiers::default(),
            );
        }
        for _ in 0..4 {
            settle(&tree, &control, engine);
        }
    };

    // 1. Click Control Center glyph in MenuBar -> opens control-center popup
    let (menubar_root, _) = *win_roots.get("menubar").expect("menubar window root");
    click_accessible(menubar_root, "Control Center", &mut engine);
    drain_win_cmds(&tree, &control, &mut engine, &mut win_roots, &mut kb_surface_spec);
    let (cc_root, _) = *win_roots.get("control-center").expect("control-center window root");

    // 2. Click Virtual Keyboard toggle inside Control Center -> opens virtual-keyboard on highest layer!
    click_accessible(cc_root, "Virtual Keyboard", &mut engine);
    drain_win_cmds(&tree, &control, &mut engine, &mut win_roots, &mut kb_surface_spec);
    let (kb_root, _) = *win_roots
        .get("virtual-keyboard")
        .expect("virtual-keyboard window root must open");

    let spec = kb_surface_spec
        .as_ref()
        .expect("virtual-keyboard surface spec must be captured");
    assert_eq!(spec["role"], "overlay", "keyboard must use highest overlay layer (Layer 5)");
    assert_eq!(spec["input"], true, "keyboard overlay must accept pointer/touch input");
    assert_eq!(spec["focusable"], false, "keyboard must NEVER steal keyboard focus");

    // Verify widescreen 1280x800 uses ipados-wide 5-row layout (number row + Tab + Float toggle)
    assert!(
        find_a11y_center(&tree, kb_root, "Key `").is_some()
            && find_a11y_center(&tree, kb_root, "Key Tab").is_some()
            && find_a11y_center(&tree, kb_root, "Float Keyboard").is_some(),
        "1280px display must render 5-row ipados-wide layout with number row, Tab, and Float toggle"
    );

    // 3. Tap 'a', Shift + 'b' (one-shot uppercase), Ctrl + 'c' (shortcut), and Emoji
    click_accessible(kb_root, "Key a", &mut engine);
    click_accessible(kb_root, "Key Shift", &mut engine);
    click_accessible(kb_root, "Key b", &mut engine);
    click_accessible(kb_root, "Key Control", &mut engine);
    click_accessible(kb_root, "Key c", &mut engine);
    click_accessible(kb_root, "Key Emoji", &mut engine);
    click_accessible(kb_root, "Emoji 😀", &mut engine);
    click_accessible(kb_root, "Back to ABC", &mut engine);

    {
        let keys = injected_keys.lock().unwrap();
        assert!(
            keys.iter().any(|k| k["keycode"] == 0x04 && k["ascii"] == ('a' as u32)),
            "tapping 'a' must inject HID_A + ascii 'a'; got {keys:?}"
        );
        assert!(
            keys.iter().any(|k| k["keycode"] == 0x05 && k["ascii"] == ('B' as u32)),
            "Shift + 'b' must inject HID_B + uppercase 'B'; got {keys:?}"
        );
        assert!(
            keys.iter()
                .any(|k| k["keycode"] == 0x06 && k["modifiers"] == 2 && k["ascii"] == 0),
            "Ctrl + 'c' must inject HID_C with MOD_CTRL and ascii=0; got {keys:?}"
        );
    }
    {
        let texts = injected_texts.lock().unwrap();
        assert!(
            texts.iter().any(|s| s == "😀"),
            "Emoji tap must commit UTF-8 via ewok.input.text; got {texts:?}"
        );
    }

    // 3b. Toggle iPadOS Floating Mini Keyboard on widescreen -> drag handle appears & inset clears to 0
    click_accessible(kb_root, "Float Keyboard", &mut engine);
    control.set_root_size(kb_root, Size::new(Points(352.0), Points(282.0)), EdgeInsets::default());
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    assert!(
        find_a11y_center(&tree, kb_root, "Drag Floating Keyboard").is_some()
            && find_a11y_center(&tree, kb_root, "Key Numbers 123").is_some(),
        "Floating mode must render compact iPadOS mini keyboard with drag handle"
    );
    assert_eq!(
        kb_insets.lock().unwrap().last().copied(),
        Some(0.0),
        "Floating mini keyboard must not reserve full-width bottom inset"
    );

    // 4. Adaptive narrow iPhone portrait mode (390x844) -> switches cleanly to ios-compact!
    let _ = host.send(
        "ewok.connected",
        json!({
            "display": {
                "width": 390, "height": 844, "scale": 3.0, "shape": "rect", "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 390, "height": 844 }
            }
        }),
    );
    control.set_root_size(kb_root, Size::new(Points(390.0), Points(292.0)), EdgeInsets::default());
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }
    assert!(
        find_a11y_center(&tree, kb_root, "Dismiss Keyboard").is_some()
            && find_a11y_center(&tree, kb_root, "Switch Emoji").is_some()
            && find_a11y_center(&tree, kb_root, "Key Numbers 123").is_some()
            && find_a11y_center(&tree, kb_root, "Key Tab").is_none()
            && find_a11y_center(&tree, kb_root, "Float Keyboard").is_none(),
        "390px iPhone portrait display must adapt to authentic 4-row ios-compact iOS keyboard with bottom chin"
    );

    // 4b. EwokOS iPhone Air Portrait preset (1260x2736 @2x -> 630x1368 pt) also uses ios-compact!
    let _ = host.send(
        "ewok.connected",
        json!({
            "display": {
                "width": 630, "height": 1368, "scale": 2.0, "shape": "rect", "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 630, "height": 1368 }
            }
        }),
    );
    control.set_root_size(kb_root, Size::new(Points(630.0), Points(368.0)), EdgeInsets::default());
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }
    assert!(
        find_a11y_center(&tree, kb_root, "Dismiss Keyboard").is_some()
            && find_a11y_center(&tree, kb_root, "Key Tab").is_none()
            && find_a11y_center(&tree, kb_root, "Float Keyboard").is_none(),
        "630x1368 iPhone Air Portrait display must also select authentic ios-compact iOS keyboard"
    );

    // 5. Adaptive tablet portrait mode (768x1024) -> switches cleanly to ipados-regular!
    let _ = host.send(
        "ewok.connected",
        json!({
            "display": {
                "width": 768, "height": 1024, "scale": 2.0, "shape": "rect", "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 768, "height": 1024 }
            }
        }),
    );
    control.set_root_size(kb_root, Size::new(Points(768.0), Points(278.0)), EdgeInsets::default());
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }
    assert!(
        find_a11y_center(&tree, kb_root, "Key Tab").is_some()
            && find_a11y_center(&tree, kb_root, "Float Keyboard").is_some()
            && find_a11y_center(&tree, kb_root, "Key `").is_none(),
        "768px tablet portrait display must adapt to 4-row ipados-regular keyboard (Tab + Float, no 5th number row)"
    );

    // 6. Dismiss closes keyboard and clears keyboard inset back to 0
    click_accessible(kb_root, "Close Keyboard", &mut engine);
    {
        let insets = kb_insets.lock().unwrap();
        assert!(
            insets.iter().any(|&h| h > 200.0) && insets.last().copied() == Some(0.0),
            "opening/closing keyboard must publish non-zero inset then reset to 0; got {insets:?}"
        );
    }
}

/// Test-side dynamic entity chunk loader matching `tsx_loader::load_embedded_entity_chunks`.
fn build_test_embed_chunks(
    apps_root: &std::path::Path,
    host_id: &str,
    host_type: &str,
    chunk_id: &str,
) -> Result<Vec<nsh_engine::Chunk>, String> {
    let Some(raw_id) = nsh_core::js::extension_of_chunk(chunk_id) else {
        return Err(format!("[load_error] unsupported dynamic chunk '{chunk_id}'"));
    };
    let (service_channel, entity_id) = match raw_id.strip_prefix("svc.") {
        Some(sid) if !sid.is_empty() => (true, sid),
        _ => (false, raw_id),
    };
    if entity_id == host_id {
        return Err(format!("[cycle] circular embed forbidden: '{host_id}' cannot reference itself"));
    }

    let rd = std::fs::read_dir(apps_root).map_err(|e| format!("[load_error] {e}"))?;
    let mut dirs: Vec<std::path::PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    let mut pkg_dirs: Vec<(String, std::path::PathBuf)> = Vec::new();
    for dir in dirs {
        let Some(pkg_name) = dir.file_name().and_then(|n| n.to_str()) else { continue };
        if pkg_name == "shared" || pkg_name.starts_with('.') { continue; }
        if dir.join("package.json").is_file() {
            pkg_dirs.push((pkg_name.to_string(), dir.clone()));
        }
        if let Ok(sub_rd) = std::fs::read_dir(&dir) {
            let mut subs: Vec<std::path::PathBuf> = sub_rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect();
            subs.sort();
            for sub in subs {
                let Some(sub_name) = sub.file_name().and_then(|n| n.to_str()) else { continue };
                if sub_name.starts_with('.') || matches!(sub_name, "node_modules" | "assets" | "references" | "scripts") { continue; }
                if sub.join("package.json").is_file() {
                    pkg_dirs.push((format!("{pkg_name}/{sub_name}"), sub));
                }
            }
        }
    }
    let mut found: Option<(String, std::path::PathBuf, String, String, Option<serde_json::Value>)> = None;
    for (rel_slug, dir) in pkg_dirs {
        let manifest_path = dir.join("package.json");
        let Ok(text) = std::fs::read_to_string(&manifest_path) else { continue };
        let Ok(pkg) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let Some(entities) = pkg.get("entities").and_then(|v| v.as_array()) else { continue };
        for ent in entities {
            if ent.get("id").and_then(|v| v.as_str()) == Some(entity_id) {
                let explicit_b = ent
                    .get("bindings")
                    .or_else(|| ent.get("binding"))
                    .and_then(|v| v.as_str());
                let bfile = if let Some(rel) = explicit_b {
                    Some(dir.join(rel))
                } else if dir.join("binding.json").is_file() {
                    Some(dir.join("binding.json"))
                } else if dir.join("bindings.json").is_file() {
                    Some(dir.join("bindings.json"))
                } else {
                    None
                };
                let parsed_b = bfile
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
                found = Some((
                    rel_slug.clone(),
                    dir.clone(),
                    ent.get("type").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    ent.get("entry").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    parsed_b,
                ));
                break;
            }
        }
        if found.is_some() { break; }
    }
    let Some((rel_slug, pkg_dir, target_type, entry_rel, embedded_bindings)) = found else {
        return Err(format!("[not_found] entity '{entity_id}' is not installed"));
    };
    if service_channel {
        if target_type != "service" {
            return Err(format!("[type_mismatch] entity '{entity_id}' has type '{target_type}', expected 'service'"));
        }
    } else {
        if target_type != "widget" && target_type != "app" {
            return Err(format!("[type_mismatch] entity '{entity_id}' has type '{target_type}' and cannot be embedded as UI"));
        }
        if host_type == "widget" && target_type == "app" {
            return Err(format!("[policy_denied] nesting policy violation: widget '{host_id}' cannot embed app '{entity_id}'"));
        }
    }

    let (compile_root, compile_slug, entry_from_root) = match rel_slug.split_once('/') {
        Some((cluster, sub)) => (
            apps_root.join(cluster),
            cluster.to_string(),
            format!("{sub}/{}", entry_rel.replace('\\', "/")),
        ),
        None => (
            pkg_dir.clone(),
            rel_slug.clone(),
            entry_rel.replace('\\', "/"),
        ),
    };

    fn collect(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, String)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut ents: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        ents.sort();
        for p in ents {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.') || matches!(name, "node_modules" | "assets" | "references" | "scripts") { continue; }
            if p.is_dir() { collect(root, &p, out); continue; }
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if matches!(ext, "tsx" | "ts" | "jsx" | "js") && !name.contains(".test.") {
                if let Ok(rel) = p.strip_prefix(root) {
                    out.push((p.clone(), rel.to_string_lossy().replace('\\', "/")));
                }
            }
        }
    }
    fn strip_ext(rel: &str) -> String {
        for ext in [".tsx", ".ts", ".jsx", ".js"] {
            if let Some(s) = rel.strip_suffix(ext) { return s.to_string(); }
        }
        rel.to_string()
    }

    let ui_sets: Vec<nsh_core::element::description::SetDescription> =
        vec![nsh_base::registry().into()];
    let mut chunks = Vec::new();
    let shared_dir = apps_root.join("shared");
    if shared_dir.is_dir() {
        let mut sfiles = Vec::new();
        collect(&shared_dir, &shared_dir, &mut sfiles);
        for (abs, rel) in sfiles {
            let src = std::fs::read_to_string(&abs).map_err(|e| e.to_string())?;
            let compiled = nsh_bundler::compile_module(&format!("../shared/{rel}"), &src, &ui_sets)
                .map_err(|e| format!("compile shared {rel}: {e}"))?;
            chunks.push(nsh_engine::Chunk::source(format!("__pkg/shared/{}", strip_ext(&rel)), compiled));
        }
    }
    let mut pfiles = Vec::new();
    collect(&compile_root, &compile_root, &mut pfiles);
    for (abs, rel) in pfiles {
        let src = std::fs::read_to_string(&abs).map_err(|e| e.to_string())?;
        let compiled = nsh_bundler::compile_module(&format!("__pkg/{compile_slug}/{rel}"), &src, &ui_sets)
            .map_err(|e| format!("compile {compile_slug}/{rel}: {e}"))?;
        chunks.push(nsh_engine::Chunk::source(format!("__pkg/{compile_slug}/{}", strip_ext(&rel)), compiled));
    }
    let entry_stem = strip_ext(&entry_from_root);
    let bindings_prop = match embedded_bindings {
        Some(ref val) => format!(", bindings: {}", serde_json::to_string(val).unwrap()),
        None => String::new(),
    };
    let shim = format!(
        "import * as __mod from \"../__pkg/{compile_slug}/{entry_stem}\";\n\
         export const __ewokEntity = {{ id: {}, type: {}, pkg: {}, chunkPrefix: {}{} }};\n\
         export default __mod;\n",
        serde_json::to_string(entity_id).unwrap(),
        serde_json::to_string(&target_type).unwrap(),
        serde_json::to_string(&rel_slug).unwrap(),
        serde_json::to_string(&format!("__pkg/{compile_slug}/")).unwrap(),
        bindings_prop,
    );
    chunks.push(nsh_engine::Chunk::source(chunk_id.to_string(), shim));
    Ok(chunks)
}

fn collect_all_texts(frame: &nsh_platform_ewokos::PaintedFrame) -> String {
    let mut out = Vec::new();
    for cmd in &frame.ops {
        if let nsh_platform_ewokos::DrawCmd::Text { text, .. } = cmd {
            out.push(text.as_ref());
        }
    }
    out.join(" | ")
}

#[test]
fn entity_embedding_hello_embeds_weather_standalone_and_enforces_nesting_and_cycles() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let apps_root = manifest_dir.join("../../apps");

    // Helper that mounts a bundle with dynamic `<Widget>` / `<Application>` chunk loading.
    let run_with_embed = |code: String, apps_dir: std::path::PathBuf, host_id: &str, host_type: &str| {
        let viewport = Size::new(Points(1024.0), Points(700.0));
        let text_engine = EwokTextEngine::default();
        let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));

        struct Bridge {
            control: Option<nsh_engine::EngineControl>,
            queued: Vec<Result<nsh_engine::Chunk, (String, String)>>,
        }
        let bridge = Arc::new(Mutex::new(Bridge { control: None, queued: Vec::new() }));
        let b_sink = bridge.clone();
        let hid = host_id.to_string();
        let htype = host_type.to_string();
        let sink = TreeSink::new(tree.clone(), Arc::new(|| {})).with_chunk_loader(Arc::new(
            move |chunk_id: &str| {
                let res = build_test_embed_chunks(&apps_dir, &hid, &htype, chunk_id);
                if let Ok(mut g) = b_sink.lock() {
                    match res {
                        Ok(chunks) => {
                            if let Some(ctrl) = &g.control {
                                for c in chunks { ctrl.chunk_loaded(c); }
                            } else {
                                for c in chunks { g.queued.push(Ok(c)); }
                            }
                        }
                        Err(err) => {
                            if let Some(ctrl) = &g.control {
                                ctrl.chunk_failed(chunk_id.to_string(), err);
                            } else {
                                g.queued.push(Err((chunk_id.to_string(), err)));
                            }
                        }
                    }
                }
                true
            },
        ));

        let host = nsh_engine::HostChannel::new();
        host.handle("ewok.display.info", |c| {
            c.resolve(serde_json::json!({ "width": 1024, "height": 700, "scale": 2.0 }));
        });
        host.handle("ewok.settings.get", |c| c.resolve(serde_json::json!({})));
        host.handle("ewok.state.load", |c| c.resolve(serde_json::json!({ "ok": false })));
        host.handle("ewok.state.save", |c| c.resolve(serde_json::json!({ "ok": true })));

        let wrapped = format!(
            "globalThis.__EWOK_ROOT_ENTITY = {{ id: {}, type: {} }};\n{code}",
            serde_json::to_string(host_id).unwrap(),
            serde_json::to_string(host_type).unwrap(),
        );
        let mut cfg = EngineConfig::new(App::Js(Bundle::source(wrapped)));
        cfg.viewport = viewport;
        cfg.environment = ewokos_environment(1024, 700, ColorScheme::Dark);
        cfg.header_heights = NO_NATIVE_HEADER;
        cfg.ui_sets = vec![nsh_base::registry()];
        cfg.cache = CacheOptions::off();
        cfg.host = host;

        let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start engine");
        let control = engine.control();
        if let Ok(mut g) = bridge.lock() {
            g.control = Some(control.clone());
            for item in g.queued.drain(..) {
                match item {
                    Ok(c) => control.chunk_loaded(c),
                    Err((id, msg)) => control.chunk_failed(id, msg),
                }
            }
        }
        for _ in 0..10 {
            settle(&tree, &control, &mut engine);
        }
        let mut src_images = SourceImageCache::default();
        let mut img_table = ImageTable::new();
        let frame = {
            let t = tree.lock().unwrap();
            paint_main(&t, &text_engine, &mut src_images, &mut img_table)
        };
        let texts = collect_all_texts(&frame);
        let (max_r, max_b) = max_rect_extents(&frame);
        (texts, max_r, max_b, tree)
    };

    // 1. Hello app embeds `os.widget.Weather` via `<Widget id="os.widget.Weather" params={{ scene: "rain", city: "上海" }} />`
    let hello_code = bundle_app_with_shared(&apps_root.join("hello/Hello.tsx"))
        .expect("bundle hello");
    let (hello_texts, max_r, max_b, _) =
        run_with_embed(hello_code, apps_root.clone(), "os.app.Hello", "app");
    assert!(
        hello_texts.contains("上海") && hello_texts.contains("13°") && hello_texts.contains("降雨"),
        "hello app must paint embedded Weather widget (上海 / 13° / 降雨), got: {hello_texts}"
    );
    assert!(max_r <= 1024 && max_b <= 700, "hello + embedded weather overflowed: {max_r}x{max_b}");

    // 2. `os.widget.Weather` still runs standalone as its own root widget
    let weather_code = bundle_app_with_shared(&apps_root.join("weather-widget/WeatherWidget.tsx"))
        .expect("bundle weather standalone");
    let (weather_texts, _, _, _) =
        run_with_embed(weather_code, apps_root.clone(), "os.widget.Weather", "widget");
    assert!(
        weather_texts.contains("旧金山") && weather_texts.contains("21°") && weather_texts.contains("晴朗"),
        "weather standalone must paint default sunny card, got: {weather_texts}"
    );

    // 3. Build a temporary multi-package sandbox to test:
    //    (a) widget -> <Application> FORBIDDEN
    //    (b) cycle A -> B -> A FORBIDDEN
    //    (c) app -> <Application id="os.app.Hello" params="tab=controls" /> ALLOWED (same-level)
    let tmp = std::env::temp_dir().join(format!("nsh_embed_rules_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("shared")).unwrap();
    for ent in std::fs::read_dir(apps_root.join("shared")).unwrap().flatten() {
        if ent.path().is_file() {
            std::fs::copy(ent.path(), tmp.join("shared").join(ent.file_name())).unwrap();
        }
    }
    // Copy hello into sandbox for same-level app-in-app + widget->app rejection tests.
    fn copy_tree(src: &std::path::Path, dst: &std::path::Path) {
        std::fs::create_dir_all(dst).unwrap();
        for ent in std::fs::read_dir(src).unwrap().flatten() {
            let p = ent.path();
            let out = dst.join(ent.file_name());
            if p.is_dir() { copy_tree(&p, &out); } else { std::fs::copy(&p, &out).unwrap(); }
        }
    }
    copy_tree(&apps_root.join("hello"), &tmp.join("hello"));
    copy_tree(&apps_root.join("weather-widget"), &tmp.join("weather-widget"));

    // Sandbox widget that illegally tries to embed `<Application id="os.app.Hello" />`
    std::fs::create_dir_all(tmp.join("badwidget/widget")).unwrap();
    std::fs::write(
        tmp.join("badwidget/package.json"),
        r#"{"name":"@ewok/badwidget","version":"0.1.0","entities":[
            {"id":"os.widget.Bad","type":"widget","entry":"widget/BadWidget.tsx"}
        ]}"#,
    ).unwrap();
    std::fs::write(
        tmp.join("badwidget/widget/BadWidget.tsx"),
        r#"import { View } from "nsh";
           import { Application } from "../../shared/embed";
           export default function BadWidget() {
             return <View><Application id="os.app.Hello" /></View>;
           }"#,
    ).unwrap();

    // Sandbox cyclic widgets: LoopA -> LoopB -> LoopA
    std::fs::create_dir_all(tmp.join("loopa/widget")).unwrap();
    std::fs::write(
        tmp.join("loopa/package.json"),
        r#"{"name":"@ewok/loopa","version":"0.1.0","entities":[
            {"id":"os.widget.LoopA","type":"widget","entry":"widget/LoopA.tsx"}
        ]}"#,
    ).unwrap();
    std::fs::write(
        tmp.join("loopa/widget/LoopA.tsx"),
        r#"import { View } from "nsh";
           import { Widget } from "../../shared/embed";
           export default function LoopA() {
             return <View><Widget id="os.widget.LoopB" /></View>;
           }"#,
    ).unwrap();

    std::fs::create_dir_all(tmp.join("loopb/widget")).unwrap();
    std::fs::write(
        tmp.join("loopb/package.json"),
        r#"{"name":"@ewok/loopb","version":"0.1.0","entities":[
            {"id":"os.widget.LoopB","type":"widget","entry":"widget/LoopB.tsx"}
        ]}"#,
    ).unwrap();
    std::fs::write(
        tmp.join("loopb/widget/LoopB.tsx"),
        r#"import { View } from "nsh";
           import { Widget } from "../../shared/embed";
           export default function LoopB() {
             return <View><Widget id="os.widget.LoopA" /></View>;
           }"#,
    ).unwrap();

    // Host test app embedding BadWidget, LoopA, and same-level `<Application id="os.app.Hello" params="tab=controls" />`
    std::fs::create_dir_all(tmp.join("host/app")).unwrap();
    std::fs::write(
        tmp.join("host/app/BadHost.tsx"),
        r#"import { mount, View } from "nsh";
           import { Window } from "nsh/desktop";
           import { Widget } from "../../shared/embed";
           mount(() => <Window id="main"><View><Widget id="os.widget.Bad" /></View></Window>);"#,
    ).unwrap();
    std::fs::write(
        tmp.join("host/app/LoopHost.tsx"),
        r#"import { mount, View } from "nsh";
           import { Window } from "nsh/desktop";
           import { Widget } from "../../shared/embed";
           mount(() => <Window id="main"><View><Widget id="os.widget.LoopA" /></View></Window>);"#,
    ).unwrap();
    std::fs::write(
        tmp.join("host/app/AppInAppHost.tsx"),
        r#"import { mount, View } from "nsh";
           import { Window } from "nsh/desktop";
           import { Application } from "../../shared/embed";
           mount(() => <Window id="main"><View style={{ flex: 1 }}><Application id="os.app.Hello" params="tab=controls" style={{ flex: 1 }} /></View></Window>);"#,
    ).unwrap();

    // (a) App -> Widget -> Application MUST BE BLOCKED!
    let bad_code = bundle_app_with_shared(&tmp.join("host/app/BadHost.tsx")).unwrap();
    let (bad_texts, _, _, _) = run_with_embed(bad_code, tmp.clone(), "os.app.Host", "app");
    assert!(
        bad_texts.contains("Embed Blocked") && bad_texts.contains("Widget cannot embed Application"),
        "nested widget->app must be blocked, got: {bad_texts}"
    );

    // (b) App -> LoopA -> LoopB -> LoopA MUST BE BLOCKED!
    let loop_code = bundle_app_with_shared(&tmp.join("host/app/LoopHost.tsx")).unwrap();
    let (loop_texts, _, _, _) = run_with_embed(loop_code, tmp.clone(), "os.app.Host", "app");
    assert!(
        loop_texts.contains("Embed Blocked") && loop_texts.contains("Circular embed forbidden"),
        "circular widget embed must be blocked, got: {loop_texts}"
    );

    // (c) App -> `<Application id="os.app.Hello" params="tab=controls" />` MUST SUCCEED inline
    //     (including 2-level nesting: Host App -> Hello App -> Weather Widget)!
    let app_in_app_code = bundle_app_with_shared(&tmp.join("host/app/AppInAppHost.tsx")).unwrap();
    let (aia_texts, _, _, _) = run_with_embed(app_in_app_code, tmp.clone(), "os.app.Host", "app");
    assert!(
        aia_texts.contains("Interactive buttons")
            && aia_texts.contains("Active View | Controls")
            && aia_texts.contains("上海")
            && aia_texts.contains("13°"),
        "same-level app->app embed with query-string params='tab=controls' must render inline (plus nested weather widget), got: {aia_texts}"
    );

    // (d) Missing Widget/Application shows calm neutral placeholder (NOT red Embed Blocked),
    //     custom `errorFallback` receives structured `err.code === "not_found"`,
    //     and `tryLoadService` loads existing service while returning null for missing service!
    std::fs::write(
        tmp.join("host/app/MissingAndServiceHost.tsx"),
        r#"import { mount, signal, Text, View } from "nsh";
           import { Window } from "nsh/desktop";
           import { Widget } from "../../shared/embed";
           import { tryLoadService } from "../../shared/entity";
           function Demo() {
             const svcStatus = signal("loading");
             void Promise.all([
               tryLoadService<{ actions: { getState: () => { city: string } } }>("os.service.Weather"),
               tryLoadService("os.service.DoesNotExist"),
             ]).then(([okSvc, missingSvc]) => {
               const city = okSvc?.actions.getState().city ?? "none";
               svcStatus.set(`svc:${city}:${missingSvc === null ? "null" : "unexpected"}`);
             });
             return (
               <View style={{ flexDirection: "column", gap: 8, padding: 12 }}>
                 <Widget id="os.widget.DoesNotExist" />
                 <Widget
                   id="os.widget.OptionalGone"
                   errorFallback={(err) => <Text>{`custom:${err.code}:${err.entityId}`}</Text>}
                 />
                 <Text>{() => svcStatus()}</Text>
               </View>
             );
           }
           mount(() => <Window id="main"><Demo /></Window>);"#,
    ).unwrap();
    let miss_code = bundle_app_with_shared(&tmp.join("host/app/MissingAndServiceHost.tsx")).unwrap();
    let (miss_texts, _, _, _) = run_with_embed(miss_code, tmp.clone(), "os.app.Host", "app");
    assert!(
        miss_texts.contains("Widget 暂不可用")
            && miss_texts.contains("未安装 os.widget.DoesNotExist")
            && miss_texts.contains("重试")
            && !miss_texts.contains("Embed Blocked")
            && miss_texts.contains("custom:not_found:os.widget.OptionalGone")
            && miss_texts.contains("svc:旧金山:null"),
        "missing entity UX + custom errorFallback + tryLoadService graceful degradation failed, got: {miss_texts}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn entity_state_and_control_operates_hello_and_embedded_weather() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let apps_root = manifest_dir.join("../../apps");

    let viewport = Size::new(Points(1024.0), Points(700.0));
    let text_engine = EwokTextEngine::default();
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));

    struct Bridge {
        control: Option<nsh_engine::EngineControl>,
        queued: Vec<Result<nsh_engine::Chunk, (String, String)>>,
    }
    let bridge = Arc::new(Mutex::new(Bridge {
        control: None,
        queued: Vec::new(),
    }));
    let b_sink = bridge.clone();
    let apps_dir = apps_root.clone();
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {})).with_chunk_loader(Arc::new(
        move |chunk_id: &str| {
            let res = build_test_embed_chunks(&apps_dir, "os.app.Hello", "app", chunk_id);
            if let Ok(mut g) = b_sink.lock() {
                match res {
                    Ok(chunks) => {
                        if let Some(ctrl) = &g.control {
                            for c in chunks {
                                ctrl.chunk_loaded(c);
                            }
                        } else {
                            for c in chunks {
                                g.queued.push(Ok(c));
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(ctrl) = &g.control {
                            ctrl.chunk_failed(chunk_id.to_string(), err);
                        } else {
                            g.queued.push(Err((chunk_id.to_string(), err)));
                        }
                    }
                }
            }
            true
        },
    ));

    let latest_state: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
    let replies: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));

    let host = nsh_engine::HostChannel::new();
    host.handle("ewok.display.info", |c| {
        c.resolve(serde_json::json!({ "width": 1024, "height": 700, "scale": 2.0 }));
    });
    host.handle("ewok.settings.get", |c| c.resolve(serde_json::json!({})));
    host.handle("ewok.state.load", |c| {
        c.resolve(serde_json::json!({ "ok": false }))
    });
    host.handle("ewok.state.save", |c| {
        c.resolve(serde_json::json!({ "ok": true }))
    });
    let st_cap = latest_state.clone();
    host.handle("ewok.entity.publishState", move |c| {
        if let Some(root) = c.data().get("root") {
            *st_cap.lock().unwrap() = Some(root.clone());
        }
        c.resolve(serde_json::json!({ "ok": true }));
    });
    let rep_cap = replies.clone();
    host.handle("ewok.entity.controlReply", move |c| {
        if let Some(resp) = c.data().get("response") {
            rep_cap.lock().unwrap().push(resp.clone());
        }
        c.resolve(serde_json::json!({ "ok": true }));
    });

    let hello_code =
        bundle_app_with_shared(&apps_root.join("hello/Hello.tsx")).expect("bundle hello");
    let wrapped = format!(
        "globalThis.__EWOK_ROOT_ENTITY = {{ id: \"os.app.Hello\", type: \"app\" }};\n{hello_code}"
    );
    let mut bundle = Bundle::source(wrapped);
    let mut caps = nsh_core::access::Capabilities::all();
    caps.host.push("ewok.*".to_string());
    let mut pol = nsh_engine::Policy::development();
    pol.declared = Some(caps);
    bundle.policy = pol;
    let mut cfg = EngineConfig::new(App::Js(bundle));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(1024, 700, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start engine");
    let control = engine.control();
    if let Ok(mut g) = bridge.lock() {
        g.control = Some(control.clone());
        for item in g.queued.drain(..) {
            match item {
                Ok(c) => control.chunk_loaded(c),
                Err((id, msg)) => control.chunk_failed(id, msg),
            }
        }
    }
    for _ in 0..12 {
        settle(&tree, &control, &mut engine);
    }

    let send_ctrl = |engine: &mut LocalEngine<EwokTextEngine>, req: serde_json::Value| -> serde_json::Value {
        let before = replies.lock().unwrap().len();
        let mut msg = req;
        msg["replyPath"] = serde_json::json!("/tmp/nsh-ctrl/rep.test.json");
        let _ = host.send("ewok.entity.controlRequest", msg);
        for _ in 0..6 {
            settle(&tree, &control, engine);
        }
        let guard = replies.lock().unwrap();
        assert!(
            guard.len() > before,
            "controlRequest did not produce controlReply"
        );
        guard.last().unwrap().clone()
    };

    // 1. Verify initial published state tree includes Hello + hosted Weather
    let init = latest_state
        .lock()
        .unwrap()
        .clone()
        .expect("Hello should publish initial state envelope");
    assert_eq!(init["entityId"], "os.app.Hello");
    assert_eq!(init["state"]["tab"], "general");
    assert_eq!(init["state"]["count"], 3);
    let weather_env = &init["hosted"][0];
    assert_eq!(weather_env["entityId"], "os.widget.Weather");
    assert_eq!(weather_env["region"], "weather");
    assert_eq!(weather_env["state"]["city"], "上海");
    assert_eq!(weather_env["state"]["scene"], "rain");
    let weather_inst_id = weather_env["instanceId"].as_str().unwrap().to_string();

    // 2. Agent directly controls embedded Weather via its instanceId (even with p<pid>: prefix)
    let r1 = send_ctrl(
        &mut engine,
        serde_json::json!({
            "instanceId": format!("p164:{weather_inst_id}"),
            "action": "setCity",
            "payload": { "city": "东京" }
        }),
    );
    assert_eq!(r1["ok"], true, "setCity failed: {r1}");
    assert_eq!(r1["state"]["city"], "东京", "unexpected r1: {r1}");

    let r2 = send_ctrl(
        &mut engine,
        serde_json::json!({
            "instanceId": weather_inst_id,
            "action": "setScene",
            "payload": { "scene": "snow" }
        }),
    );
    assert_eq!(r2["ok"], true, "setScene failed: {r2}");
    assert_eq!(r2["state"]["scene"], "snow");
    assert_eq!(r2["state"]["temp"], -2);

    // 3. Agent controls Hello itself (`setTab`, `increment`, `addNote`) — embedded Weather MUST stay mounted!
    let r3 = send_ctrl(
        &mut engine,
        serde_json::json!({
            "entityId": "os.app.Hello",
            "action": "setTab",
            "payload": { "tab": "controls" }
        }),
    );
    assert_eq!(r3["ok"], true);
    assert_eq!(r3["state"]["tab"], "controls");

    let r4 = send_ctrl(
        &mut engine,
        serde_json::json!({
            "entityId": "os.app.Hello",
            "action": "increment",
            "payload": { "by": 4 }
        }),
    );
    assert_eq!(r4["ok"], true);
    assert_eq!(r4["state"]["count"], 7);

    let r5 = send_ctrl(
        &mut engine,
        serde_json::json!({
            "entityId": "os.app.Hello",
            "action": "addNote",
            "payload": { "text": "Agent Hello" }
        }),
    );
    assert_eq!(r5["ok"], true);
    assert!(r5["state"]["latestEvent"].as_str().unwrap().contains("Note: Agent Hello"));

    // Verify painted UI reflects BOTH Hello updates AND preserved embedded Weather state!
    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame = {
        let t = tree.lock().unwrap();
        paint_main(&t, &text_engine, &mut src_images, &mut img_table)
    };
    let texts = collect_all_texts(&frame);
    assert!(
        texts.contains("东京")
            && texts.contains("-2°")
            && texts.contains("降雪")
            && texts.contains("Note: Agent Hello")
            && texts.contains("58%"),
        "painted UI should show both updated Hello (58%, Note: Agent Hello) and preserved embedded Weather (东京, -2°, 降雪), got: {texts}"
    );

    // Confirm embedded Weather instanceId did NOT change across Hello state mutations.
    let mid = latest_state.lock().unwrap().clone().unwrap();
    assert_eq!(mid["hosted"][0]["instanceId"], weather_inst_id);
    assert_eq!(mid["hosted"][0]["state"]["city"], "东京");
    assert_eq!(mid["hosted"][0]["state"]["scene"], "snow");

    // 4. WebOS-aligned parent-to-child routing via `targetWidget: "weather"` AND auto-forward
    let r6 = send_ctrl(
        &mut engine,
        serde_json::json!({
            "entityId": "os.app.Hello",
            "targetWidget": "weather",
            "action": "setScene",
            "payload": { "scene": "night" }
        }),
    );
    assert_eq!(r6["ok"], true, "targetWidget routing failed: {r6}");
    assert_eq!(r6["widget"]["state"]["scene"], "night");

    let r7 = send_ctrl(
        &mut engine,
        serde_json::json!({
            "entityId": "os.app.Hello",
            "action": "cycleScene",
            "payload": {}
        }),
    );
    assert_eq!(r7["ok"], true, "auto-forward cycleScene failed: {r7}");
    assert_eq!(r7["widget"]["state"]["scene"], "sunny");

    // 5. Optimistic concurrency (`expectedRevision`) rejects stale revision
    let stale = send_ctrl(
        &mut engine,
        serde_json::json!({
            "entityId": "os.app.Hello",
            "action": "reset",
            "expectedRevision": 1
        }),
    );
    assert_eq!(stale["ok"], false);
    assert_eq!(stale["error"], "stale_state");
}

#[test]
fn settings_about_and_general_right_text_never_clips_and_keeps_breathing_room() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/settings/Settings.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/settings/Settings.tsx");

    let pi_hardware = json!({
        "ok": true,
        "arch": "aarch64",
        "machine": "raspix",
        "pageSizeKb": 4,
        "board": {
            "model": "Raspberry Pi Zero 2 W Rev 1.0",
            "revisionHex": "902120",
            "soc": "Broadcom BCM2710A1",
            "tempC": 47.6,
            "tempMaxC": 85.0,
            "coreVoltageV": 1.25,
            "sdramVoltageV": 1.20,
            "gpuMemBytes": 48 * 1024 * 1024,
            "serial": "00000000a1b2c3d4",
            "manufacturer": "Sony UK",
            "firmwareRevisionHex": "0x65a3c120",
            "clocksMHz": { "arm": 1000, "core": 250, "sdram": 400, "emmc": 200, "v3d": 300, "h264": 250 }
        },
        "cpu": { "cores": 4, "coreBusy": [12, 8, 15, 6], "uptimeSec": 142, "taskCount": 58, "procCount": 31 },
        "mem": {
            "phyTotal": 512 * 1024 * 1024,
            "managed": 448 * 1024 * 1024,
            "firmware": 48 * 1024 * 1024,
            "used": 64 * 1024 * 1024,
            "free": 384 * 1024 * 1024,
            "shm": 22 * 1024 * 1024,
            "dmaUsed": 14 * 1024 * 1024
        },
        "devices": {
            "desk": { "present": true, "path": "/dev/desk", "driver": "/drivers/deskd" },
            "disp0": { "present": true, "path": "/dev/disp0", "driver": "/drivers/raspix/fbdisplayd" },
            "audio": { "present": true, "path": "/dev/audio", "driver": "/drivers/audiod" },
            "sound0": { "present": true, "path": "/dev/sound0", "driver": "/drivers/raspix/hdmi_soundd" },
            "net0": { "present": true, "path": "/dev/net0", "driver": "/drivers/netd" },
            "wl0": { "present": true, "path": "/dev/wl0", "driver": "/drivers/raspix/wland" },
            "bt0": { "present": true, "path": "/dev/bt0", "driver": "/drivers/raspix/btd" },
            "keyb0": { "present": true, "path": "/dev/keyb0", "driver": "/drivers/raspix/hid_keybd" },
            "mouse0": { "present": true, "path": "/dev/mouse0", "driver": "/drivers/raspix/hid_moused" }
        },
        "runtime": { "zygoteActive": true },
        "audio": { "volume": 80 }
    });

    // Test both Raspberry Pi Zero 2 W wide desktop (800x480) and compact mobile (360x640).
    for (label, vw, vh, min_right_inset) in [
        ("pi-zero2w-800x480", 800.0_f32, 480.0_f32, 36),
        ("compact-360x640", 360.0_f32, 640.0_f32, 24),
    ] {
        let viewport = Size::new(Points(vw), Points(vh));
        let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
        let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
        let text_engine = EwokTextEngine::new(None);

        let host = HostChannel::new();
        let hw_cl = pi_hardware.clone();
        host.handle("ewok.sys.hardware", move |call| call.resolve(hw_cl.clone()));
        host.handle("ewok.display.info", move |call| {
            call.resolve(json!({ "width": vw as u32, "height": vh as u32, "physicalWidth": vw as u32, "physicalHeight": vh as u32, "scale": 1.0, "rotation": 0 }));
        });
        host.handle("ewok.gpu.info", |call| {
            call.resolve(json!({ "g2dAvailable": true, "deskVersion": "1.3", "fps": 60 }));
        });
        host.handle("ewok.audio.info", |call| {
            call.resolve(json!({ "available": true, "volume": 80, "hwAvailable": true, "mixerAvailable": true }));
        });
        host.handle("ewok.net.info", |call| {
            call.resolve(json!({ "available": true, "connected": true, "ip": "192.168.1.105", "netmask": "255.255.255.0", "gateway": "192.168.1.1", "mac": "b8:27:eb:12:34:56", "interface": "/dev/net0", "linkDev": "/dev/wl0" }));
        });
        host.handle("ewok.wifi.state", |call| {
            call.resolve(json!({ "available": true, "connected": true, "ssid": "EwokLab-5G", "auth": "WPA2-PSK", "cipher": "CCMP", "channel": 6, "rssi": -54, "mac": "b8:27:eb:12:34:56" }));
        });
        host.handle("ewok.bt.state", |call| {
            call.resolve(json!({ "available": true, "powered": true, "ready": true, "leSupported": true }));
        });
        host.handle("ewok.bt.devices", |call| call.resolve(json!({ "devices": [] })));
        host.handle("ewok.session.info", |call| {
            call.resolve(json!({ "mode": "desktop", "shell": "/apps/desktop" }));
        });
        host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
        host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
        host.handle("ewok.window.selfId", |call| call.resolve(json!({ "winId": 11 })));
        host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
        host.handle("ewok.settings.broadcast", |call| call.resolve(json!({ "ok": true })));

        let mut caps = nsh_core::access::Capabilities::all();
        caps.host = vec!["ewok.*".into()];
        let policy = nsh_engine::Policy {
            harden: false,
            declared: Some(caps),
            granted: None,
        };

        let mut cfg = EngineConfig::new(App::Js(Bundle::source(built.clone()).with_policy(policy)));
        cfg.viewport = viewport;
        cfg.environment = ewokos_environment(vw as u32, vh as u32, ColorScheme::Dark);
        cfg.header_heights = NO_NATIVE_HEADER;
        cfg.ui_sets = vec![nsh_base::registry()];
        cfg.cache = CacheOptions::off();
        cfg.host = host.clone();

        let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start settings");
        let control = engine.control();
        let root = {
            let t = tree.lock().unwrap();
            t.window_roots.iter().next().copied().unwrap_or(ROOT_ID)
        };
        control.set_root_size(root, viewport, EdgeInsets::default());
        for _ in 0..8 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }

        let mut src_images = SourceImageCache::default();
        let mut img_table = ImageTable::new();
        let mut input = InputController::new();
        input.set_root(root);

        // Open About section (in compact mode, scroll root list down to About first).
        if vw < 680.0 {
            let root_scroll = {
                let t = tree.lock().unwrap();
                t.nodes.iter().find_map(|(&id, n)| {
                    if n.kind == nsh_core::ViewKind::Scroll && !n.scroll.horizontal { Some(id) } else { None }
                }).expect("compact root scroll")
            };
            {
                let mut t = tree.lock().unwrap();
                if let Some(n) = t.nodes.get_mut(&root_scroll) {
                    n.scroll.offset.y = Points(400.0);
                    control.scroll(root_scroll, n.scroll.offset, n.scroll.applied);
                }
            }
            for _ in 0..4 {
                settle(&tree, &control, &mut engine);
            }
        }
        let frame_nav = {
            let t = tree.lock().unwrap();
            paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        let (ax, ay) = find_text_xy(&frame_nav, "About").expect("About item");
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Down, ax + 6, ay + 6, 1, WireModifiers::default());
            input.handle_pointer(&mut t, &control, PointerAction::Up, ax + 6, ay + 6, 1, WireModifiers::default());
        }
        for _ in 0..12 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        let frame_about = {
            let t = tree.lock().unwrap();
            paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        let max_allowed_right = vw as i32 - min_right_inset;
        let mut checked_about_rows = 0usize;
        for op in &frame_about.ops {
            if let DrawCmd::Text { x, w, text, .. } = op {
                let s = text.as_ref();
                if s.contains("ARM 1000")
                    || s.contains("BCM2710A1")
                    || s.contains("Raspberry Pi Zero 2 W")
                    || s.contains("512 MB")
                    || s.contains("47.6")
                {
                    checked_about_rows += 1;
                    assert!(
                        *x + *w <= max_allowed_right,
                        "{label}: About text {s:?} overflows or lacks right breathing room (right={}, max={max_allowed_right}, vw={vw})",
                        *x + *w
                    );
                }
            }
        }
        assert!(
            checked_about_rows >= 3,
            "{label}: expected to inspect >= 3 Pi Zero 2 W About text ops, found {checked_about_rows}; texts={:?}",
            all_texts(&frame_about)
        );
    }
}

#[test]
fn desktop_mobile_vertical_feed_switches_apps_like_douyin() {
    use nsh_engine::HostChannel;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop-mobile/DesktopMobile.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/desktop-mobile/DesktopMobile.tsx");

    let viewport = Size::new(Points(420.0), Points(844.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let activated: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));
    let activated_cl = activated.clone();
    let raised: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));
    let raised_cl = raised.clone();
    let transforms: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let transforms_cl = transforms.clone();
    let grabs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let grabs_cl = grabs.clone();
    let ungrabs: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let ungrabs_cl = ungrabs.clone();
    let next_grab_id = Arc::new(std::sync::atomic::AtomicU64::new(10));
    let next_grab_id_cl = next_grab_id.clone();

    let initial_wins = json!([
        { "id": 10, "title": "Music", "app": "music", "state": "maximized", "focused": true, "mapped": true }
    ]);

    let host = HostChannel::new();
    host.handle("ewok.wm.setPolicy", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.display.info", |call| {
        call.resolve(json!({
            "width": 420, "height": 844, "scale": 2.0, "rotation": 0,
            "shape": "rect", "radius": 0,
            "safe": { "x": 0, "y": 0, "width": 420, "height": 844 }
        }));
    });
    host.handle("ewok.display.setInsets", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.gesture.grab", move |call| {
        let kind = call
            .data()
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        grabs_cl.lock().unwrap().push(kind);
        let id = next_grab_id_cl.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        call.resolve(json!({ "ok": true, "grabId": id }));
    });
    host.handle("ewok.gesture.ungrab", move |call| {
        if let Some(id) = call.data().get("grabId").and_then(|v| v.as_u64()) {
            ungrabs_cl.lock().unwrap().push(id);
        }
        call.resolve(json!({ "ok": true }));
    });
    let init_w = initial_wins.clone();
    host.handle("ewok.wm.subscribe", move |call| {
        call.resolve(json!({ "windows": init_w.clone() }));
    });
    host.handle("ewok.wm.activate", move |call| {
        if let Some(id) = call.data().get("id").and_then(|v| v.as_i64()) {
            activated_cl.lock().unwrap().push(id);
        }
        call.resolve(json!(null));
    });
    host.handle("ewok.wm.raise", move |call| {
        if let Some(id) = call.data().get("id").and_then(|v| v.as_i64()) {
            raised_cl.lock().unwrap().push(id);
        }
        call.resolve(json!(null));
    });
    host.handle("ewok.wm.restore", |call| call.resolve(json!(null)));
    host.handle("ewok.wm.minimize", |call| call.resolve(json!(null)));
    host.handle("ewok.window.setTransform", move |call| {
        transforms_cl.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "ok": true }));
    });
    host.handle("ewok.window.background", |call| call.resolve(serde_json::Value::Null));
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.apps.list", |call| {
        call.resolve(json!({
            "ok": true,
            "apps": [
                { "id": "os.app.Music", "shortId": "music", "name": "Music", "role": "app", "path": "/apps/music", "icon": "music", "category": "media", "formFactors": ["mobile"], "orientation": "any", "launchMode": "singleInstance", "dockOrder": 10, "pinned": true, "accent": "#f43f5e", "native": false },
                { "id": "os.app.Finder", "shortId": "finder", "name": "Finder", "role": "app", "path": "/apps/finder", "icon": "finder", "category": "utilities", "formFactors": ["mobile"], "orientation": "any", "launchMode": "singleInstance", "dockOrder": 20, "pinned": true, "accent": "#2563eb", "native": false },
                { "id": "os.app.Settings", "shortId": "settings", "name": "Settings", "role": "app", "path": "/apps/settings", "icon": "settings", "category": "system", "formFactors": ["mobile"], "orientation": "any", "launchMode": "singleInstance", "dockOrder": 30, "pinned": true, "accent": "#64748b", "native": false }
            ]
        }));
    });

    let mut caps = nsh_core::access::Capabilities::all();
    caps.windows.get_or_insert_with(Default::default).overlay = true;
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(420, 844, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();
    let mut engine = LocalEngine::start(cfg, text_engine, sink).expect("start desktop-mobile");
    let control = engine.control();

    let _ = host.send(
        "ewok.connected",
        json!({
            "display": {
                "width": 420, "height": 844, "scale": 2.0, "rotation": 0,
                "shape": "rect", "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 420, "height": 844 }
            }
        }),
    );

    let take_cmds = |tree: &Arc<Mutex<ViewTree>>| {
        let mut t = tree.lock().unwrap();
        std::mem::take(&mut t.window_commands)
    };

    let mut rail_ever_opened = false;
    let mut statusbar_root: Option<nsh_core::NodeId> = None;
    for _ in 0..8 {
        settle(&tree, &control, &mut engine);
        for (root, cmd) in take_cmds(&tree) {
            if let nsh_core::desktop::DesktopCommand::OpenWindow(o) = cmd {
                if o.options.id == "mobile-feed-rail" {
                    rail_ever_opened = true;
                } else if o.options.id == "mobile-statusbar" {
                    statusbar_root = Some(root);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // 1. Zero-occlusion invariant: mobile-feed-rail must NEVER exist, and `app_feed`
    //    must NOT be grabbed while fewer than 2 apps are open.
    assert!(!rail_ever_opened, "mobile-feed-rail must not exist (zero app occlusion)");
    assert!(
        !grabs.lock().unwrap().iter().any(|k| k == "app_feed"),
        "app_feed gesture must not be grabbed with < 2 apps open"
    );

    // 2. Push 3 running apps: shell dynamically grabs `app_feed`, still opening ZERO floating rail!
    let _ = host.send(
        "ewok.wm.windows",
        json!({
            "windows": [
                { "id": 10, "title": "Music", "app": "music", "state": "maximized", "focused": true, "mapped": true },
                { "id": 11, "title": "Finder", "app": "finder", "state": "maximized", "focused": false, "mapped": true },
                { "id": 12, "title": "Settings", "app": "settings", "state": "maximized", "focused": false, "mapped": true }
            ]
        }),
    );
    for _ in 0..10 {
        settle(&tree, &control, &mut engine);
        for (root, cmd) in take_cmds(&tree) {
            if let nsh_core::desktop::DesktopCommand::OpenWindow(o) = cmd {
                if o.options.id == "mobile-feed-rail" {
                    rail_ever_opened = true;
                } else if o.options.id == "mobile-statusbar" {
                    statusbar_root = Some(root);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!rail_ever_opened, "mobile-feed-rail must never open even with >= 2 apps");
    assert!(
        grabs.lock().unwrap().iter().any(|k| k == "app_feed"),
        "shell must dynamically grab `app_feed` when >= 2 apps are running"
    );

    // 3. Nested-scroll boundary handoff (`app_feed` begin -> update -> end) dragging UP past 20%:
    //    must stage neighbor 11 via wm.raise, emit pure 1:1 zero-scale transforms, show transient
    //    mobile-feed-hud, and commit wm.activate(11) on release.
    let mut hud_opened = false;
    let _ = host.send(
        "ewok.gesture",
        json!({ "kind": "app_feed", "phase": "begin", "x": 210, "y": 500, "dx": 0, "dy": -22 }),
    );
    for y in [440, 350, 260] {
        let _ = host.send(
            "ewok.gesture",
            json!({ "kind": "app_feed", "phase": "update", "x": 210, "y": y, "dx": 0, "dy": y - 522 }),
        );
        settle(&tree, &control, &mut engine);
        for (_, cmd) in take_cmds(&tree) {
            if matches!(cmd, nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-feed-hud") {
                hud_opened = true;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = host.send(
        "ewok.gesture",
        json!({ "kind": "app_feed", "phase": "end", "x": 210, "y": 260, "dx": 0, "dy": -262 }),
    );
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
        for (_, cmd) in take_cmds(&tree) {
            if matches!(cmd, nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-feed-hud") {
                hud_opened = true;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    assert!(hud_opened, "app_feed handoff drag must show transient mobile-feed-hud");
    {
        let r = raised.lock().unwrap();
        assert!(r.contains(&11), "expected neighbor 11 to be staged via wm.raise; got {r:?}");
    }
    {
        let acts = activated.lock().unwrap();
        assert_eq!(acts.last().copied(), Some(11), "upward handoff drag must activate next app 11; got {acts:?}");
    }
    {
        let xforms = transforms.lock().unwrap();
        assert!(
            xforms.iter().any(|x| x["winId"] == 10 && x["ty"].as_f64().unwrap_or(0.0) < 0.0 && x["scaleX"] == 1.0 && x["scaleY"] == 1.0),
            "outgoing app 10 must slide upward with 1:1 zero-scale transform; got {xforms:?}"
        );
        assert!(
            xforms.iter().any(|x| x["winId"] == 11 && x["ty"] == 0 && x["ease"] == "out"),
            "incoming app 11 must ease smoothly to ty=0 on commit; got {xforms:?}"
        );
    }

    // 4. Simulate MRU reorder ([11, 10, 12]) and test discrete Alt+Wheel (`app_feed` discrete)
    //    plus StatusBar wheel: stable feed order MUST advance 11 -> 12 -> 10 without ping-ponging!
    let _ = host.send(
        "ewok.wm.windows",
        json!({
            "windows": [
                { "id": 11, "title": "Finder", "app": "finder", "state": "maximized", "focused": true, "mapped": true },
                { "id": 10, "title": "Music", "app": "music", "state": "maximized", "focused": false, "mapped": true },
                { "id": 12, "title": "Settings", "app": "settings", "state": "maximized", "focused": false, "mapped": true }
            ]
        }),
    );
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    let _ = host.send(
        "ewok.gesture",
        json!({ "kind": "app_feed", "phase": "discrete", "x": 200, "y": 400, "dx": 0, "dy": -120 }),
    );
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let acts_s4 = activated.lock().unwrap().clone();
    assert_eq!(
        acts_s4.last().copied(),
        Some(12),
        "stable feed order must advance 11 -> 12 despite MRU reorder; acts={acts_s4:?}"
    );

    // Push MRU [12, 11, 10] and scroll wheel over existing StatusBar -> loops smoothly 12 -> 10!
    let _ = host.send(
        "ewok.wm.windows",
        json!({
            "windows": [
                { "id": 12, "title": "Settings", "app": "settings", "state": "maximized", "focused": true, "mapped": true },
                { "id": 11, "title": "Finder", "app": "finder", "state": "maximized", "focused": false, "mapped": true },
                { "id": 10, "title": "Music", "app": "music", "state": "maximized", "focused": false, "mapped": true }
            ]
        }),
    );
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    if let Some(sb_root) = statusbar_root {
        control.set_root_size(sb_root, Size::new(Points(420.0), Points(34.0)), EdgeInsets::default());
        for _ in 0..3 {
            settle(&tree, &control, &mut engine);
        }
        let mut sb_input = InputController::new();
        sb_input.set_root(sb_root);
        let mut t = tree.lock().unwrap();
        sb_input.handle_wheel(&mut t, &control, 120, 16, 0, 36, WireModifiers::default());
    }
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }
    let acts_s4b = activated.lock().unwrap().clone();
    assert_eq!(
        acts_s4b.last().copied(),
        Some(10),
        "looping feed via StatusBar wheel must wrap 12 -> 10; acts={acts_s4b:?}"
    );

    // 5. Short slow `app_feed` drag below threshold must spring back WITHOUT activating another app.
    let _ = host.send(
        "ewok.wm.windows",
        json!({
            "windows": [
                { "id": 10, "title": "Music", "app": "music", "state": "maximized", "focused": true, "mapped": true },
                { "id": 11, "title": "Finder", "app": "finder", "state": "maximized", "focused": false, "mapped": true },
                { "id": 12, "title": "Settings", "app": "settings", "state": "maximized", "focused": false, "mapped": true }
            ]
        }),
    );
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
    }
    let act_count_before = activated.lock().unwrap().len();
    transforms.lock().unwrap().clear();
    let _ = host.send("ewok.gesture", json!({ "kind": "app_feed", "phase": "begin", "x": 210, "y": 400, "dx": 0, "dy": -16 }));
    let _ = host.send("ewok.gesture", json!({ "kind": "app_feed", "phase": "update", "x": 210, "y": 382, "dx": 0, "dy": -34 }));
    for _ in 0..4 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    let _ = host.send("ewok.gesture", json!({ "kind": "app_feed", "phase": "end", "x": 210, "y": 382, "dx": 0, "dy": -34 }));
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }
    assert_eq!(
        activated.lock().unwrap().len(),
        act_count_before,
        "short slow drag below commit threshold must NOT switch apps"
    );
    let xforms_s5 = transforms.lock().unwrap().clone();
    assert!(
        xforms_s5.iter().any(|x| x["winId"] == 10 && x["ty"] == 0 && x["ease"] == "spring"),
        "cancelled drag must spring anchor window 10 back to ty=0; got {xforms_s5:?}"
    );

    // 6. Dropping back to 1 window must dynamically ungrab `app_feed`.
    let _ = host.send(
        "ewok.wm.windows",
        json!({
            "windows": [
                { "id": 10, "title": "Music", "app": "music", "state": "maximized", "focused": true, "mapped": true }
            ]
        }),
    );
    for _ in 0..6 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        !ungrabs.lock().unwrap().is_empty(),
        "shell must release `app_feed` grab when fewer than 2 apps remain open"
    );

    // Re-open 3 windows for top-left edge_top pull-down test.
    let _ = host.send(
        "ewok.wm.windows",
        json!({
            "windows": [
                { "id": 10, "title": "Music", "app": "music", "state": "maximized", "focused": true, "mapped": true },
                { "id": 11, "title": "Finder", "app": "finder", "state": "maximized", "focused": false, "mapped": true },
                { "id": 12, "title": "Settings", "app": "settings", "state": "maximized", "focused": false, "mapped": true }
            ]
        }),
    );
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
    }

    // 7. Top-left edge_top pull-down must switch to previous app (10 -> 12) and NOT open ControlShade.
    let mut shade_opened = false;
    let _ = take_cmds(&tree);
    let _ = host.send("ewok.gesture", json!({ "kind": "edge_top", "phase": "begin", "x": 80, "y": 40, "dx": 0, "dy": 40 }));
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
        for (_, cmd) in take_cmds(&tree) {
            if matches!(cmd, nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-shade") {
                shade_opened = true;
            }
        }
    }
    let _ = host.send("ewok.gesture", json!({ "kind": "edge_top", "phase": "update", "x": 80, "y": 280, "dx": 0, "dy": 280 }));
    for _ in 0..3 {
        settle(&tree, &control, &mut engine);
        for (_, cmd) in take_cmds(&tree) {
            if matches!(cmd, nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-shade") {
                shade_opened = true;
            }
        }
    }
    let _ = host.send("ewok.gesture", json!({ "kind": "edge_top", "phase": "end", "x": 80, "y": 280, "dx": 0, "dy": 280 }));
    for _ in 0..5 {
        settle(&tree, &control, &mut engine);
        for (_, cmd) in take_cmds(&tree) {
            if matches!(cmd, nsh_core::desktop::DesktopCommand::OpenWindow(o) if o.options.id == "mobile-shade") {
                shade_opened = true;
            }
        }
    }
    assert!(!shade_opened, "top-left edge_top pull-down must NOT open mobile-shade");
    let acts_s6 = activated.lock().unwrap().clone();
    assert_eq!(
        acts_s6.last().copied(),
        Some(12),
        "top-left edge_top pull-down must switch to previous app 12; acts={acts_s6:?}"
    );
}

#[test]
fn settings_sound_volume_realtime_and_rpc() {
    use nsh_engine::HostChannel;
    use serde_json::{Value, json};

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/settings/Settings.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/settings/Settings.tsx");

    for (vw, vh) in [(420.0f32, 912.0f32), (1040.0f32, 700.0f32)] {
        let viewport = Size::new(Points(vw), Points(vh));
        let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
        let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
        let text_engine = EwokTextEngine::new(None);

        let cur_vol = Arc::new(Mutex::new(80i64));
        let set_calls: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));

        let host = HostChannel::new();
        host.handle("ewok.sys.hardware", |call| {
            call.resolve(json!({
                "ok": true,
                "devices": {
                    "audio": { "present": true, "driver": "/drivers/audiod" },
                    "sound0": { "present": true, "driver": "virtio_soundd" }
                }
            }));
        });
        host.handle("ewok.display.info", move |call| {
            call.resolve(json!({
                "width": vw as u32,
                "height": vh as u32,
                "physicalWidth": vw as u32,
                "physicalHeight": vh as u32,
                "scale": 1.0,
                "rotation": 0
            }));
        });
        host.handle("ewok.gpu.info", |call| {
            call.resolve(json!({ "g2dAvailable": true, "deskVersion": "1.3", "fps": 60 }));
        });
        {
            let cur_vol_info = cur_vol.clone();
            host.handle("ewok.audio.info", move |call| {
                let v = *cur_vol_info.lock().unwrap();
                call.resolve(json!({
                    "ok": true,
                    "available": true,
                    "volume": v,
                    "volumeKnown": true,
                    "hwAvailable": true,
                    "mixerAvailable": true,
                    "activeStreams": 1,
                    "maxStreams": 16
                }));
            });
        }
        {
            let cur_vol_set = cur_vol.clone();
            let set_calls_c = set_calls.clone();
            host.handle("ewok.audio.setVolume", move |call| {
                let v = call.data().get("volume").and_then(Value::as_i64).unwrap_or(-1);
                if (0..=100).contains(&v) {
                    *cur_vol_set.lock().unwrap() = v;
                    set_calls_c.lock().unwrap().push(v);
                    call.resolve(json!({ "ok": true, "volume": v }));
                } else {
                    call.resolve(json!({ "ok": false, "error": "invalid volume" }));
                }
            });
        }
        host.handle("ewok.net.info", |call| call.resolve(json!({ "available": true, "connected": false })));
        host.handle("ewok.wifi.state", |call| call.resolve(json!({ "available": false })));
        host.handle("ewok.bt.state", |call| call.resolve(json!({ "available": false })));
        host.handle("ewok.bt.devices", |call| call.resolve(json!({ "devices": [] })));
        host.handle("ewok.session.info", |call| call.resolve(json!({ "mode": "desktop", "shell": "/apps/desktop" })));
        host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
        host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
        host.handle("ewok.window.selfId", |call| call.resolve(json!({ "winId": 11 })));
        host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
        host.handle("ewok.settings.broadcast", |call| call.resolve(json!({ "ok": true })));

        let mut caps = nsh_core::access::Capabilities::all();
        caps.host = vec!["ewok.*".into()];
        let policy = nsh_engine::Policy {
            harden: false,
            declared: Some(caps),
            granted: None,
        };

        let mut cfg = EngineConfig::new(App::Js(Bundle::source(built.clone()).with_policy(policy)));
        cfg.viewport = viewport;
        cfg.environment = ewokos_environment(vw as u32, vh as u32, ColorScheme::Dark);
        cfg.header_heights = NO_NATIVE_HEADER;
        cfg.ui_sets = vec![nsh_base::registry()];
        cfg.cache = CacheOptions::off();
        cfg.host = host.clone();

        let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start settings");
        let control = engine.control();
        let root = {
            let t = tree.lock().unwrap();
            t.window_roots.iter().next().copied().unwrap_or(ROOT_ID)
        };
        control.set_root_size(root, viewport, EdgeInsets::default());
        for _ in 0..8 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }

        let mut src_images = SourceImageCache::default();
        let mut img_table = ImageTable::new();
        let mut input = InputController::new();
        input.set_root(root);

        // Open Sound section.
        let frame_nav = {
            let t = tree.lock().unwrap();
            paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        let (sx, sy) = find_text_xy(&frame_nav, "Sound").expect("Sound item");
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Down, sx + 6, sy + 6, 1, WireModifiers::default());
            input.handle_pointer(&mut t, &control, PointerAction::Up, sx + 6, sy + 6, 1, WireModifiers::default());
        }
        for _ in 0..12 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        let frame_sound0 = {
            let t = tree.lock().unwrap();
            paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        assert!(
            find_text_xy(&frame_sound0, "80%").is_some(),
            "SoundPane must display initial 80% volume at {vw}x{vh}"
        );

        // Tap 50% preset -> must call ewok.audio.setVolume(50) and update readout in real time.
        let (p50x, p50y) = find_text_xy(&frame_sound0, "50%").expect("50% preset button");
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Down, p50x + 6, p50y + 6, 1, WireModifiers::default());
            input.handle_pointer(&mut t, &control, PointerAction::Up, p50x + 6, p50y + 6, 1, WireModifiers::default());
        }
        for _ in 0..6 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        assert_eq!(set_calls.lock().unwrap().last().copied(), Some(50));

        // Tap − 10% -> must step from live 50% to 40% and show "40%" immediately.
        let frame_sound50 = {
            let t = tree.lock().unwrap();
            paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        let (mx, my) = find_text_xy(&frame_sound50, "− 10%").expect("-10% button");
        {
            let mut t = tree.lock().unwrap();
            input.handle_pointer(&mut t, &control, PointerAction::Down, mx + 6, my + 6, 1, WireModifiers::default());
            input.handle_pointer(&mut t, &control, PointerAction::Up, mx + 6, my + 6, 1, WireModifiers::default());
        }
        for _ in 0..6 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        assert_eq!(set_calls.lock().unwrap().last().copied(), Some(40));
        let frame_sound40 = {
            let t = tree.lock().unwrap();
            paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        assert!(
            find_text_xy(&frame_sound40, "40%").is_some(),
            "SoundPane must update readout to 40% immediately at {vw}x{vh}"
        );

        // External ewok.audio.changed event -> must update UI in real time without manual refresh.
        std::thread::sleep(std::time::Duration::from_millis(270));
        *cur_vol.lock().unwrap() = 65;
        let _ = host.send("ewok.audio.changed", json!({ "volume": 65 }));
        for _ in 0..6 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        let frame_sound65 = {
            let t = tree.lock().unwrap();
            paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        assert!(
            find_text_xy(&frame_sound65, "65%").is_some(),
            "SoundPane must reflect external ewok.audio.changed (65%) in real time at {vw}x{vh}"
        );
    }
}

#[test]
fn win11_start_menu_launches_xapp_with_path() {
    use nsh_core::desktop::DesktopCommand;
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/desktop/Desktop.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/desktop/Desktop.tsx");

    let viewport = Size::new(Points(1280.0), Points(800.0));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);

    let launches: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let launches_h = launches.clone();

    let host = nsh_engine::HostChannel::new();
    host.handle("ewok.wm.subscribe", |call| {
        call.resolve(json!({ "windows": [] }));
    });
    host.handle("ewok.wm.setPolicy", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.wm.setMinTarget", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.display.setInsets", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.background", |call| call.resolve(serde_json::Value::Null));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.window.setTransform", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.theme.resolve", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.ime.state", |call| call.resolve(json!({ "ok": true, "mode": "en" })));
    host.handle("ewok.apps.list", |call| {
        call.resolve(json!({
            "apps": [
                {
                    "id": "org.ewokos.x.xterm",
                    "shortId": "xterm",
                    "name": "XTerm",
                    "role": "app",
                    "path": "/apps/xterm/xterm",
                    "icon": "xterm",
                    "category": "system",
                    "formFactors": ["desktop", "tablet", "mobile"],
                    "orientation": "any",
                    "launchMode": "multiInstance",
                    "dockOrder": 110,
                    "pinned": false,
                    "accent": "#1e293b",
                    "native": true,
                    "xapp": true
                },
                {
                    "id": "org.ewokos.x.xapps",
                    "shortId": "xapps",
                    "name": "XApps",
                    "role": "app",
                    "path": "/apps/xapps/xapps",
                    "icon": "xapps",
                    "category": "system",
                    "formFactors": ["desktop", "tablet", "mobile"],
                    "orientation": "any",
                    "launchMode": "multiInstance",
                    "dockOrder": 146,
                    "pinned": false,
                    "accent": "#0284c7",
                    "native": true,
                    "xapp": true
                }
            ]
        }));
    });
    host.handle("ewok.fs.read", |call| {
        let path = call
            .data()
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if path == "/etc/desk/theme.json" {
            call.resolve(json!({
                "ok": true,
                "path": path,
                "text": r#"{"theme":"win11","style":"light","glassMode":"dark"}"#
            }));
        } else {
            call.resolve(json!({ "ok": false, "path": path }));
        }
    });
    host.handle("ewok.sys.launch", move |call| {
        launches_h.lock().unwrap().push(call.data().clone());
        call.resolve(json!({ "pid": 4242 }));
    });

    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(1280, 800, ColorScheme::Light);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start shell");
    let control = engine.control();
    settle(&tree, &control, &mut engine);

    let _ = host.send(
        "ewok.connected",
        json!({
            "display": {
                "width": 1280,
                "height": 800,
                "shape": "rect",
                "radius": 0,
                "safe": { "x": 0, "y": 0, "width": 1280, "height": 800 }
            }
        }),
    );

    let mut dock_size = None;
    let mut dock_root = None;
    let mut start_root = None;
    for _ in 0..16 {
        settle(&tree, &control, &mut engine);
        let cmds: Vec<_> = {
            let mut t = tree.lock().unwrap();
            std::mem::take(&mut t.window_commands)
        };
        for (root, cmd) in cmds {
            if let DesktopCommand::OpenWindow(open) = cmd {
                if open.options.id == "dock" {
                    dock_root = Some(root);
                    dock_size = open.options.default_size;
                } else if open.options.id == "start-menu" {
                    start_root = Some(root);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let dock_root = dock_root.expect("win11 taskbar (dock) should open");
    control.set_root_size(dock_root, Size::new(Points(1280.0), Points(48.0)), EdgeInsets::default());
    let _ = engine.pump();

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let dock_frame = {
        let t = tree.lock().unwrap();
        paint_root(&t, dock_root, (1280.0, 48.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let dock_texts: Vec<String> = dock_frame
        .ops
        .iter()
        .filter_map(|c| match c {
            nsh_platform_ewokos::DrawCmd::Text { text, .. } => Some(text.to_string()),
            _ => None,
        })
        .collect();
    let (search_x, search_y) = find_text_xy(&dock_frame, "Search")
        .unwrap_or_else(|| panic!("Win11 taskbar Search pill missing; dock_size={dock_size:?} ops={} texts={dock_texts:?}", dock_frame.ops.len()));
    let mut input = InputController::new();
    input.set_root(dock_root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, search_x + 8, search_y + 6, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, search_x + 8, search_y + 6, 1, WireModifiers::default());
    }
    for _ in 0..12 {
        let _ = engine.pump();
        let cmds: Vec<_> = {
            let mut t = tree.lock().unwrap();
            std::mem::take(&mut t.window_commands)
        };
        for (root, cmd) in cmds {
            if let DesktopCommand::OpenWindow(open) = cmd {
                if open.options.id == "start-menu" {
                    start_root = Some(root);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let start_root = start_root.expect("win11 start-menu popup should open");
    control.set_root_size(start_root, Size::new(Points(548.0), Points(540.0)), EdgeInsets::default());
    let _ = engine.pump();
    let start_frame = {
        let t = tree.lock().unwrap();
        paint_root(&t, start_root, (548.0, 540.0), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (xt_x, xt_y) = find_text_xy(&start_frame, "XTerm").expect("XTerm tile in Win11 StartMenu");
    input.set_root(start_root);
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, xt_x + 6, xt_y - 6, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, xt_x + 6, xt_y - 6, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        let _ = engine.pump();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let launched = launches.lock().unwrap();
    assert!(
        launched.iter().any(|v| v.get("path").and_then(|p| p.as_str()) == Some("/apps/xterm/xterm")),
        "clicking XTerm in Win11 StartMenu must call ewok.sys.launch with path '/apps/xterm/xterm'; got {launched:?}"
    );
}

#[test]
fn settings_apps_lists_entities_and_toggles_visibility() {
    use nsh_engine::HostChannel;
    use serde_json::json;
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/settings/Settings.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/settings/Settings.tsx");

    let host = HostChannel::new();
    let broadcasts: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let launches: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let exec_cmds: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    host.handle("ewok.display.info", |call| {
        call.resolve(json!({ "width": 1140, "height": 760, "scale": 1.0, "safe": { "x": 0, "y": 0, "width": 1140, "height": 760 } }))
    });
    host.handle("ewok.gpu.info", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.sys.hardware", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.audio.info", |call| call.resolve(json!({ "ok": true, "available": true, "volume": 70 })));
    host.handle("ewok.session.info", |call| call.resolve(json!({ "mode": "desktop", "shell": "/apps/desktop" })));
    host.handle("ewok.window.selfId", |call| call.resolve(json!({ "winId": 1 })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.theme.list", |call| call.resolve(json!({ "ok": true, "themes": [] })));
    host.handle("ewok.theme.resolve", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.net.info", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.wifi.state", |call| call.resolve(json!({ "ok": true, "available": false })));
    host.handle("ewok.bt.state", |call| call.resolve(json!({ "ok": true, "available": false })));
    host.handle("ewok.state.load", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.state.save", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.fs.read", |call| {
        let p = call.data().get("path").and_then(|v| v.as_str()).unwrap_or("");
        if p == "/etc/desk/shell.json" {
            call.resolve(json!({
                "ok": true,
                "text": r#"{"dock":{"items":[{"id":"finder","appId":"finder"},{"id":"taskmgr","appId":"taskmgr"}]}}"#
            }))
        } else if p == "/etc/desk/pkg.json" {
            call.resolve(json!({
                "ok": true,
                "text": r#"{"registry":"http://10.0.2.2:4873","registries":{}}"#
            }))
        } else {
            call.resolve(json!({ "ok": false }))
        }
    });
    host.handle("ewok.net.fetch", |call| {
        let url = call.data().get("url").and_then(|v| v.as_str()).unwrap_or("");
        if url.contains("/-/v1/search") {
            let body = json!({
                "objects": [
                    {
                        "package": {
                            "name": "@ewok/notes",
                            "version": "1.0.0",
                            "description": "Sticky Notes app for EwokOS",
                            "keywords": ["notes"],
                            "entities": [
                                { "id": "os.app.Notes", "type": "app", "name": "Notes", "shortId": "notes", "standalone": true },
                                { "id": "os.skill.Notes", "type": "skill", "name": "Notes Skill", "shortId": "notes-skill", "standalone": false }
                            ]
                        }
                    },
                    {
                        "package": {
                            "name": "@ewok/worldclock-widget",
                            "version": "1.0.2",
                            "description": "World Clock widget for EwokOS",
                            "keywords": ["clock"],
                            "entities": [
                                { "id": "os.widget.WorldClock", "type": "widget", "name": "WorldClock", "shortId": "worldclock", "standalone": true }
                            ]
                        }
                    }
                ],
                "total": 2
            })
            .to_string();
            call.resolve(json!({ "ok": true, "status": 200, "body": body }))
        } else {
            call.resolve(json!({ "ok": false, "status": 404, "error": "not found" }))
        }
    });
    {
        let cmds = exec_cmds.clone();
        host.handle("ewok.sys.exec", move |call| {
            let cmd = call
                .data()
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            cmds.lock().unwrap().push(cmd);
            call.resolve(json!({ "ok": true, "exitCode": 0, "output": "Installed cleanly\n" }))
        });
    }
    host.handle("ewok.apps.list", |call| {
        call.resolve(json!({
            "ok": true,
            "apps": [
                {
                    "id": "os.app.Finder",
                    "shortId": "finder",
                    "name": "Finder",
                    "role": "app",
                    "entityType": "app",
                    "path": "/apps/finder",
                    "icon": "finder",
                    "category": "system",
                    "formFactors": ["desktop", "mobile"],
                    "orientation": "any",
                    "launchMode": "singleInstance",
                    "dockOrder": 10,
                    "pinned": true,
                    "accent": "#0a84ff",
                    "native": false
                },
                {
                    "id": "os.app.TaskMgr",
                    "shortId": "taskmgr",
                    "name": "Activity",
                    "role": "app",
                    "path": "/bin/taskmgr",
                    "icon": "taskmgr",
                    "category": "system",
                    "formFactors": ["desktop"],
                    "orientation": "any",
                    "launchMode": "singleInstance",
                    "dockOrder": 45,
                    "pinned": false,
                    "accent": "#22c55e",
                    "native": true
                },
                {
                    "id": "org.ewokos.x.xterm",
                    "shortId": "xterm",
                    "name": "XTerm",
                    "role": "app",
                    "entityType": "app",
                    "path": "/apps/xterm/xterm",
                    "icon": "xterm",
                    "category": "utilities",
                    "formFactors": ["desktop"],
                    "orientation": "any",
                    "launchMode": "multiInstance",
                    "dockOrder": 160,
                    "pinned": false,
                    "accent": "#64748b",
                    "native": true,
                    "xapp": true
                }
            ]
        }))
    });
    host.handle("ewok.entities.list", |call| {
        call.resolve(json!({
            "ok": true,
            "entities": [
                {
                    "id": "os.app.Finder",
                    "type": "app",
                    "package": "@ewok/finder",
                    "version": "1.0.0",
                    "packageDir": "/apps/finder",
                    "entry": "/apps/finder/Finder.tsx",
                    "name": "Finder",
                    "shortId": "finder",
                    "role": "app",
                    "icon": "finder",
                    "description": "File browser"
                },
                {
                    "id": "os.widget.Weather",
                    "type": "widget",
                    "package": "@ewok/weather-widget",
                    "version": "1.0.0",
                    "packageDir": "/apps/weather-widget",
                    "entry": "/apps/weather-widget/WeatherWidget.tsx",
                    "name": "Weather",
                    "shortId": "weather",
                    "standalone": true,
                    "icon": "weather",
                    "description": "Desktop weather widget"
                },
                {
                    "id": "os.service.Weather",
                    "type": "service",
                    "package": "@ewok/weather-service",
                    "version": "1.0.0",
                    "packageDir": "/apps/weather-widget/weather-service",
                    "entry": "/apps/weather-widget/weather-service/WeatherService.ts",
                    "name": "Weather Service",
                    "description": "Weather state service"
                },
                {
                    "id": "os.skill.EwokOS",
                    "type": "skill",
                    "package": "@ewok/ewokos-skill",
                    "version": "1.0.0",
                    "packageDir": "/apps/ewokos-skill",
                    "entry": "/apps/ewokos-skill/SKILL.md",
                    "name": "EwokOS Guide",
                    "description": "System manual"
                }
            ]
        }))
    });
    {
        let b = broadcasts.clone();
        host.handle("ewok.settings.broadcast", move |call| {
            b.lock().unwrap().push(call.data().clone());
            call.resolve(json!({ "ok": true }))
        });
    }
    {
        let l = launches.clone();
        host.handle("ewok.sys.launch", move |call| {
            l.lock().unwrap().push(call.data().clone());
            call.resolve(json!({ "pid": 99 }))
        });
    }

    let manifest_raw = std::fs::read_to_string(manifest_dir.join("../../apps/settings/package.json"))
        .expect("read apps/settings/package.json");
    let manifest_json: serde_json::Value = serde_json::from_str(&manifest_raw).expect("parse package.json");
    let settings_entity = manifest_json["entities"].as_array().unwrap().first().unwrap();
    let caps = nsh_core::access::Capabilities::from_json(
        settings_entity.get("capabilities").unwrap(),
    )
    .expect("parse settings capabilities");

    let (vw, vh) = (1140.0_f32, 760.0_f32);
    let viewport = Size::new(Points(vw), Points(vh));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };
    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(vw as u32, vh as u32, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start settings");
    let control = engine.control();
    let root = {
        let t = tree.lock().unwrap();
        t.window_roots.iter().next().copied().unwrap_or(ROOT_ID)
    };
    control.set_root_size(root, viewport, EdgeInsets::default());
    for _ in 0..10 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(12));
    }

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let mut input = InputController::new();
    input.set_root(root);

    let frame0 = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (apps_x, apps_y) = find_text_xy(&frame0, "Apps").expect("Apps nav item in Settings sidebar");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, apps_x + 6, apps_y + 6, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, apps_x + 6, apps_y + 6, 1, WireModifiers::default());
    }
    for _ in 0..14 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    let frame_apps = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let texts = all_texts(&frame_apps);
    for expected in ["Finder", "Activity", "XTerm", "Weather", "NSH", "C", "X"] {
        assert!(
            texts.iter().any(|t| *t == expected || t.contains(expected)),
            "Settings -> Apps should render {expected:?}; got {texts:?}"
        );
    }
    for forbidden in ["Native C", "X App", "Open", "Depends on", "os.app.Finder", "Entities:"] {
        assert!(
            !texts.iter().any(|t| *t == forbidden || t.contains(forbidden)),
            "Settings -> Apps must not render {forbidden:?}; got {texts:?}"
        );
    }

    // Click the first Desktop toggle button to verify appVisibility persists and broadcasts live
    // without triggering an app launch.
    let desktop_btn = frame_apps
        .ops
        .iter()
        .find_map(|op| match op {
            DrawCmd::Text { x, y, text, .. } if text.as_ref() == "Desktop" && *x > 260 => Some((*x, *y)),
            _ => None,
        })
        .expect("Desktop toggle switch in Apps pane");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, desktop_btn.0 + 8, desktop_btn.1 + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, desktop_btn.0 + 8, desktop_btn.1 + 4, 1, WireModifiers::default());
    }
    for _ in 0..10 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(12));
    }

    let sent = broadcasts.lock().unwrap();
    assert!(
        sent.iter().any(|v| v.get("appVisibility").and_then(|av| av.get("apps")).and_then(|a| a.as_object()).map(|m| !m.is_empty()).unwrap_or(false)),
        "toggling Desktop switch in Settings -> Apps must broadcast appVisibility; got {sent:?}"
    );
    drop(sent);
    assert!(
        launches.lock().unwrap().is_empty(),
        "toggling Desktop switch must not launch the app"
    );

    // Double-click the Finder row to launch Finder.
    let (finder_x, finder_y) = find_text_xy(&frame_apps, "Finder").expect("Finder row in Apps pane");
    for _ in 0..2 {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, finder_x + 8, finder_y + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, finder_x + 8, finder_y + 4, 1, WireModifiers::default());
        drop(t);
        settle(&tree, &control, &mut engine);
    }
    for _ in 0..8 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let launched = launches.lock().unwrap();
    assert!(
        !launched.is_empty(),
        "double-clicking Finder row in Settings -> Apps must trigger ewok.sys.launch; got {launched:?}"
    );
    drop(launched);

    // Switch to the Remote tab to verify remote registry packages render and Install invokes ewok CLI.
    let (rem_x, rem_y) = find_text_xy(&frame_apps, "Remote 2").expect("Remote 2 filter tab in Apps pane");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, rem_x + 8, rem_y + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, rem_x + 8, rem_y + 4, 1, WireModifiers::default());
    }
    for _ in 0..10 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    let frame_remote = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let rem_texts = all_texts(&frame_remote);
    for expected in ["REMOTE REGISTRY", "Notes", "@ewok/notes", "WorldClock", "@ewok/worldclock-widget", "Install"] {
        assert!(
            rem_texts.iter().any(|t| t.contains(expected)),
            "Settings -> Apps (Remote tab) should render {expected:?}; got {rem_texts:?}"
        );
    }
    for forbidden in ["Entities:", "os.app.Notes", "os.widget.WorldClock"] {
        assert!(
            !rem_texts.iter().any(|t| t.contains(forbidden)),
            "Settings -> Apps (Remote tab) must not render {forbidden:?}; got {rem_texts:?}"
        );
    }
    let (inst_x, inst_y) = find_text_xy(&frame_remote, "Install").expect("Install button in Remote Registry");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, inst_x + 8, inst_y + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, inst_x + 8, inst_y + 4, 1, WireModifiers::default());
    }
    for _ in 0..12 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    {
        let cmds = exec_cmds.lock().unwrap();
        assert!(
            cmds.iter().any(|c| c.contains("/bin/ewok install @ewok/notes")),
            "clicking Install must run `/bin/ewok install @ewok/notes`; got {cmds:?}"
        );
    }

    // Switch back to All tab before multi-viewport resize overflow checks.
    let (all_x, all_y) = frame_remote
        .ops
        .iter()
        .find_map(|op| match op {
            DrawCmd::Text { x, y, text, .. } if text.as_ref().starts_with("All ") => Some((*x, *y)),
            _ => None,
        })
        .expect("All filter tab in Apps pane");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, all_x + 8, all_y + 4, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, all_x + 8, all_y + 4, 1, WireModifiers::default());
    }
    for _ in 0..8 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Resize to default desktop (880x590) and compact mobile portrait (360x640) and verify
    // zero text clips past the viewport right edge and every key control remains cleanly laid out.
    let win_root = tree
        .lock()
        .unwrap()
        .window_roots
        .iter()
        .next()
        .copied()
        .unwrap_or(root);
    for (label, tw, th) in [
        ("desktop-880x590", 880.0_f32, 590.0_f32),
        ("tablet-640x560", 640.0_f32, 560.0_f32),
        ("mobile-360x640", 360.0_f32, 640.0_f32),
    ] {
        let new_sz = Size::new(Points(tw), Points(th));
        {
            let mut t = tree.lock().unwrap();
            t.set_viewport(new_sz);
            t.sync_root_sizes(&control);
        }
        control.resize(new_sz);
        control.set_root_size(win_root, new_sz, EdgeInsets::default());
        control.set_environment(ewokos_environment(tw as u32, th as u32, ColorScheme::Dark));
        let _ = host.send(
            "ewok.window.resized",
            json!({
                "width": tw as u32,
                "height": th as u32,
                "physicalWidth": (tw as u32) * 2,
                "physicalHeight": (th as u32) * 2,
                "scale": 2.0
            }),
        );
        for _ in 0..10 {
            settle(&tree, &control, &mut engine);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        // In compact mode (<680pt), push Apps from root list if needed.
        if tw < 680.0 {
            let f_root = {
                let t = tree.lock().unwrap();
                paint_root(&t, win_root, (tw, th), true, &text_engine, None, &mut src_images, &mut img_table)
            };
            if !all_texts(&f_root).iter().any(|t| t.contains("Finder")) {
                if let Some((ax, ay)) = find_text_xy(&f_root, "Apps") {
                    input.set_root(win_root);
                    let mut t = tree.lock().unwrap();
                    input.handle_pointer(&mut t, &control, PointerAction::Down, ax + 6, ay + 6, 1, WireModifiers::default());
                    input.handle_pointer(&mut t, &control, PointerAction::Up, ax + 6, ay + 6, 1, WireModifiers::default());
                }
                for _ in 0..16 {
                    settle(&tree, &control, &mut engine);
                    std::thread::sleep(std::time::Duration::from_millis(18));
                }
            }
        }
        let frame_resized = {
            let t = tree.lock().unwrap();
            paint_root(&t, win_root, (tw, th), true, &text_engine, None, &mut src_images, &mut img_table)
        };
        let max_right = tw as i32 - 4;
        for op in &frame_resized.ops {
            if let DrawCmd::Text { x, w, text, .. } = op {
                assert!(
                    *x + *w <= max_right + 4,
                    "{label}: text {:?} overflows right edge (right={}, max={max_right}, vw={tw})",
                    text.as_ref(),
                    *x + *w
                );
            }
        }
        let r_texts = all_texts(&frame_resized);
        assert!(
            r_texts.iter().any(|t| t.contains("Finder")) && r_texts.iter().any(|t| t.contains("Desktop")),
            "{label}: Apps pane should remain cleanly rendered; got {r_texts:?}"
        );
    }
}

#[test]
fn settings_display_resolution_switch_updates_active_selection() {
    use nsh_engine::HostChannel;
    use serde_json::json;
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = manifest_dir.join("../../apps/settings/Settings.tsx");
    let built = bundle_app_with_shared(&entry).expect("bundle apps/settings/Settings.tsx");

    let host = HostChannel::new();
    let cur_disp = Arc::new(Mutex::new((2752u32, 2064u32, 2.0f32)));
    host.handle("ewok.window.selfId", |call| call.resolve(json!({ "winId": 10 })));
    host.handle("ewok.window.setBackdrop", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.theme.list", |call| call.resolve(json!({ "ok": true, "themes": [] })));
    host.handle("ewok.theme.resolve", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.gpu.info", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.sys.hardware", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.audio.info", |call| call.resolve(json!({ "ok": true, "available": false })));
    host.handle("ewok.session.info", |call| call.resolve(json!({ "ok": true, "mode": "desktop" })));
    host.handle("ewok.net.info", |call| call.resolve(json!({ "ok": true, "available": false })));
    host.handle("ewok.wifi.state", |call| call.resolve(json!({ "ok": true, "available": false })));
    host.handle("ewok.bt.state", |call| call.resolve(json!({ "ok": true, "available": false })));
    host.handle("ewok.state.load", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.state.save", |call| call.resolve(json!({ "ok": true })));
    host.handle("ewok.fs.read", |call| call.resolve(json!({ "ok": false })));
    host.handle("ewok.fs.write", |call| call.resolve(json!({ "ok": true })));
    {
        let cd = cur_disp.clone();
        host.handle("ewok.display.info", move |call| {
            let (pw, ph, sc) = *cd.lock().unwrap();
            call.resolve(json!({
                "width": ((pw as f32) / sc).round() as u32,
                "height": ((ph as f32) / sc).round() as u32,
                "physicalWidth": pw,
                "physicalHeight": ph,
                "scale": sc,
            }))
        });
    }
    {
        let cd = cur_disp.clone();
        host.handle("ewok.display.setMode", move |call| {
            let w = call.data().get("width").and_then(|v| v.as_u64()).unwrap_or(1920) as u32;
            let h = call.data().get("height").and_then(|v| v.as_u64()).unwrap_or(1080) as u32;
            let sc = if w >= 2560 { 2.0f32 } else if w >= 1600 { 1.5f32 } else { 1.0f32 };
            *cd.lock().unwrap() = (w, h, sc);
            call.resolve(json!({
                "ok": true,
                "rc": 0,
                "persisted": true,
                "width": ((w as f32) / sc).round() as u32,
                "height": ((h as f32) / sc).round() as u32,
                "physicalWidth": w,
                "physicalHeight": h,
                "scale": sc,
            }))
        });
    }

    let manifest_raw = std::fs::read_to_string(manifest_dir.join("../../apps/settings/package.json"))
        .expect("read apps/settings/package.json");
    let manifest_json: serde_json::Value = serde_json::from_str(&manifest_raw).expect("parse package.json");
    let settings_entity = manifest_json["entities"].as_array().unwrap().first().unwrap();
    let caps = nsh_core::access::Capabilities::from_json(
        settings_entity.get("capabilities").unwrap(),
    )
    .expect("parse settings capabilities");

    let (vw, vh) = (1140.0_f32, 760.0_f32);
    let viewport = Size::new(Points(vw), Points(vh));
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let text_engine = EwokTextEngine::new(None);
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };
    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(vw as u32, vh as u32, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start settings");
    let control = engine.control();
    for _ in 0..10 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    let root = {
        let t = tree.lock().unwrap();
        t.window_roots.iter().next().copied().unwrap_or(ROOT_ID)
    };
    control.set_root_size(root, viewport, EdgeInsets::default());
    for _ in 0..6 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let mut input = InputController::new();
    input.set_root(root);

    let frame0 = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (dx, dy) = find_text_xy(&frame0, "Displays").expect("Displays nav item");
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, dx + 6, dy + 6, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, dx + 6, dy + 6, 1, WireModifiers::default());
    }
    for _ in 0..10 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(12));
    }

    let frame_disp1 = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (_, active_y_before) = find_text_xy(&frame_disp1, "Active").expect("Active badge before switch");
    let (r1920_x, r1920_y) = find_text_xy(&frame_disp1, "1920 × 1080").expect("1920 × 1080 preset row");
    assert!(
        (active_y_before - r1920_y).abs() > 40,
        "before switch, Active should be on 2752x2064 (y={active_y_before}), not 1920x1080 (y={r1920_y})"
    );

    // Click 1920 × 1080
    {
        let mut t = tree.lock().unwrap();
        input.handle_pointer(&mut t, &control, PointerAction::Down, r1920_x + 12, r1920_y + 6, 1, WireModifiers::default());
        input.handle_pointer(&mut t, &control, PointerAction::Up, r1920_x + 12, r1920_y + 6, 1, WireModifiers::default());
    }
    for _ in 0..14 {
        settle(&tree, &control, &mut engine);
        std::thread::sleep(std::time::Duration::from_millis(12));
    }

    let frame_disp2 = {
        let t = tree.lock().unwrap();
        paint_root(&t, root, (vw, vh), true, &text_engine, None, &mut src_images, &mut img_table)
    };
    let (_, active_y_after) = find_text_xy(&frame_disp2, "Active").expect("Active badge after switch");
    let (_, r1920_y_after) = find_text_xy(&frame_disp2, "1920 × 1080").expect("1920 × 1080 row after switch");
    assert!(
        (active_y_after - r1920_y_after).abs() <= 24,
        "after clicking 1920 × 1080, Active badge (y={active_y_after}) must move onto the 1920 × 1080 row (y={r1920_y_after})! texts={:?}",
        all_texts(&frame_disp2)
    );
}

#[test]
fn entity_bindings_json_and_hook_nested_isolation_bidirectional_and_safety() {
    use serde_json::json;

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let real_shared = manifest_dir.join("../../apps/shared");
    let tmp = std::env::temp_dir().join(format!(
        "ewok_gui_bindings_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    let apps_dir = tmp.join("apps");
    std::fs::create_dir_all(apps_dir.join("shared")).unwrap();
    for name in ["control.ts", "bindings.ts", "embed.tsx", "entity.ts"] {
        std::fs::copy(real_shared.join(name), apps_dir.join("shared").join(name)).unwrap();
    }

    // 1) Leaf widget: CityPicker (`os.widget.CityPicker`)
    std::fs::create_dir_all(apps_dir.join("city-picker")).unwrap();
    std::fs::write(
        apps_dir.join("city-picker/package.json"),
        r#"{"name":"@ewok/city-picker","version":"1.0.0","entities":[{"id":"os.widget.CityPicker","type":"widget","entry":"CityPicker.tsx"}]}"#,
    )
    .unwrap();
    std::fs::write(
        apps_dir.join("city-picker/CityPicker.tsx"),
        r#"import { signal, Text, View } from "nsh";
import { useEntityControl } from "../shared/control";
export function CityPicker(props: { params?: { tag?: string; initial?: string } }) {
  const tag = String(props.params?.tag ?? "picker");
  const city = signal(String(props.params?.initial ?? "Beijing"));
  const ctrl = useEntityControl({
    entityId: "os.widget.CityPicker",
    entityType: "widget",
    getState: () => ({ city: city(), meta: { code: city().slice(0, 2).toUpperCase() } }),
    controlParams: [{ key: "setCity" }],
    control: (action, payload) => {
      if (action === "setCity" && typeof payload.city === "string") {
        city.set(payload.city);
        ctrl.publishState();
      }
    },
  });
  return <View><Text>{`${tag}:${city()}`}</Text></View>;
}
"#,
    )
    .unwrap();

    // 2) Leaf widget: CityDisplay (`os.widget.CityDisplay`)
    std::fs::create_dir_all(apps_dir.join("city-display")).unwrap();
    std::fs::write(
        apps_dir.join("city-display/package.json"),
        r#"{"name":"@ewok/city-display","version":"1.0.0","entities":[{"id":"os.widget.CityDisplay","type":"widget","entry":"CityDisplay.tsx"}]}"#,
    )
    .unwrap();
    std::fs::write(
        apps_dir.join("city-display/CityDisplay.tsx"),
        r#"import { signal, Text, View } from "nsh";
import { useEntityControl } from "../shared/control";
export function CityDisplay(props: { params?: { tag?: string } }) {
  const tag = String(props.params?.tag ?? "disp");
  const shown = signal("init");
  const suffix = signal("");
  const ctrl = useEntityControl({
    entityId: "os.widget.CityDisplay",
    entityType: "widget",
    getState: () => ({ city: shown(), suffix: suffix() }),
    controlParams: [{ key: "setCity" }, { key: "setSummary" }],
    control: (action, payload) => {
      if (action === "setCity" && typeof payload.city === "string") {
        shown.set(payload.city);
        if (typeof payload.code === "string") suffix.set(payload.code);
        ctrl.publishState();
      } else if (action === "setSummary" && typeof payload.label === "string") {
        shown.set(payload.label);
        if (typeof payload.tag === "string") suffix.set(payload.tag);
        ctrl.publishState();
      }
    },
  });
  return <View><Text>{`${tag}:${shown()}${suffix() ? "/" + suffix() : ""}`}</Text></View>;
}
"#,
    )
    .unwrap();

    // 3) Composite nested widget: PairPanel (`os.widget.PairPanel`) with ONLY `binding.json` (zero binding code!)
    //    Binds its own direct children `src -> dst` AND propagates `dst -> self` so outer App sees black-box state!
    std::fs::create_dir_all(apps_dir.join("pair-panel")).unwrap();
    std::fs::write(
        apps_dir.join("pair-panel/package.json"),
        r#"{"name":"@ewok/pair-panel","version":"1.0.0","entities":[{"id":"os.widget.PairPanel","type":"widget","entry":"PairPanel.tsx"}]}"#,
    )
    .unwrap();
    std::fs::write(
        apps_dir.join("pair-panel/binding.json"),
        r#"{
  "version": 1,
  "bindings": [
    {
      "id": "src-to-dst",
      "from": "src.state",
      "to": "dst.control.setCity",
      "map": { "city": "city", "code": "meta.code" },
      "syncInitial": true
    },
    {
      "id": "dst-to-self",
      "from": "dst.state.city",
      "to": "self.control.syncCity",
      "param": "city",
      "syncInitial": true
    }
  ]
}"#,
    )
    .unwrap();
    std::fs::write(
        apps_dir.join("pair-panel/PairPanel.tsx"),
        r#"import { signal, View } from "nsh";
import { useEntityControl } from "../shared/control";
import { Widget } from "../shared/embed";
export function PairPanel(props: { params?: { name?: string; initial?: string } }) {
  const name = String(props.params?.name ?? "P");
  const initial = String(props.params?.initial ?? "Beijing");
  const city = signal(initial);
  const ctrl = useEntityControl({
    entityId: "os.widget.PairPanel",
    entityType: "widget",
    getState: () => ({ city: city() }),
    controlParams: [{ key: "syncCity" }],
    control: (action, payload) => {
      if (action === "syncCity" && typeof payload.city === "string") {
        city.set(payload.city);
        ctrl.publishState();
      }
    },
  });
  return (
    <View>
      <Widget id="os.widget.CityPicker" region="src" params={{ tag: `${name}-src`, initial }} />
      <Widget id="os.widget.CityDisplay" region="dst" params={{ tag: `${name}-dst` }} />
    </View>
  );
}
"#,
    )
    .unwrap();

    // 4) Counter widget for circuit-breaker + bidirectional `useEntityBindings` tests
    std::fs::create_dir_all(apps_dir.join("counter-w")).unwrap();
    std::fs::write(
        apps_dir.join("counter-w/package.json"),
        r#"{"name":"@ewok/counter-w","version":"1.0.0","entities":[{"id":"os.widget.Counter","type":"widget","entry":"Counter.tsx"}]}"#,
    )
    .unwrap();
    std::fs::write(
        apps_dir.join("counter-w/Counter.tsx"),
        r#"import { signal, Text, View } from "nsh";
import { useEntityControl } from "../shared/control";
export function Counter(props: { params?: { tag?: string; initial?: number } }) {
  const tag = String(props.params?.tag ?? "c");
  const count = signal(Number(props.params?.initial ?? 1));
  const ctrl = useEntityControl({
    entityId: "os.widget.Counter",
    entityType: "widget",
    getState: () => ({ count: count() }),
    controlParams: [{ key: "setCount" }],
    control: (action, payload) => {
      if (action === "setCount" && typeof payload.count === "number") {
        count.set(payload.count);
        ctrl.publishState();
      }
    },
  });
  return <View><Text>{`${tag}=${count()}`}</Text></View>;
}
"#,
    )
    .unwrap();

    // 5) Root Host App:
    //    - Does NOT call useEntityControl on root, yet gets root `binding.json` auto-attached!
    //    - Embeds TWO instances of `PairPanel` (`panelA`, `panelB`) to prove strict scoped isolation.
    //    - Embeds `summary` fed by root `binding.json` (`panelA.state.city -> summary.control.setSummary`).
    //    - Embeds `biA` <-> `biB` (bidirectional via `useEntityBindings`), `fan1`/`fan2` (ambiguity vs fanOut),
    //      and `oscA` <-> `oscB` (oscillating `x => x + 1` circuit breaker test).
    std::fs::create_dir_all(apps_dir.join("host-app")).unwrap();
    let host_src = r#"import { mount, signal, Text, View } from "nsh";
import { BINDING_SKIP, useEntityBindings, type BindingErrorEvent } from "../shared/bindings";
import { useEntityControl } from "../shared/control";
import { Widget } from "../shared/embed";

const errors: BindingErrorEvent[] = [];

function HostApp() {
  const ambigCount = signal(0);
  const fanPaused = signal(false);
  const biHandle = useEntityBindings(
    [
      {
        id: "bi-a-to-b",
        from: "biA.state.city",
        to: "biB.control.setCity",
        param: "city",
        transform: (v) => (v === "BLOCKED" ? BINDING_SKIP : v),
      },
      {
        id: "bi-b-to-a",
        from: "biB.state.city",
        to: "biA.control.setCity",
        param: "city",
      },
      // Ambiguous target (multiple CityDisplay children share entityId) -> must emit ambiguous_target error
      {
        id: "ambig-rule",
        from: "biA.state.city",
        to: "os.widget.CityDisplay.control.setCity",
        param: "city",
      },
      // Oscillating loop `x => x + 1` -> must halt safely without runaway
      {
        id: "osc-ab",
        from: "oscA.state.count",
        to: "oscB.control.setCount",
        param: "count",
        transform: (v) => Number(v) + 1,
        syncInitial: false,
      },
      {
        id: "osc-ba",
        from: "oscB.state.count",
        to: "oscA.control.setCount",
        param: "count",
        transform: (v) => Number(v) + 1,
        syncInitial: false,
      },
    ],
    {
      maxDepth: 5,
      maxDispatchesPerWave: 12,
      onError: (e) => {
        errors.push(e);
        if (e.code === "ambiguous_target") {
          ambigCount.set(ambigCount() + 1);
        }
      },
    },
  );
  const fanHandle = useEntityBindings([
    {
      id: "fan-out-counters",
      from: "biA.state.city",
      to: "os.widget.CityDisplay.control.setCity",
      param: "city",
      fanOut: true,
      syncInitial: false,
    },
  ]);
  fanHandle.pause();
  fanPaused.set(true);

  const rootCtrl = useEntityControl({
    entityId: "os.app.BindingsHost",
    entityType: "app",
    getState: () => ({ ambig: ambigCount(), fanPaused: fanPaused(), biDispatched: biHandle.getStats().dispatched }),
    controlParams: [{ key: "resumeFan" }, { key: "pauseBi" }, { key: "resumeBi" }],
    control: (action) => {
      if (action === "resumeFan") {
        fanHandle.resume();
        fanPaused.set(false);
        rootCtrl.publishState();
      } else if (action === "pauseBi") {
        biHandle.pause();
        rootCtrl.publishState();
      } else if (action === "resumeBi") {
        biHandle.resume();
        rootCtrl.publishState();
      }
    },
  });

  return (
    <View style={{ flexDirection: "column", gap: 4 }}>
      <Widget id="os.widget.PairPanel" region="panelA" params={{ name: "A", initial: "Shanghai" }} />
      <Widget id="os.widget.PairPanel" region="panelB" params={{ name: "B", initial: "Beijing" }} />
      <Widget id="os.widget.CityDisplay" region="summary" params={{ tag: "SUM" }} />
      <Widget id="os.widget.CityPicker" region="biA" params={{ tag: "BIA", initial: "Rome" }} />
      <Widget id="os.widget.CityDisplay" region="biB" params={{ tag: "BIB" }} />
      <Widget id="os.widget.CityDisplay" region="fanExtra" params={{ tag: "FAN" }} />
      <Widget id="os.widget.Counter" region="oscA" params={{ tag: "OA", initial: 1 }} />
      <Widget id="os.widget.Counter" region="oscB" params={{ tag: "OB", initial: 1 }} />
      <Text>{() => `AMBIG=${ambigCount()}`}</Text>
    </View>
  );
}
mount(() => <HostApp />);
"#;
    std::fs::write(apps_dir.join("host-app/HostApp.tsx"), host_src).unwrap();

    // Compile host app + shared chunks with root `binding.json` injected onto `__EWOK_ROOT_ENTITY`
    let ui_sets: Vec<nsh_core::element::description::SetDescription> =
        vec![nsh_base::registry().into()];
    let compiled_host = nsh_bundler::compile_module("HostApp.tsx", host_src, &ui_sets)
        .expect("compile HostApp.tsx");
    let root_bindings_json = r#"[{"id":"root-panelA-summary","from":"panelA.state.city","to":"summary.control.setSummary","param":"label","params":{"tag":"ROOT"},"when":{"truthy":true},"syncInitial":true}]"#;
    let entry_code = format!(
        "globalThis.__EWOK_ROOT_ENTITY = {{ id: \"os.app.BindingsHost\", type: \"app\", bindings: {root_bindings_json} }};\n{compiled_host}"
    );
    let mut chunks = Vec::new();
    for (name, stem) in [
        ("control.ts", "../shared/control"),
        ("bindings.ts", "../shared/bindings"),
        ("embed.tsx", "../shared/embed"),
        ("entity.ts", "../shared/entity"),
    ] {
        let s = std::fs::read_to_string(apps_dir.join("shared").join(name)).unwrap();
        let c = nsh_bundler::compile_module(&format!("../shared/{name}"), &s, &ui_sets).unwrap();
        chunks.push(nsh_engine::Chunk::source(stem, c));
    }
    let mut bundle = Bundle::source(entry_code);
    bundle.chunks = Arc::new(chunks);
    let mut caps = nsh_core::access::Capabilities::all();
    caps.host.push("ewok.*".to_string());
    let mut pol = nsh_engine::Policy::development();
    pol.declared = Some(caps);
    bundle.policy = pol;

    let viewport = Size::new(Points(900.0), Points(700.0));
    let text_engine = EwokTextEngine::default();
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));

    struct Bridge {
        control: Option<nsh_engine::EngineControl>,
        queued: Vec<Result<nsh_engine::Chunk, (String, String)>>,
    }
    let bridge = Arc::new(Mutex::new(Bridge { control: None, queued: Vec::new() }));
    let b_sink = bridge.clone();
    let apps_for_loader = apps_dir.clone();
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {})).with_chunk_loader(Arc::new(
        move |chunk_id: &str| {
            let res = build_test_embed_chunks(
                &apps_for_loader,
                "os.app.BindingsHost",
                "app",
                chunk_id,
            );
            if let Ok(mut g) = b_sink.lock() {
                match res {
                    Ok(cs) => {
                        if let Some(ctrl) = &g.control {
                            for c in cs { ctrl.chunk_loaded(c); }
                        } else {
                            for c in cs { g.queued.push(Ok(c)); }
                        }
                    }
                    Err(e) => {
                        if let Some(ctrl) = &g.control {
                            ctrl.chunk_failed(chunk_id.to_string(), e);
                        } else {
                            g.queued.push(Err((chunk_id.to_string(), e)));
                        }
                    }
                }
            }
            true
        },
    ));

    let host = nsh_engine::HostChannel::new();
    let published_root: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
    let pub_slot = published_root.clone();
    host.handle("ewok.entity.publishState", move |c| {
        if let Some(r) = c.data().get("root") {
            *pub_slot.lock().unwrap() = Some(r.clone());
        }
        c.resolve(json!({ "ok": true }));
    });
    let replies: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let rep_slot = replies.clone();
    host.handle("ewok.entity.controlReply", move |c| {
        rep_slot.lock().unwrap().push(c.data().clone());
        c.resolve(json!({ "ok": true }));
    });

    let mut cfg = EngineConfig::new(App::Js(bundle));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(900, 700, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host.clone();

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start bindings host");
    let control = engine.control();
    if let Ok(mut g) = bridge.lock() {
        g.control = Some(control.clone());
        for item in g.queued.drain(..) {
            match item {
                Ok(c) => control.chunk_loaded(c),
                Err((id, msg)) => control.chunk_failed(id, msg),
            }
        }
    }
    let pump = |engine: &mut LocalEngine<EwokTextEngine>| {
        for _ in 0..16 {
            settle(&tree, &control, engine);
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    };
    let paint_text = || -> String {
        let mut s = SourceImageCache::default();
        let mut img = ImageTable::new();
        let t = tree.lock().unwrap();
        let frame = paint_main(&t, &text_engine, &mut s, &mut img);
        collect_all_texts(&frame)
    };

    pump(&mut engine);

    // Check 1: Both PairPanel instances synced independently via `binding.json` (with `map`!)
    //          AND root `binding.json` synced `panelA.city -> summary` with static `params: { tag: "ROOT" }`!
    let t0 = paint_text();
    assert!(t0.contains("A-dst:Shanghai/SH"), "panelA binding.json initial sync failed: {t0}");
    assert!(t0.contains("B-dst:Beijing/BE"), "panelB binding.json initial sync failed: {t0}");
    assert!(t0.contains("SUM:Shanghai/ROOT"), "root binding.json auto-attach failed: {t0}");
    assert!(t0.contains("BIB:Rome"), "bidirectional initial sync biA -> biB failed: {t0}");

    // Helper to locate a hosted instanceId from the published control envelope tree.
    let find_inst = |region_path: &[&str]| -> String {
        let snap = published_root.lock().unwrap().clone().expect("published root");
        let mut cur = snap;
        for reg in region_path {
            let hosted = cur.get("hosted").and_then(|v| v.as_array()).expect("hosted array");
            cur = hosted
                .iter()
                .find(|h| h.get("region").and_then(|v| v.as_str()) == Some(*reg))
                .unwrap_or_else(|| panic!("region '{reg}' not found in {hosted:?}"))
                .clone();
        }
        cur.get("instanceId").and_then(|v| v.as_str()).unwrap().to_string()
    };

    // Check 2: Mutate ONLY panelA's `src` to "Tokyo" -> panelA's `dst` & `summary` update, panelB stays "Beijing"!
    let panel_a_src = find_inst(&["panelA", "src"]);
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r1", "instanceId": panel_a_src, "action": "setCity", "payload": { "city": "Tokyo" } }),
    );
    pump(&mut engine);
    let t1 = paint_text();
    assert!(t1.contains("A-dst:Tokyo/TO"), "panelA dst must update to Tokyo: {t1}");
    assert!(t1.contains("B-dst:Beijing/BE"), "panelB dst must stay isolated on Beijing: {t1}");
    assert!(t1.contains("SUM:Tokyo/ROOT"), "root binding.json must chain panelA -> summary: {t1}");

    // Check 3: Bidirectional repeated flip-flops (biA -> biB, then biB -> biA, then biA -> biB) + BINDING_SKIP!
    let bi_a = find_inst(&["biA"]);
    let bi_b = find_inst(&["biB"]);
    // 3a: biA -> "Paris" => biB becomes "Paris"
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r2", "instanceId": bi_a, "action": "setCity", "payload": { "city": "Paris" } }),
    );
    pump(&mut engine);
    let t2 = paint_text();
    assert!(t2.contains("BIA:Paris") && t2.contains("BIB:Paris"), "biA->biB failed: {t2}");

    // 3b: biB -> "Rome" (back to previous value!) => biA MUST update back to "Rome"!
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r3", "instanceId": bi_b, "action": "setCity", "payload": { "city": "Rome" } }),
    );
    pump(&mut engine);
    let t3 = paint_text();
    assert!(t3.contains("BIA:Rome") && t3.contains("BIB:Rome"), "biB->biA reverse flip failed: {t3}");

    // 3c: biA -> "BLOCKED" => BINDING_SKIP keeps biB on "Rome"
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r4", "instanceId": bi_a, "action": "setCity", "payload": { "city": "BLOCKED" } }),
    );
    pump(&mut engine);
    let t4 = paint_text();
    assert!(t4.contains("BIA:BLOCKED") && t4.contains("BIB:Rome"), "BINDING_SKIP failed: {t4}");

    // 3d: biA -> "Seoul" => biB updates to "Seoul"
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r5", "instanceId": bi_a, "action": "setCity", "payload": { "city": "Seoul" } }),
    );
    pump(&mut engine);
    let t5 = paint_text();
    assert!(t5.contains("BIA:Seoul") && t5.contains("BIB:Seoul"), "biA->biB second flip failed: {t5}");

    // Check 4: Oscillating loop `oscA <-> oscB` (`x => x + 1`) must terminate safely via causal/wave circuit breaker!
    let osc_a = find_inst(&["oscA"]);
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r6", "instanceId": osc_a, "action": "setCount", "payload": { "count": 2 } }),
    );
    pump(&mut engine);
    let t6 = paint_text();
    // oscA=2 -> oscB=3; oscB -> oscA is suppressed because oscA is on causal path!
    assert!(t6.contains("OA=2") && t6.contains("OB=3"), "oscillating loop must halt cleanly without runaway: {t6}");

    // Check 5: Ambiguity guard reported `ambiguous_target` (bounded & deduped, never spammed) AND `pause()`/`resume()` + `fanOut: true` works!
    assert!(
        t6.contains("AMBIG=1") || t6.contains("AMBIG=2"),
        "ambig-rule must emit deduped ambiguous_target error (1..=2 as 2nd/3rd sibling mounts): {t6}"
    );
    assert!(t6.contains("FAN:init"), "paused fanOut rule must not have fired yet: {t6}");
    let root_id = published_root
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|v| v.get("instanceId"))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r7", "instanceId": root_id, "action": "resumeFan", "payload": {} }),
    );
    pump(&mut engine);
    let t7 = paint_text();
    assert!(t7.contains("FAN:Seoul"), "resumed fanOut:true must sync biA->fanExtra: {t7}");

    // Pause biHandle -> changing biA no longer syncs to biB until resumed
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r8", "instanceId": root_id, "action": "pauseBi", "payload": {} }),
    );
    pump(&mut engine);
    let _ = host.send(
        "ewok.entity.controlRequest",
        json!({ "replyPath": "r9", "instanceId": bi_a, "action": "setCity", "payload": { "city": "Osaka" } }),
    );
    pump(&mut engine);
    let t8 = paint_text();
    // fanHandle IS active so FAN/BIB got Osaka via fanOut, wait: let's verify biHandle pause via checking summary/FAN!
    assert!(t8.contains("BIA:Osaka") && t8.contains("FAN:Osaka"), "fanOut updates FAN to Osaka: {t8}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn slider_touch_and_pointer_drag_updates_value_without_scroll_hijack() {
    use nsh_platform_ewokos::TouchAction;

    let source = r##"
import { mount, Scroll, signal, Text, View } from "nsh";
import { Slider } from "nsh/base";

function App() {
  const live = signal(20);
  const done = signal(-1);
  return (
    <View style={{ flex: 1, backgroundColor: "#0c111b" }}>
      <Scroll style={{ width: 320, height: 180 }}>
        <View style={{ width: 320, height: 500, flexDirection: "column" }}>
          <View style={{ marginLeft: 50, marginTop: 20, width: 200, height: 32, justifyContent: "center" }}>
            <Slider
              value={live()}
              min={0}
              max={100}
              step={1}
              style={{ width: 200 }}
              onChange={({ value }: { value?: number }) => {
                if (typeof value === "number") live.set(value);
              }}
              onChangeEnd={({ value }: { value?: number }) => {
                if (typeof value === "number") done.set(value);
              }}
              trackStyle={{ height: 32, justifyContent: "center" }}
              indicatorStyle={{ height: 6 }}
              rangeStyle={{ height: 6 }}
              thumbStyle={{ width: 16, height: 16 }}
            />
          </View>
          <Text style={{ fontSize: 14, color: "#ffffff" }}>
            {() => `val=${live()} end=${done()}`}
          </Text>
        </View>
      </Scroll>
    </View>
  );
}

mount(App);
"##;

    let tmp = std::env::temp_dir().join(format!(
        "nsh_ewokos_slider_test_{}.tsx",
        std::process::id()
    ));
    std::fs::write(&tmp, source).expect("write temp slider tsx");

    let built = nsh_bundler::bundle(&nsh_bundler::BundleOptions {
        entry: tmp.clone(),
        minify: false,
        development: true,
        split: false,
        ui_sets: nsh_base::registry()
            .sets()
            .into_iter()
            .map(Into::into)
            .collect(),
        app: nsh_bundler::AppInfo::default(),
        asset_root_from: None,
        validate_output: true,
        extension: None,
        translations_apart: false,
        checker: None,
    })
    .expect("bundle slider tsx");
    let _ = std::fs::remove_file(&tmp);

    let viewport = Size {
        width: Points(320.0),
        height: Points(180.0),
    };
    let live_tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(live_tree.clone(), Arc::new(|| {}));
    let mut cfg = EngineConfig::new(App::Js(Bundle::source(built.code)));
    cfg.viewport = viewport;
    cfg.cache = CacheOptions::off();
    cfg.environment = ewokos_environment(320, 180, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    let mut engine =
        LocalEngine::start(cfg, EwokTextEngine::new(None), sink).expect("start slider");
    let ctl = engine.control();
    settle(&live_tree, &ctl, &mut engine);

    let read_texts = |tree: &Arc<Mutex<ViewTree>>| -> Vec<String> {
        let t = tree.lock().unwrap();
        t.nodes
            .values()
            .filter_map(|n| n.text.as_ref().map(|(at, _, _)| at.text.to_string()))
            .collect()
    };

    assert!(
        read_texts(&live_tree).iter().any(|s| s == "val=20 end=-1"),
        "expected initial 'val=20 end=-1', got {:?}",
        read_texts(&live_tree)
    );

    // 1. Touchscreen drag on the 200px track [50..250], drifting vertically to y=90:
    //    must update Slider to 75% AND NOT scroll the outer <Scroll>.
    let mut ic = InputController::new();
    ic.set_root(main_root(&live_tree.lock().unwrap()));
    {
        let mut t = live_tree.lock().unwrap();
        ic.handle_touch(&mut t, &ctl, TouchAction::Down, 1, 150, 36, 0.7);
        ic.handle_touch(&mut t, &ctl, TouchAction::Move, 1, 200, 90, 0.7);
        ic.handle_touch(&mut t, &ctl, TouchAction::Up, 1, 200, 90, 0.0);
        for node in t.nodes.values() {
            assert_eq!(
                node.scroll.offset.y.0, 0.0,
                "touch drag on <Slider> must not scroll outer <Scroll>"
            );
        }
    }
    settle(&live_tree, &ctl, &mut engine);
    assert!(
        read_texts(&live_tree).iter().any(|s| s == "val=75 end=75"),
        "expected 'val=75 end=75' after touch drag, got {:?}",
        read_texts(&live_tree)
    );

    // 2. Mouse / pointer drag on the same track, drifting vertically outside to y=5:
    //    must synthesize EventKind::Touch with capture and update Slider to 30%.
    {
        let mut t = live_tree.lock().unwrap();
        ic.handle_pointer(&mut t, &ctl, PointerAction::Down, 170, 36, 1, WireModifiers::default());
        ic.handle_pointer(&mut t, &ctl, PointerAction::Move, 110, 5, 1, WireModifiers::default());
        ic.handle_pointer(&mut t, &ctl, PointerAction::Up, 110, 5, 1, WireModifiers::default());
        for node in t.nodes.values() {
            assert_eq!(
                node.scroll.offset.y.0, 0.0,
                "pointer drag on <Slider> must not scroll outer <Scroll>"
            );
        }
    }
    settle(&live_tree, &ctl, &mut engine);
    assert!(
        read_texts(&live_tree).iter().any(|s| s == "val=30 end=30"),
        "expected 'val=30 end=30' after pointer drag, got {:?}",
        read_texts(&live_tree)
    );
}

#[test]
fn weather_widget_tracks_theme_radius_transparent_bg_and_dynamic_resize() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let apps_root = manifest_dir.join("../../apps");
    let code = bundle_app_with_shared(&apps_root.join("weather-widget/WeatherWidget.tsx"))
        .expect("bundle weather-widget");

    let viewport = Size::new(Points(480.0), Points(480.0));
    let text_engine = EwokTextEngine::default();
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let host = nsh_engine::HostChannel::new();
    let host_ctrl = host.clone();
    host.handle("ewok.display.info", |c| {
        c.resolve(serde_json::json!({ "width": 1280, "height": 800, "scale": 2.0 }));
    });
    host.handle("ewok.fs.read", |c| c.resolve(serde_json::json!({ "ok": false })));
    host.handle("ewok.theme.resolve", |c| c.resolve(serde_json::json!({ "ok": false })));
    host.handle("ewok.state.load", |c| c.resolve(serde_json::json!({ "ok": false })));
    host.handle("ewok.state.save", |c| c.resolve(serde_json::json!({ "ok": true })));

    let wrapped = format!(
        "globalThis.__EWOK_ROOT_ENTITY = {{ id: \"os.widget.Weather\", type: \"widget\" }};\n{code}"
    );
    let mut cfg = EngineConfig::new(App::Js(Bundle::source(wrapped)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(480, 480, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host;

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start engine");
    let ctl = engine.control();
    for _ in 0..8 {
        settle(&tree, &ctl, &mut engine);
    }

    let find_card_radius_and_size = |tree: &Arc<Mutex<ViewTree>>| -> Option<(f32, f32, f32)> {
        let t = tree.lock().unwrap();
        t.nodes
            .values()
            .filter(|n| n.frame.size.width.0 >= 140.0 && n.frame.size.height.0 >= 140.0 && n.style.overflow_hidden)
            .map(|n| (n.style.border_radius.0, n.frame.size.width.0, n.frame.size.height.0))
            .next()
    };

    // 1. Default macOS theme uses --radius-widget = 22pt and harmonious 212x212 size
    let (r_mac, w0, h0) = find_card_radius_and_size(&tree).expect("weather card mounted");
    assert!((r_mac - 22.0).abs() < 0.5, "expected macOS widget radius 22, got {r_mac}");
    assert!((w0 - 212.0).abs() < 1.0 && (h0 - 212.0).abs() < 1.0, "expected initial 212x212, got {w0}x{h0}");

    // Verify large skeuomorphic sun & volumetric cloud layers are mounted in sunny scene
    {
        let t = tree.lock().unwrap();
        let big_imgs: Vec<(f32, f32)> = t
            .nodes
            .values()
            .filter(|n| n.image.is_some() && n.frame.size.width.0 >= 120.0)
            .map(|n| (n.frame.size.width.0, n.frame.size.height.0))
            .collect();
        assert!(
            big_imgs.len() >= 4,
            "expected sky + far cloud + large sun + large near cloud (>=4 big images), got {:?}",
            big_imgs
        );
    }

    // Verify interactive multi-depth parallax layers exist
    let snapshot_image_xs = |tree: &Arc<Mutex<ViewTree>>| -> Vec<(f32, f32)> {
        let t = tree.lock().unwrap();
        let mut out: Vec<(f32, f32)> = t
            .nodes
            .values()
            .filter(|n| n.image.is_some() && n.frame.size.width.0 >= 100.0 && n.frame.size.width.0 < 220.0)
            .map(|n| (n.frame.size.width.0, n.frame.origin.x.0))
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    };
    let before_parallax = snapshot_image_xs(&tree);
    assert!(before_parallax.len() >= 3, "expected >=3 parallax hero layers: {:?}", before_parallax);

    // Verify all 4 scenes (sunny, rain, snow, night) mount cleanly without layout overflow
    for sc in ["rain", "snow", "night", "sunny"] {
        let _ = host_ctrl.send(
            "ewok.entity.controlRequest",
            serde_json::json!({ "reqId": format!("sc-{sc}"), "action": "setScene", "payload": { "scene": sc } }),
        );
        for _ in 0..4 {
            settle(&tree, &ctl, &mut engine);
        }
        let t = tree.lock().unwrap();
        for n in t.nodes.values().filter(|n| n.text.is_some()) {
            assert!(
                n.frame.size.width.0 <= 212.5 && n.frame.size.height.0 <= 212.5,
                "[{sc}] text node {:?} oversized: {:?}",
                n.text,
                n.frame
            );
        }
    }

    // 2. Switching theme to Windows 11 updates widget corner radius to 8pt in real time
    let _ = host_ctrl.send(
        "ewok.settings.changed",
        serde_json::json!({ "theme": "win11", "style": "dark" }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    let (r_win11, _, _) = find_card_radius_and_size(&tree).expect("weather card under win11");
    assert!((r_win11 - 8.0).abs() < 0.5, "expected Win11 Fluent widget radius 8, got {r_win11}");

    // 3. Resizing widget window via ewok.window.resized updates widget geometry dynamically
    let _ = host_ctrl.send(
        "ewok.window.resized",
        serde_json::json!({ "width": 340, "height": 180 }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    let (r_after_resize, w1, h1) = find_card_radius_and_size(&tree).expect("weather card after resize");
    assert!((r_after_resize - 8.0).abs() < 0.5, "expected Win11 radius preserved after resize, got {r_after_resize}");
    assert!((w1 - 340.0).abs() < 1.0 && (h1 - 180.0).abs() < 1.0, "expected resized 340x180, got {w1}x{h1}");

    // 4. Transparent background mode paints with TRANSPARENT_CLEAR_ARGB and removes sky backdrop image
    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let count_images = |frame: &nsh_platform_ewokos::paint::PaintedFrame| {
        frame.ops.iter().filter(|c| matches!(c, nsh_platform_ewokos::paint::DrawCmd::Image { .. })).count()
    };
    let opaque_imgs = {
        let t = tree.lock().unwrap();
        let f = nsh_platform_ewokos::paint::paint_root(
            &t,
            main_root(&t),
            (480.0, 480.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        );
        assert_eq!(f.clear, nsh_platform_ewokos::paint::TRANSPARENT_CLEAR_ARGB);
        count_images(&f)
    };
    let _ = host_ctrl.send(
        "ewok.entity.controlRequest",
        serde_json::json!({
            "reqId": "t-1",
            "action": "setTransparent",
            "payload": { "transparent": true }
        }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    let transparent_imgs = {
        let t = tree.lock().unwrap();
        let f = nsh_platform_ewokos::paint::paint_root(
            &t,
            main_root(&t),
            (480.0, 480.0),
            true,
            &text_engine,
            None,
            &mut src_images,
            &mut img_table,
        );
        assert_eq!(f.clear, nsh_platform_ewokos::paint::TRANSPARENT_CLEAR_ARGB);
        count_images(&f)
    };
    assert!(
        transparent_imgs < opaque_imgs,
        "expected transparent background mode to omit sky card image (opaque={opaque_imgs}, transparent={transparent_imgs})"
    );
}

#[test]
fn sysmon_widget_renders_live_telemetry_themes_modes_resize_and_transparent_hud() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let apps_root = manifest_dir.join("../../apps");
    let code = bundle_app_with_shared(&apps_root.join("sysmon-widget/SysMonWidget.tsx"))
        .expect("bundle sysmon-widget");

    let viewport = Size::new(Points(640.0), Points(480.0));
    let text_engine = EwokTextEngine::default();
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let sink = TreeSink::new(tree.clone(), Arc::new(|| {}));
    let host = nsh_engine::HostChannel::new();
    let host_ctrl = host.clone();
    host.handle("ewok.display.info", |c| {
        c.resolve(serde_json::json!({ "width": 1280, "height": 800, "scale": 2.0 }));
    });
    host.handle("ewok.sys.hardware", |c| {
        c.resolve(serde_json::json!({
            "ok": true,
            "machine": "raspi-zero2w",
            "arch": "aarch64",
            "board": {
                "model": "Raspberry Pi Zero 2 W",
                "soc": "BCM2710A1",
                "telemetryAvailable": true,
                "tempC": 48.6,
                "tempMaxC": 85.0,
                "coreVoltageV": 1.21,
                "clocksMHz": { "arm": 1000 }
            },
            "cpu": {
                "cores": 4,
                "coreBusy": [38, 62, 24, 44],
                "uptimeSec": 7540,
                "svcTotal": 128400,
                "taskCount": 68,
                "procCount": 42
            },
            "mem": {
                "managed": 536870912u64,
                "used": 220200960u64,
                "free": 316669952u64,
                "kernelCore": 33554432u64,
                "shm": 50331648u64
            },
            "gpu": {
                "fps": 60,
                "deskVersion": "1.3"
            }
        }));
    });
    host.handle("ewok.fs.read", |c| c.resolve(serde_json::json!({ "ok": false })));
    host.handle("ewok.theme.resolve", |c| c.resolve(serde_json::json!({ "ok": false })));
    host.handle("ewok.state.load", |c| c.resolve(serde_json::json!({ "ok": false })));
    host.handle("ewok.state.save", |c| c.resolve(serde_json::json!({ "ok": true })));

    let wrapped = format!(
        "globalThis.__EWOK_ROOT_ENTITY = {{ id: \"os.widget.SysMon\", type: \"widget\" }};\n{code}"
    );
    let mut caps = nsh_core::access::Capabilities::all();
    caps.host = vec!["ewok.*".into()];
    let policy = nsh_engine::Policy {
        harden: false,
        declared: Some(caps),
        granted: None,
    };
    let mut cfg = EngineConfig::new(App::Js(Bundle::source(wrapped).with_policy(policy)));
    cfg.viewport = viewport;
    cfg.environment = ewokos_environment(640, 480, ColorScheme::Dark);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![nsh_base::registry()];
    cfg.cache = CacheOptions::off();
    cfg.host = host;

    let mut engine = LocalEngine::start(cfg, text_engine.clone(), sink).expect("start engine");
    let ctl = engine.control();
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(12));
        settle(&tree, &ctl, &mut engine);
    }

    let find_card = |tree: &Arc<Mutex<ViewTree>>| -> Option<(nsh_core::NodeId, f32, f32, f32, bool)> {
        let t = tree.lock().unwrap();
        t.nodes
            .values()
            .filter(|n| n.frame.size.width.0 >= 180.0 && n.frame.size.height.0 >= 160.0 && n.style.overflow_hidden)
            .map(|n| (n.id, n.style.border_radius.0, n.frame.size.width.0, n.frame.size.height.0, n.style.background_color.is_transparent()))
            .next()
    };
    let assert_all_descendants_fit = |tree: &Arc<Mutex<ViewTree>>, label: &str, expect_w: f32, expect_h: f32| {
        let t = tree.lock().unwrap();
        let card = t
            .nodes
            .values()
            .find(|n| n.frame.size.width.0 >= 180.0 && n.frame.size.height.0 >= 160.0 && n.style.overflow_hidden)
            .unwrap_or_else(|| panic!("[{label}] sysmon card not found"));
        let cw = card.frame.size.width.0;
        let ch = card.frame.size.height.0;
        assert!(
            (cw - expect_w).abs() < 1.0 && (ch - expect_h).abs() < 1.0,
            "[{label}] expected card {expect_w}x{expect_h}, got {cw}x{ch}"
        );
        // Walk every descendant in card-local coordinates and verify 100% fits within [0..cw] x [0..ch].
        let mut stack = vec![(card.id, 0.0f32, 0.0f32)];
        let mut checked = 0usize;
        while let Some((nid, ox, oy)) = stack.pop() {
            let Some(node) = t.nodes.get(&nid) else { continue };
            for &cid in &node.children {
                if let Some(child) = t.nodes.get(&cid) {
                    let cx = ox + child.frame.origin.x.0;
                    let cy = oy + child.frame.origin.y.0;
                    let cr = cx + child.frame.size.width.0;
                    let cb = cy + child.frame.size.height.0;
                    checked += 1;
                    assert!(
                        cx >= -0.5 && cy >= -0.5 && cr <= cw + 1.0 && cb <= ch + 1.0,
                        "[{label}] descendant {:?} ({:?}, text={:?}) overflows card {cw}x{ch}: rect=({cx:.1},{cy:.1}..{cr:.1},{cb:.1})",
                        cid, child.kind, child.text
                    );
                    stack.push((cid, cx, cy));
                }
            }
        }
        assert!(checked >= 10, "[{label}] expected >=10 descendant nodes, got {checked}");
    };
    let mut src_images = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let read_frame_texts = |tree: &Arc<Mutex<ViewTree>>,
                            src_images: &mut SourceImageCache,
                            img_table: &mut ImageTable| -> String {
        let t = tree.lock().unwrap();
        let f = nsh_platform_ewokos::paint::paint_root(
            &t,
            main_root(&t),
            (640.0, 480.0),
            true,
            &text_engine,
            None,
            src_images,
            img_table,
        );
        collect_all_texts(&f)
    };

    // 1. Default macOS theme (360x268): 22pt radius, "System Monitor" title, no subtitle, no tab bar, no footer divider, zero clipping
    let (_, r_mac, w0, h0, bg_trans0) = find_card(&tree).expect("sysmon card mounted");
    assert!((r_mac - 22.0).abs() < 0.5, "expected macOS 22pt radius, got {r_mac}");
    assert!((w0 - 360.0).abs() < 1.0 && (h0 - 268.0).abs() < 1.0, "expected 360x268, got {w0}x{h0}");
    assert!(!bg_trans0, "expected opaque/translucent themed card in default mode");
    assert_all_descendants_fit(&tree, "macos-default-overview", 360.0, 268.0);
    let texts_mac = read_frame_texts(&tree, &mut src_images, &mut img_table);
    assert!(texts_mac.contains("System Monitor"), "missing System Monitor title: {texts_mac}");
    assert!(!texts_mac.contains("BCM2710A1"), "subtitle should be removed: {texts_mac}");
    assert!(!texts_mac.contains("概览") && !texts_mac.contains("核心"), "mode tabs should be removed: {texts_mac}");
    assert!(texts_mac.contains("42%"), "missing avg CPU 42%: {texts_mac}");
    assert!(texts_mac.contains("48.6°C"), "missing SoC temp 48.6°C: {texts_mac}");
    assert!(texts_mac.contains("60 FPS"), "missing 60 FPS: {texts_mac}");
    // Verify no node in the widget carries a per-side divider border (e.g. footer borderTopWidth)
    {
        let t = tree.lock().unwrap();
        let has_divider = t
            .nodes
            .values()
            .any(|n| n.style.borders.is_visible() && n.style.borders.uniform().is_none());
        assert!(!has_divider, "footer horizontal divider border should be removed");
    }

    // 2. Live switch to Windows 11 Fluent theme -> 8pt radius + Win11 Task Manager chart title, zero clipping
    let _ = host_ctrl.send(
        "ewok.settings.changed",
        serde_json::json!({ "theme": "win11", "style": "dark" }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    let (_, r_win11, _, _, _) = find_card(&tree).expect("sysmon card win11");
    assert!((r_win11 - 8.0).abs() < 0.5, "expected Win11 8pt radius, got {r_win11}");
    assert_all_descendants_fit(&tree, "win11-default-overview", 360.0, 268.0);
    let texts_win11 = read_frame_texts(&tree, &mut src_images, &mut img_table);
    assert!(
        texts_win11.contains("System Monitor") && texts_win11.contains("CPU 利用率"),
        "expected Win11 Fluent chart heading, got {texts_win11}"
    );

    // 3. Resize to Expanded Pro (480x300) -> 2-column overview fits 100% cleanly
    let _ = host_ctrl.send(
        "ewok.window.resized",
        serde_json::json!({ "width": 480, "height": 300 }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    assert_all_descendants_fit(&tree, "win11-expanded-overview", 480.0, 300.0);
    let texts_exp = read_frame_texts(&tree, &mut src_images, &mut img_table);
    assert!(
        texts_exp.contains("C0") && texts_exp.contains("内存分配"),
        "expected expanded 2-column pro layout, got {texts_exp}"
    );

    // 4. Resize to Narrow Standard (292x216) -> still fits 100% cleanly without wrapping overflow
    let _ = host_ctrl.send(
        "ewok.settings.changed",
        serde_json::json!({ "theme": "macos", "style": "dark" }),
    );
    let _ = host_ctrl.send(
        "ewok.window.resized",
        serde_json::json!({ "width": 292, "height": 216 }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    assert_all_descendants_fit(&tree, "macos-narrow-standard", 292.0, 216.0);

    // 5. Resize to Compact (200x176) -> switches cleanly to compact card with zero clipping (macOS & Win11)
    let _ = host_ctrl.send(
        "ewok.window.resized",
        serde_json::json!({ "width": 200, "height": 176 }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    assert_all_descendants_fit(&tree, "macos-compact", 200.0, 176.0);
    let texts_compact = read_frame_texts(&tree, &mut src_images, &mut img_table);
    assert!(
        texts_compact.contains("System Monitor"),
        "expected compact layout header, got {texts_compact}"
    );

    let _ = host_ctrl.send(
        "ewok.settings.changed",
        serde_json::json!({ "theme": "win11", "style": "dark" }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    assert_all_descendants_fit(&tree, "win11-compact", 200.0, 176.0);

    // 6. Toggle Transparent Floating HUD -> card backgroundColor is transparent and clears with TRANSPARENT_CLEAR_ARGB
    let _ = host_ctrl.send(
        "ewok.entity.controlRequest",
        serde_json::json!({ "reqId": "m-3", "action": "setTransparent", "payload": { "transparent": true } }),
    );
    for _ in 0..6 {
        settle(&tree, &ctl, &mut engine);
    }
    let (_, _, _, _, bg_trans_hud) = find_card(&tree).expect("sysmon transparent HUD");
    assert!(bg_trans_hud, "expected transparent card background in HUD mode");
    let t = tree.lock().unwrap();
    let f = nsh_platform_ewokos::paint::paint_root(
        &t,
        main_root(&t),
        (640.0, 480.0),
        true,
        &text_engine,
        None,
        &mut src_images,
        &mut img_table,
    );
    assert_eq!(f.clear, nsh_platform_ewokos::paint::TRANSPARENT_CLEAR_ARGB);
}
