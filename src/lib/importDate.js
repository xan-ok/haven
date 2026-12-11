export function importedLocalDate(seconds) {
  if (!Number.isSafeInteger(seconds) || seconds <= 0) return null;
  const date = new Date(seconds * 1000);
  return Number.isFinite(date.getTime()) && date.getFullYear() > 1970 ? date : null;
}

export function matchesImportRange(date, range, now) {
  if (!range || range === "all") return true;
  if (!date) return false;
  const year = date.getFullYear();
  const currentYear = now.getFullYear();
  if (range === "prior") return year === currentYear - 1;
  if (year !== currentYear) return false;
  return range === "year" || (range === "month" && date.getMonth() === now.getMonth());
}
