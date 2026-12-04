import assert from "node:assert/strict";
import test from "node:test";
import { createPhotoLongPress, derivePhotoHome } from "../src/ios/photoHomeModel.js";

const seconds = (year, month, day = 1) => new Date(year, month - 1, day, 0).getTime() / 1000;
const photo = (id, importedAt, traits = {}) => ({ id, name: id + ".jpg", importedAt, ...traits });
const ids = ({ items }) => items.map(({ id }) => id);

test("local year/month groups remain unique when advancing across a month boundary", () => {
  const july = Array.from({ length: 61 }, (_, i) => photo(String(i), seconds(2026, 7, 21) - i));
  const list = [photo("june", seconds(2026, 6)), photo("prior", seconds(2025, 12)), ...july.reverse()];
  const first = derivePhotoHome(list, {}, 60);
  assert.equal(first.total, 63);
  assert.equal(first.items.length, 60);
  assert.deepEqual(first.years[0].months.map(({ label }) => label), ["7 月"]);
  const second = derivePhotoHome(list, {}, 120);
  assert.deepEqual(second.years.map(({ label }) => label), ["2026", "2025"]);
  assert.deepEqual(second.years[0].months.map(({ label, items }) => [label, items.length]), [
    ["7 月", 61], ["6 月", 1],
  ]);
  assert.equal(second.matched[61].id, "june");
  const june = first.monthIndex.find(({ key }) => key === "2026-6");
  assert.deepEqual(june, { key: "2026-6", label: "2026 年 6 月", firstId: "june", index: 61 });
});

test("date, type, favorite and folder filters apply to the full list before pagination", () => {
  const now = new Date(2026, 6, 7, 12);
  const items = [
    photo("previous", seconds(2025, 12), { name: "ferry.MOV", favorite: true, folderId: "travel" }),
    photo("present", seconds(2026, 7), { name: "ferry.mp4", favorite: true }),
    photo("older", seconds(2026, 6)),
    photo("earlier", seconds(2024, 5)),
    photo("doc", seconds(2026, 7), { name: "note.pdf" }),
  ];
  assert.deepEqual(ids(derivePhotoHome(items, { range: "month" }, 60, now)), ["present"]);
  assert.deepEqual(ids(derivePhotoHome(items, { range: "year" }, 60, now)), ["present", "older"]);
  assert.deepEqual(ids(derivePhotoHome(items, { range: "prior", kind: "video", favoriteOnly: true, folderId: "travel" }, 1, now)), ["previous"]);
  assert.deepEqual(ids(derivePhotoHome(items, { kind: "photo" }, 60, now)), ["older", "earlier"]);
});

test("photo search matches names across folders before applying the selected month and page", () => {
  const july = Array.from({ length: 65 }, (_, index) =>
    photo(`summer-${index}`, seconds(2026, 7, 3) - index, { name: `Ferry ${index}.jpg` })
  );
  const june = photo("trip", seconds(2026, 6), { name: "ferry deck.mov", folderId: "journey" });
  const older = photo("old", 0, { name: "ferry lights.png" });
  const files = [...july, june, older, photo("pdf", seconds(2025, 12), { name: "Ferry ticket.pdf" })];

  const all = derivePhotoHome(files, { keyword: "  FeRrY " }, 60);
  assert.equal(all.total, 67);
  assert.equal(all.items.length, 60);
  assert.deepEqual(all.monthIndex.map(({ key }) => key), ["2026-7", "2026-6", "unknown"]);

  const selected = derivePhotoHome(files, { keyword: "ferry", monthKey: "2026-6" }, 60);
  assert.deepEqual(ids(selected), ["trip"]);
  assert.equal(selected.total, 1);
  assert.deepEqual(selected.monthIndex, all.monthIndex);
});

test("invalid timestamps, including epoch sentinels, group under 日期未知", () => {
  const files = [0, -1, undefined, NaN, seconds(1970, 4), Infinity, "1800000000", Number.MAX_SAFE_INTEGER]
    .map((time, id) => photo(String(id), time));
  const known = photo("known", seconds(2026, 1));
  const result = derivePhotoHome([...files, known]);
  assert.deepEqual(result.years.map(({ label }) => label), ["2026", "日期未知"]);
  assert.equal(result.years[1].months[0].items.length, files.length);
  assert.deepEqual(ids(derivePhotoHome(files, { range: "year" }, 60, new Date(2026, 0, 1))), []);
});

test("long press arms at 480ms, cancels on movement or release, and suppresses only its click", () => {
  let tick;
  const fired = [];
  const press = createPhotoLongPress({
    schedule(callback, delay) { assert.equal(delay, 480); tick = callback; return 1; },
    cancel() { tick = null; },
    onLongPress(id) { fired.push(id); },
  });
  press.start("move", 0, 0);
  const stale = tick;
  press.move(12, 0);
  stale();
  assert.deepEqual(fired, []);
  press.start("release", 0, 0);
  press.stop();
  assert.equal(tick, null);
  press.start("selected", 4, 4);
  press.move(6, 6);
  tick();
  press.stop();
  assert.deepEqual(fired, ["selected"]);
  assert.equal(press.consumeClick("selected"), true);
  assert.equal(press.consumeClick("selected"), false);
});
