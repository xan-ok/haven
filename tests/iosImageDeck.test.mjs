import assert from "node:assert/strict";
import test from "node:test";
import { createImageDeck } from "../src/ios/imageDeck.js";

function deferred() {
  let settle;
  const promise = new Promise(resolve => { settle = resolve; });
  return { promise, settle };
}

const file = id => ({ id, name: id + ".png", size: 24 });

test("current and adjacent images are retained together and handed off only after decode", async () => {
  const gate = deferred();
  const revoked = [];
  const calls = [];
  let visible;
  const deck = createImageDeck({
    async loadBytes(id) {
      calls.push(id);
      return Uint8Array.of(1);
    },
    async decode(_, __, name) {
      if (name === "second.png") await gate.promise;
      return { element: { name }, width: 10, height: 10, release: () => revoked.push(name) };
    },
    notify: entries => { visible = entries; },
  });
  const first = await deck.request(file("first"));
  const secondWarm = deck.request(file("second"), { preload: true });
  const secondStep = deck.request(file("second"), { retry: true });
  assert.equal(secondWarm, secondStep);
  assert.equal(visible.get("first").image, first);
  assert.equal(visible.get("second").status, "loading");
  gate.settle();
  const second = await secondStep;
  deck.retain(new Set(["first", "second"]));
  assert.equal(visible.get("second").image.element, second.element);
  assert.deepEqual(calls, ["first", "second"]);
  assert.deepEqual(revoked, []);
  deck.retain(new Set(["second"]));
  assert.deepEqual(revoked, ["first.png"]);
  deck.clear();
  assert.deepEqual(revoked, ["first.png", "second.png"]);
});

test("a decode that completes after closing cannot republish an old image", async () => {
  const started = deferred();
  const gate = deferred();
  let released = 0;
  let visible;
  const bytes = Uint8Array.of(5, 6, 7);
  const deck = createImageDeck({
    loadBytes: async () => bytes,
    async decode(_, __, ___, signal) {
      started.settle(signal);
      await gate.promise;
      return { release: () => released++ };
    },
    notify: entries => { visible = entries; },
  });
  const pending = deck.request(file("old"));
  const signal = await started.promise;
  deck.clear();
  assert.equal(signal.aborted, true);
  gate.settle();
  assert.equal(await pending, undefined);
  assert.equal(visible.size, 0);
  assert.equal(released, 1);
  assert.deepEqual([...bytes], [0, 0, 0]);
});

test("large adjacent images defer their retention and still open at full quality on demand", async () => {
  let visible;
  let released = 0;
  let decodes = 0;
  const png = Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0x27, 0x10, 0, 0, 0x27, 0x10);
  const deck = createImageDeck({
    loadBytes: async () => png.slice(),
    decode: async () => {
      decodes++;
      return { width: 10000, height: 10000, release: () => released++ };
    },
    notify: entries => { visible = entries; },
  });
  assert.equal(await deck.request(file("large"), { preload: true }), undefined);
  assert.equal(visible.get("large").status, "deferred");
  assert.equal(decodes, 0);
  assert.equal(released, 0);
  const opened = await deck.request(file("large"), { retry: true });
  assert.equal(opened.width, 10000);
  assert.equal(opened.height, 10000);
});
