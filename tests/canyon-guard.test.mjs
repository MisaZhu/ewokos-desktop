// node --experimental-strip-types --test tests/canyon-guard.test.mjs (Node 22.15+)
import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { mapGestures } from "../apps/canyon-guard/canyon-guard-viewport-widget/MapGestures.ts";

// Resolve NSH bundle names in Node. Only the transport is stubbed.
const hooks = registerHooks({
  resolve(name, context, next) {
    if (name === "nsh") return next("data:text/javascript,export const host = {}", context);
    if (name.endsWith("/three_sokol")) return next(name + ".ts", context);
    if (name.endsWith("/three.core") || name.endsWith("/CanyonBattle")) return next(name + ".js", context);
    return next(name, context);
  },
});
const { host } = await import("nsh");
const { SokolThreeRenderer, THREE } = await import("../apps/shared/three_sokol.ts");
const { CanyonGuardWorld } = await import("../apps/canyon-guard/canyon-guard-service/CanyonGuardScene.ts");
hooks.deregister();

test("drag, pinch, twist and cancel never trigger a pending spell; the next tap still works", () => {
  const world = new CanyonGuardWorld();
  const gesture = mapGestures(() => ({ w: 1000, h: 600 }), world);
  const point = (locationX, locationY, identifier = 1) => ({ locationX, locationY, identifier });
  const a = point(500, 300),
    b = point(550, 300, 2);
  world.arm("frost");
  world.setCamPreset(3);
  const yaw = world.yaw;
  gesture.onTouchStart({ touches: [a] });
  gesture.onTouchMove({ touches: [point(680, 380)] });
  gesture.onTouchEnd({ ...a, touches: [] });
  assert.equal(world.autoSpin, false);
  assert.equal(world.getHudState().armedSkill, "frost");
  gesture.onTouchStart({ touches: [a] });
  gesture.onTouchStart({ touches: [a, b] });
  gesture.onTouchMove({ touches: [a, point(500, 400, 2)] });
  assert.ok(Math.abs(world.yaw - yaw - Math.PI / 2) < 0.001);
  assert.equal(world.dist, 1.45);
  gesture.onTouchEnd({ ...b, touches: [a] });
  gesture.onTouchEnd({ ...a, touches: [] });
  gesture.onWheel({ delta: { y: 54 } });
  assert.ok(world.dist > 1.45);
  gesture.onTouchStart({ touches: [a] });
  gesture.onTouchCancel();
  gesture.onTouchEnd({ ...a, touches: [] });
  assert.equal(world.getHudState().armedSkill, "frost");
  gesture.onTouchStart({ touches: [a] });
  gesture.onTouchEnd({ ...point(503, 301), touches: [] });
  assert.equal(world.getHudState().frost, 16);
});

test("full island fits the bridge without truncation; projected pads and spells are pickable", async () => {
  const world = new CanyonGuardWorld();
  const renderer = new SokolThreeRenderer("test");
  const meshes = new Map();
  let frame;
  host.call = async (method, data) => {
    if (method === "ewok.subsurface.uploadMesh") meshes.set(data.meshId, data);
    if (method === "ewok.subsurface.renderFrame") frame = data;
    return { ok: true };
  };
  for (let i = 0; i < 100; i++) world.update(1 / 30);
  await renderer.render(world.scene, world.camera);
  const decodedMeshes = new Map();
  for (const [id, mesh] of meshes.entries()) {
    const posBuf = Buffer.from(mesh.posB64, "base64");
    const idxBuf = Buffer.from(mesh.idxB64, "base64");
    const posCount = posBuf.byteLength / 4;
    const idxCount = idxBuf.byteLength / 2;
    assert.equal(posBuf.byteLength % 12, 0);
    assert.equal(idxBuf.byteLength % 2, 0);
    assert.ok(posCount <= 16384 * 3 && idxCount <= 49152);
    const indices = new Uint16Array(idxBuf.buffer, idxBuf.byteOffset, idxCount);
    const vc = posCount / 3;
    for (let k = 0; k < idxCount; k++) {
      assert.ok(indices[k] < vc);
    }
    decodedMeshes.set(id, { vc, idxCount });
  }
  const nodesBuf = Buffer.from(frame.nodesB64, "base64");
  assert.equal(nodesBuf.byteLength % 104, 0);
  const nodeCount = nodesBuf.byteLength / 104;
  assert.ok(nodeCount > 0 && nodeCount < 2048);
  assert.equal(renderer.stats.nodesDropped, 0);
  let triangles = 0;
  const modes = new Set();
  for (let i = 0; i < nodeCount; i++) {
    const off = i * 104;
    const meshId = nodesBuf.readUInt16LE(off);
    const shade = nodesBuf.readUInt8(off + 2);
    modes.add(shade);
    triangles += decodedMeshes.get(meshId).idxCount / 3;
  }
  assert.ok(triangles > 85000, `missing scenery: ${triangles} triangles`);
  for (const mode of [5, 6, 7, 8, 10, 11, 13, 14]) {
    assert.ok(modes.has(mode), `missing shader ${mode}`);
  }
  const pad = world.getHudState().pads[3];
  const p = new THREE.Vector3(pad.x, 0.74, pad.z).project(world.camera);
  world.tap((1 + p.x) / 2, (1 - p.y) / 2);
  assert.equal(world.getHudState().selectedPad, 3);
  const balance = world.getHudState().gold;
  assert.ok(world.buildTower("prism"));
  assert.equal(world.getHudState().gold, balance - 130);
  assert.ok(world.sellTower());
  assert.equal(world.getHudState().gold, balance - 130 + 85);
  world.arm("frost");
  world.tap(0.5, 0.5);
  assert.equal(world.getHudState().frost, 16);
});

test("native frame matches fallback, handles >512 actors, and reports overflow", async (t) => {
  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(57, 1, 0.1, 90);
  camera.position.set(1, 2, 3);
  const mesh = new THREE.InstancedMesh(new THREE.BoxGeometry(), new THREE.MeshBasicMaterial(), 2050);
  mesh.setMatrixAt(699, new THREE.Matrix4().makeTranslation(4, 5, 6));
  mesh.count = 700;
  scene.add(mesh);
  const renderer = new SokolThreeRenderer("binary");
  let packet, fallback;
  const previous = host.call;
  t.after(() => {
    delete host.sendBytes;
    host.call = previous;
  });
  host.call = async (name, data) => {
    if (name === "ewok.subsurface.renderFrame") fallback = data;
    return { ok: true };
  };
  host.sendBytes = (name, id, bytes) => {
    assert.equal(name, "ewok.subsurface.renderFrame");
    assert.equal(id, "binary");
    packet = Buffer.from(bytes);
    return true;
  };
  const opts = { bgTop: 0xffaabbcc, timeSec: 3.5, target: new THREE.Vector3(7, 8, 9) };
  await renderer.render(scene, camera, opts);
  assert.equal(fallback, undefined);
  assert.equal(renderer.stats.nativeFrame, true);
  assert.equal(renderer.stats.nodesDropped, 0);
  assert.equal(packet.length, 220 + 700 * 104);
  assert.equal(packet.readUInt32LE(216), 700);
  assert.equal(packet.readFloatLE(12), 7);
  assert.equal(packet.readFloatLE(36), 57);
  assert.equal(packet.readUInt32LE(48), opts.bgTop);
  assert.equal(packet.readFloatLE(60), 3.5);
  assert.equal(packet.readUInt32LE(88), 1);
  assert.equal(packet.readFloatLE(220 + 699 * 104 + 52), 4);
  host.sendBytes = () => false;
  await renderer.render(scene, camera, opts);
  assert.equal(renderer.stats.nativeFrame, false);
  assert.deepEqual(Buffer.from(fallback.nodesB64, "base64"), packet.subarray(220));
  mesh.count = 2050;
  await renderer.render(scene, camera);
  assert.equal(renderer.stats.nodesSubmitted, 2048);
  assert.equal(renderer.stats.nodesDropped, 2);
});

test("fully upgraded defenses complete ten waves without dropping scene nodes", async (t) => {
  const world = new CanyonGuardWorld();
  world.reset(true);
  const b = world.battle;
  const renderer = new SokolThreeRenderer("stress");
  const previous = host.call;
  t.after(() => {
    delete host.sendBytes;
    host.call = previous;
  });
  host.call = async () => ({ ok: true });
  host.sendBytes = () => true;
  let peak = 0;
  b.game.gold = 10000;
  for (const pad of b.pads) {
    assert.ok(b.build(pad, ["ember", "ballista", "prism"][pad.index % 3]));
    b.upgrade(pad.tower);
    b.upgrade(pad.tower);
  }
  for (let i = 0; i < 11000 && b.game.state !== "won"; i++) {
    if (b.game.state === "build") b.callWave();
    if (i % 500 === 50) b.castSkill("frost", -0.6, -0.3);
    if (i % 500 === 150) b.castSkill("meteor", -0.6, -0.3);
    world.update(0.05);
    if (i % 5 === 0) {
      await renderer.render(world.scene, world.camera);
      assert.equal(renderer.stats.nodesDropped, 0, `lost nodes in wave ${b.game.wave}`);
      peak = Math.max(peak, renderer.stats.nodesSubmitted);
    }
  }
  assert.ok(peak > 512, `stress test only exercised ${peak} nodes`);
  assert.equal(b.game.wave, 10);
  assert.equal(b.game.state, "won");
});
