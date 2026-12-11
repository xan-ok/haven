import assert from "node:assert/strict";
import { test } from "node:test";
import {
  createIosNavigation,
  IOS_TABS,
  isIosPlatform,
  isRecoverySurfaceReady,
  showIosNavigation,
} from "../src/lib/iosWorkspace.js";

test("only the native iOS platform selects the mobile entry", () => {
  assert.equal(isIosPlatform({ os: "ios", mobile: true }), true);
  for (const os of ["macos", "android", "web"]) {
    assert.equal(isIosPlatform({ os, mobile: true }), false);
  }
  assert.equal(isIosPlatform(null), false);
});

test("four destinations restore their own scroll in the same unlock session", () => {
  const nav = createIosNavigation();
  assert.deepEqual(IOS_TABS.map(({ id }) => id), ["photos", "files", "search", "settings"]);
  assert.deepEqual(nav.select("files", 90), { tab: "files", offset: 0 });
  assert.deepEqual(nav.select("settings", 50), { tab: "settings", offset: 0 });
  assert.deepEqual(nav.select("photos", 12), { tab: "photos", offset: 90 });
  assert.deepEqual(nav.select("files", 91), { tab: "files", offset: 50 });
  assert.deepEqual(nav.select("search", 1), { tab: "search", offset: 0 });
  assert.deepEqual(nav.select("files", 33), { tab: "files", offset: 1 });
  assert.deepEqual(nav.select("search", 77), { tab: "search", offset: 33 });
  assert.equal(nav.select("unknown", 1), null);
});

test("locking resets tab context and a remount starts with a clean workspace", () => {
  const nav = createIosNavigation();
  nav.select("files", 80);
  nav.select("settings", 120);
  assert.equal(nav.reset(), "photos");
  assert.deepEqual(nav.select("files", 0), { tab: "files", offset: 0 });
  assert.deepEqual(createIosNavigation().select("files", 0), { tab: "files", offset: 0 });
  for (const view of ["loading", "locked", "creating", "uninitialized", "unavailable"]) {
    assert.equal(showIosNavigation(view, false, false), false);
  }
  assert.equal(showIosNavigation("unlocked", true, false), false);
  assert.equal(showIosNavigation("unlocked", false, true), false);
  assert.equal(showIosNavigation("unlocked", false, false), true);
});

test("a locked view must be attached and have the actual unlock heading laid out", () => {
  const surface = {
    isConnected: true,
    dataset: { vaultView: "locked" },
    querySelector(selector) {
      assert.equal(selector, "#unlock-title");
      return { getClientRects: () => [1] };
    },
  };
  assert.equal(isRecoverySurfaceReady(surface, "locked"), true);
  assert.equal(isRecoverySurfaceReady(surface, "unlocked"), false);
  assert.equal(isRecoverySurfaceReady({ ...surface, isConnected: false }, "locked"), false);
  assert.equal(isRecoverySurfaceReady({ ...surface, querySelector: () => null }, "locked"), false);
  assert.equal(
    isRecoverySurfaceReady({ ...surface, querySelector: () => ({ getClientRects: () => [] }) }, "locked"),
    false,
  );
});
