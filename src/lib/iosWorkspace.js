export const IOS_TABS = Object.freeze([
  { id: "photos", label: "照片" },
  { id: "files", label: "文件" },
  { id: "search", label: "搜索" },
  { id: "settings", label: "设置" },
]);

export function isIosPlatform(platform) {
  return platform?.os === "ios";
}

// One navigation history per unlocked workspace, held only in memory.
export function createIosNavigation() {
  const initial = IOS_TABS[0].id;
  let tab = initial;
  const offsets = new Map();
  return {
    select(next, currentOffset) {
      if (next === tab || !IOS_TABS.some(({ id }) => id === next)) return null;
      offsets.set(tab, currentOffset);
      tab = next;
      return { tab, offset: offsets.get(tab) ?? 0 };
    },
    reset() {
      offsets.clear();
      tab = initial;
      return initial;
    },
  };
}

export function showIosNavigation(view, covered, immersive) {
  return view === "unlocked" && !covered && !immersive;
}

// The native coordinator still validates the ticket, Scene and Session at reveal.
export function isRecoverySurfaceReady(surface, view) {
  return Boolean(
    surface?.isConnected &&
    surface.dataset.vaultView === view &&
    (view !== "locked" || surface.querySelector("#unlock-title")?.getClientRects().length),
  );
}
