import test from "node:test";
import assert from "node:assert/strict";
import { clampPan, fitImage, gestureAction, gestureAxis, zoomAt } from "../src/ios/viewerGesture.js";

const frame = { width: 375, height: 690 };

test("Viewer ignores short and diagonal gestures before locking an axis", () => {
  assert.equal(gestureAxis(11, 0), null);
  assert.equal(gestureAxis(60, 53), null);
  assert.equal(gestureAxis(-21, 4), "horizontal");
  assert.equal(gestureAxis(9, 21), "vertical");
});

test("Viewer releases one directional action at the distance or fling threshold", () => {
  assert.equal(gestureAction("horizontal", -78, 16, 370, frame), "next");
  assert.equal(gestureAction("horizontal", 46, 2, 58, frame), "previous");
  assert.equal(gestureAction("horizontal", -40, 2, 230, frame), null);
  assert.equal(gestureAction("vertical", 10, 171, 250, frame), null);
  assert.equal(gestureAction("vertical", 10, 173, 250, frame), "close");
  assert.equal(gestureAction("vertical", 4, -64, 250, frame), "actions");
});

test("Viewer fits both axes and only pans where the enlarged image exceeds the container", () => {
  const wide = fitImage({ width: 2000, height: 1000 }, frame);
  assert.deepEqual(wide, { width: 375, height: 187.5 });
  const long = fitImage({ width: 400, height: 2400 }, frame);
  assert.ok(Math.abs(long.width - 115) < 1e-9);
  assert.equal(long.height, 690);
  assert.deepEqual(clampPan({ x: 2500, y: -2500 }, 2.5, long, frame), { x: 0, y: -517.5 });
  assert.deepEqual(clampPan({ x: 20, y: -20 }, 1, long, frame), { x: 0, y: 0 });
});

test("Viewer double tap keeps the point under the finger before clamping", () => {
  assert.deepEqual(zoomAt({ x: 40, y: -80 }, { x: 0, y: 0 }, 1, 2.5), { x: -60, y: 120 });
});


test("recent directional velocity can trigger a release without treating a stopped drag as a fling", () => {
  const frame = { width: 390, height: 690 };
  assert.equal(gestureAction("horizontal", -45, 0, 440, frame, { x: -0.8, y: 0 }), "next");
  assert.equal(gestureAction("horizontal", -45, 0, 80, frame, { x: 0, y: 0 }), null);
  assert.equal(gestureAction("horizontal", -45, 0, 80, frame, { x: 0.9, y: 0 }), null);
  assert.equal(gestureAction("vertical", 0, 60, 440, frame, { x: 0, y: 0.9 }), "close");
  assert.equal(gestureAction("vertical", 0, -40, 440, frame, { x: 0, y: -0.8 }), "actions");
});
