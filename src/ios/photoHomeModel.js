import { fileTypeCategory } from "../lib/fileFormat.js";
import { matchesKeyword } from "../lib/fileBrowser.js";

export const PHOTO_PAGE_SIZE = 60;

function localDate(seconds) {
  if (!Number.isSafeInteger(seconds) || seconds <= 0) return null;
  const date = new Date(seconds * 1000);
  return Number.isFinite(date.getTime()) && date.getFullYear() > 1970 ? date : null;
}

function matchesRange(date, range, now) {
  if (!range || range === "all") return true;
  if (!date) return false;
  const year = date.getFullYear();
  const currentYear = now.getFullYear();
  if (range === "prior") return year === currentYear - 1;
  if (year !== currentYear) return false;
  return range === "year" || (range === "month" && date.getMonth() === now.getMonth());
}

/**
 * Filter the complete list before taking a page. Group the complete loaded
 * prefix so extending it never creates a second heading for the same month.
 */
export function derivePhotoHome(files, filters = {}, loadedCount = PHOTO_PAGE_SIZE, now = new Date()) {
  const matching = [];
  for (const file of files) {
    const category = fileTypeCategory(file.name);
    if (category !== "image" && category !== "video") continue;
    if (filters.kind === "photo" && category !== "image") continue;
    if (filters.kind === "video" && category !== "video") continue;
    if (filters.favoriteOnly && !file.favorite) continue;
    if (filters.folderId && file.folderId !== filters.folderId) continue;
    if (filters.keyword && !matchesKeyword(file.name, filters.keyword)) continue;
    const date = localDate(file.importedAt);
    if (matchesRange(date, filters.range, now)) matching.push({ file, date });
  }
  matching.sort((left, right) =>
    (right.date?.getTime() ?? 0) - (left.date?.getTime() ?? 0) ||
    left.file.id.localeCompare(right.file.id)
  );

  const monthIndex = new Map();
  const scoped = [];
  for (const [index, entry] of matching.entries()) {
    const { date } = entry;
    const year = date?.getFullYear();
    const month = date && date.getMonth() + 1;
    const key = date ? `${year}-${month}` : "unknown";
    if (!monthIndex.has(key)) {
      monthIndex.set(key, { key, label: date ? `${year} 年 ${month} 月` : "日期未知", firstId: entry.file.id, index });
    }
    if (!filters.monthKey || key === filters.monthKey) scoped.push(entry);
  }
  const years = [];
  const items = [];
  for (const { file, date } of scoped.slice(0, loadedCount)) {
    const yearKey = date ? String(date.getFullYear()) : "unknown";
    const month = date ? date.getMonth() + 1 : null;
    let year = years.at(-1);
    if (year?.key !== yearKey) {
      year = { key: yearKey, label: date ? yearKey : "日期未知", months: [] };
      years.push(year);
    }
    const monthKey = month === null ? yearKey : `${yearKey}-${month}`;
    let section = year.months.at(-1);
    if (section?.key !== monthKey) {
      section = { key: monthKey, label: month === null ? "" : `${month} 月`, items: [] };
      year.months.push(section);
    }
    section.items.push(file);
    items.push(file);
  }
  return {
    years, items, total: scoped.length,
    matched: scoped.map(({ file }) => file),
    monthIndex: [...monthIndex.values()],
  };
}

export function createPhotoLongPress({
  onLongPress,
  delay = 480,
  tolerance = 9,
  schedule = setTimeout,
  cancel = clearTimeout,
}) {
  let pending = null;
  let suppressedId = null;

  function stop() {
    if (pending) cancel(pending.timer);
    pending = null;
  }

  return {
    start(id, x, y) {
      stop();
      suppressedId = null;
      const press = { x, y };
      pending = press;
      press.timer = schedule(() => {
        if (pending !== press) return;
        pending = null;
        suppressedId = id;
        onLongPress(id);
      }, delay);
    },
    move(x, y) {
      if (pending && Math.hypot(pending.x - x, pending.y - y) > tolerance) stop();
    },
    stop,
    consumeClick(id) {
      const suppress = suppressedId === id;
      suppressedId = null;
      return suppress;
    },
  };
}
