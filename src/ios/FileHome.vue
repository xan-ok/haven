<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import ApertureTaskDock from "./ApertureTaskDock.vue";
import { applyQuery, countFilesByFolder, DEFAULT_QUERY, normalizeKeyword } from "../lib/fileBrowser.js";
import { fileExtensionLabel, fileTypeCategory, formatFileSize } from "../lib/fileFormat.js";
import { createThumbnailController } from "../lib/thumbnailController.js";
import { previewThumbnail } from "../lib/vaultClient.js";
import { createPhotoLongPress, PHOTO_PAGE_SIZE } from "./photoHomeModel.js";
import "./fileHome.css";

const props = defineProps({
  active: Boolean,
  searchMode: Boolean,
  pauseThumbnails: Boolean,
  files: { type: Array, required: true },
  folders: { type: Array, required: true },
  loading: Boolean,
  error: { type: String, default: "" },
  importing: Boolean,
  importDisabled: Boolean,
  selectedIds: { type: Set, required: true },
  selectionBusy: Boolean,
  highlighted: { type: Set, default: () => new Set() },
});

const emit = defineEmits([
  "active-ids", "import", "lock", "retry", "open", "select", "select-loaded",
  "clear-selection", "batch-move", "batch-delete", "favorite", "details", "rename",
  "move", "export", "delete", "create-folder", "rename-folder", "delete-folder",
]);

const TYPES = [["all", "全部类型"], ["image", "图片"], ["video", "视频"], ["pdf", "PDF"], ["other", "其他文件"]];
const SORTS = [
  ["importedAt:desc", "导入时间：新到旧"], ["importedAt:asc", "导入时间：旧到新"],
  ["size:desc", "大小：大到小"], ["size:asc", "大小：小到大"],
  ["name:asc", "名称：升序"], ["name:desc", "名称：降序"],
  ["type:asc", "类型：升序"], ["type:desc", "类型：降序"],
];
const DATE_RANGES = [["all", "全部时间"], ["month", "本月"], ["year", "今年"], ["prior", "去年"]];
const initialQuery = { ...DEFAULT_QUERY, importRange: "all" };
const FILE_ACTIONS = [
  ["favorite", "收藏"], ["details", "详情"], ["rename", "重命名"],
  ["move", "移动"], ["export", "导出"], ["delete", "删除"],
];
const VIEW_DATE = new Intl.DateTimeFormat("zh-CN", { month: "numeric", day: "numeric" });
const PEEK_LIMIT = 8;

const root = ref(null);
const dialog = ref(null);
const searchInput = ref(null);
const folderId = ref(null);
const scopedQuery = ref({ ...initialQuery });
const loadedCount = ref(PHOTO_PAGE_SIZE);
const selecting = ref(false);
const sheet = ref("");
const item = ref(null);
const draftKeyword = ref("");
const draftWholeVault = ref(false);
const wholeVault = ref(false);
const viewMode = ref("list");
const keyboardOffset = ref(0);
const thumbnailState = ref({});
const peekIds = ref([]);
const pageId = computed(() => props.searchMode ? "file-search" : "file-home");
const searchPending = computed(() => props.searchMode && !normalizeKeyword(scopedQuery.value.keyword));
const heading = computed(() => {
  if (selecting.value) return `已选 ${props.selectedIds.size} 项`;
  return props.searchMode ? "搜索" : "文件";
});
const folder = computed(() => props.folders.find(({ id }) => id === folderId.value));
const orderedFolders = computed(() => [...props.folders].sort((a, b) =>
  a.name.localeCompare(b.name, "zh-CN", { numeric: true }) || a.id.localeCompare(b.id)
));
const byId = computed(() => new Map(props.files.map((file) => [file.id, file])));
const folderCounts = computed(() => countFilesByFolder(props.files));
const matched = computed(() => searchPending.value ? [] : applyQuery(props.files, {
  ...scopedQuery.value,
  folderId: wholeVault.value ? null : folderId.value,
}));
const visible = computed(() => matched.value.slice(0, loadedCount.value));
const allSelected = computed(() =>
  visible.value.length > 0 && visible.value.every(({ id }) => props.selectedIds.has(id))
);
const sortValue = computed(() => `${scopedQuery.value.sortKey}:${scopedQuery.value.sortDirection}`);
const sortLabel = computed(() => SORTS.find(([id]) => id === sortValue.value)?.[1]);
const filtering = computed(() => Boolean(
  scopedQuery.value.keyword || scopedQuery.value.favoriteOnly ||
  scopedQuery.value.type !== "all" || scopedQuery.value.importRange !== "all"
));
const searchHitCount = computed(() => sheet.value === "search" ? applyQuery(props.files, {
  ...scopedQuery.value,
  keyword: draftKeyword.value,
  folderId: draftWholeVault.value ? null : folderId.value,
}).length : 0);
const peeks = computed(() => {
  const result = new Map();
  for (const id of peekIds.value) {
    const file = byId.value.get(id);
    const source = thumbnailState.value[id]?.url;
    if (!file?.folderId || !source) continue;
    const urls = result.get(file.folderId) ?? [];
    if (urls.length >= 2) continue;
    urls.push({ id, source });
    result.set(file.folderId, urls);
  }
  return result;
});
const sheetTitle = computed(() => ({
  search: "搜索文件",
  actions: "文件操作",
  filter: "筛选与排序",
  selected: "已选文件操作",
})[sheet.value] ?? item.value?.name ?? "文件操作");

let viewport;
let observer;
let restoreId = 0;
let focusOpener;
const positions = new Map();
const folderQueries = new Map();
const rows = new Map();
const nearby = new Set();
const requested = new Map();
const thumbnailController = createThumbnailController({
  loadBytes: previewThumbnail,
  isImage: (name) => fileTypeCategory(name) === "image",
  createObjectUrl: (blob) => URL.createObjectURL(blob),
  revokeObjectUrl: (url) => URL.revokeObjectURL(url),
  notify(next) {
    const ready = [];
    for (const [id, state] of Object.entries(next)) {
      if (state.status !== "ready" || thumbnailState.value[id]?.status === "ready") continue;
      if (nearby.has(id) && byId.value.get(id)?.folderId) ready.push(id);
    }
    thumbnailState.value = next;
    if (!ready.length) return;
    let retained = [...peekIds.value];
    for (const id of ready) {
      const target = byId.value.get(id)?.folderId;
      let hits = 0;
      retained = [id, ...retained.filter((saved) => saved !== id)].filter((saved) =>
        byId.value.get(saved)?.folderId !== target || ++hits <= 2
      );
    }
    peekIds.value = retained.slice(0, PEEK_LIMIT);
    queueMicrotask(syncThumbnails);
  },
});

watch(() => props.pauseThumbnails, (paused) => {
  if (paused) thumbnailController.pause();
  else thumbnailController.resume();
}, { immediate: true, flush: "sync" });
defineExpose({ waitForThumbnailReads: thumbnailController.whenIdle });

function syncThumbnails() {
  if (!props.active || document.hidden) return;
  const retained = new Set(peekIds.value);
  for (const [id, previous] of requested) {
    const file = byId.value.get(id);
    if (file && file.name === previous.name && file.folderId === previous.folderId &&
        (nearby.has(id) || retained.has(id))) continue;
    requested.delete(id);
    if (retained.delete(id)) peekIds.value = peekIds.value.filter((entry) => entry !== id);
    thumbnailController.release(id);
  }
  for (const id of nearby) {
    const file = byId.value.get(id);
    if (!file || requested.has(id) || fileTypeCategory(file.name) !== "image") continue;
    requested.set(id, file);
    thumbnailController.request(file);
  }
}

function observeRows() {
  if (!props.active || document.hidden || !viewport || observer) return;
  const current = new IntersectionObserver((entries) => {
    if (observer !== current) return;
    for (const entry of entries) {
      const id = entry.target.dataset.fileId;
      if (rows.get(id) !== entry.target) continue;
      if (entry.isIntersecting) nearby.add(id);
      else nearby.delete(id);
    }
    syncThumbnails();
  }, { root: viewport, rootMargin: "108px 0px" });
  observer = current;
  for (const element of rows.values()) current.observe(element);
}

function releaseThumbnails() {
  observer?.disconnect();
  observer = undefined;
  nearby.clear();
  requested.clear();
  peekIds.value = [];
  thumbnailController.releaseAll();
}

function handleVisibility() {
  if (document.hidden) {
    longPress.stop();
    closeSheet({ restoreFocus: false });
    releaseThumbnails();
  } else {
    observeRows();
  }
}

const vObserveFile = {
  mounted(element, { value }) {
    rows.set(value, element);
    observer?.observe(element);
  },
  beforeUnmount(element, { value }) {
    observer?.unobserve(element);
    if (rows.get(value) !== element) return;
    rows.delete(value);
    nearby.delete(value);
    syncThumbnails();
  },
};

function positionKey() {
  return JSON.stringify([folderId.value, wholeVault.value, viewMode.value, scopedQuery.value]);
}

function rememberPosition() {
  if (!viewport || !root.value) return;
  const viewportBounds = viewport.getBoundingClientRect();
  let anchor;
  if (viewport.scrollTop > 1) {
    for (const row of root.value.querySelectorAll("[data-file-id], [data-folder-id]")) {
      const bounds = row.getBoundingClientRect();
      if (bounds.bottom > viewportBounds.top && bounds.top < viewportBounds.bottom) {
        anchor = {
          fileId: row.dataset.fileId,
          folderId: row.dataset.folderId,
          offset: bounds.top - viewportBounds.top,
        };
        break;
      }
    }
  }
  const key = positionKey();
  positions.delete(key);
  positions.set(key, { anchor, top: viewport.scrollTop, loaded: loadedCount.value });
  if (positions.size > 32) positions.delete(positions.keys().next().value);
}

async function restorePosition(position) {
  const ticket = ++restoreId;
  if (position?.anchor?.fileId) {
    const index = matched.value.findIndex(({ id }) => id === position.anchor.fileId);
    if (index >= loadedCount.value) loadedCount.value = Math.ceil((index + 1) / PHOTO_PAGE_SIZE) * PHOTO_PAGE_SIZE;
  }
  await nextTick();
  if (!props.active || ticket !== restoreId || !viewport) return;
  const anchor = position?.anchor;
  const element = rows.get(anchor?.fileId) ?? (anchor?.folderId
    ? [...(root.value?.querySelectorAll("[data-folder-id]") ?? [])].find((row) => row.dataset.folderId === anchor.folderId)
    : null);
  if (!element) {
    viewport.scrollTop = position?.top ?? 0;
    return;
  }
  viewport.scrollTop += element.getBoundingClientRect().top - viewport.getBoundingClientRect().top - anchor.offset;
}

async function selectFolder(id) {
  const previousId = folderId.value;
  if (previousId === id) return;
  rememberPosition();
  exitSelection();
  closeSheet({ restoreFocus: false });
  folderQueries.set(previousId, { query: scopedQuery.value, whole: wholeVault.value });
  if (folderQueries.size > 32) folderQueries.delete(folderQueries.keys().next().value);
  const savedQuery = folderQueries.get(id);
  folderId.value = id;
  scopedQuery.value = savedQuery?.query ?? { ...scopedQuery.value, keyword: "" };
  wholeVault.value = Boolean(savedQuery?.whole);
  const saved = positions.get(positionKey());
  loadedCount.value = saved?.loaded ?? PHOTO_PAGE_SIZE;
  await restorePosition(saved);
  if (!id && previousId && props.active) {
    const previousButton = [...(root.value?.querySelectorAll("[data-folder-id]") ?? [])]
      .find((element) => element.dataset.folderId === previousId);
    previousButton?.focus({ preventScroll: true });
  }
}

function applyQueryPatch(patch, whole = wholeVault.value) {
  rememberPosition();
  scopedQuery.value = { ...scopedQuery.value, ...patch };
  wholeVault.value = whole;
  const previous = positions.get(positionKey());
  loadedCount.value = previous?.loaded ?? PHOTO_PAGE_SIZE;
  void restorePosition(previous);
}

function applySearch() {
  if (!props.searchMode) closeSheet();
  applyQueryPatch({ keyword: draftKeyword.value }, draftWholeVault.value);
}

function clearFilters() {
  if (props.searchMode) draftKeyword.value = "";
  applyQueryPatch({ keyword: "", favoriteOnly: false, type: "all", importRange: "all" }, false);
}

function formatDate(seconds) {
  if (!Number.isFinite(seconds) || seconds <= 0) return "—";
  const date = new Date(seconds * 1000);
  return Number.isNaN(date.getTime()) ? "—" : VIEW_DATE.format(date);
}

function setSort(value) {
  const [sortKey, sortDirection] = value.split(":");
  applyQueryPatch({ sortKey, sortDirection });
}

function setViewMode(value) {
  rememberPosition();
  const previous = positions.get(positionKey());
  viewMode.value = value;
  void restorePosition(positions.get(positionKey()) ?? previous);
}

function syncVisualViewport() {
  const visual = window.visualViewport;
  keyboardOffset.value = visual ? Math.max(0, window.innerHeight - visual.height - visual.offsetTop) : 0;
}

function openSheet(name, target) {
  if (!props.active || dialog.value?.open) return;
  longPress.stop();
  focusOpener = document.activeElement;
  sheet.value = name;
  item.value = target ?? null;
  if (name === "search") {
    draftKeyword.value = scopedQuery.value.keyword;
    draftWholeVault.value = wholeVault.value;
  }
  void nextTick(() => {
    if (!props.active || sheet.value !== name) return;
    syncVisualViewport();
    dialog.value?.showModal();
    if (name === "search") searchInput.value?.focus();
  });
}

function closeSheet({ restoreFocus = true } = {}) {
  dialog.value?.close();
  sheet.value = "";
  item.value = null;
  if (restoreFocus && focusOpener?.isConnected) focusOpener.focus({ preventScroll: true });
  focusOpener = null;
}

function dispatch(action) {
  const target = item.value;
  closeSheet({ restoreFocus: false });
  emit(action, target);
}

function beginSelection() {
  closeSheet({ restoreFocus: false });
  selecting.value = true;
}

function exitSelection() {
  if (!selecting.value) return;
  selecting.value = false;
  emit("clear-selection");
}

const longPress = createPhotoLongPress({
  onLongPress(id) {
    const file = byId.value.get(id);
    if (!file || !props.active || props.selectionBusy || sheet.value) return;
    selecting.value = true;
    emit("select", file, true);
  },
});

function startPress(event, id) {
  if (!event.isPrimary || event.button !== 0) {
    longPress.stop();
    return;
  }
  if (selecting.value || props.selectionBusy) {
    longPress.consumeClick(id);
    return;
  }
  longPress.start(id, event.clientX, event.clientY);
}

function clickFile(file, event) {
  if (longPress.consumeClick(file.id) && event.detail !== 0) return;
  if (!selecting.value) emit("open", file, { items: visible.value });
  else if (!props.selectionBusy) emit("select", file, !props.selectedIds.has(file.id));
}

watch([() => props.active, visible], ([active, entries]) => {
  if (active) emit("active-ids", entries.map(({ id }) => id));
}, { immediate: true });

watch(() => props.active, async (active) => {
  if (!active) {
    rememberPosition();
    restoreId++;
    longPress.stop();
    closeSheet({ restoreFocus: false });
    exitSelection();
    releaseThumbnails();
    return;
  }
  await restorePosition(positions.get(positionKey()));
  observeRows();
});

watch(() => props.files, () => {
  syncThumbnails();
  if (props.active && viewport?.scrollTop) {
    rememberPosition();
    void restorePosition(positions.get(positionKey()));
  }
});

watch(folder, (current) => {
  if (folderId.value && !current) void selectFolder(null);
});

onMounted(() => {
  viewport = root.value?.closest(".haven-screen__content");
  viewport?.addEventListener("scroll", longPress.stop, { passive: true });
  window.visualViewport?.addEventListener("resize", syncVisualViewport);
  window.visualViewport?.addEventListener("scroll", syncVisualViewport);
  document.addEventListener("visibilitychange", handleVisibility);
  observeRows();
});

onBeforeUnmount(() => {
  longPress.stop();
  closeSheet({ restoreFocus: false });
  releaseThumbnails();
  thumbnailController.dispose();
  viewport?.removeEventListener("scroll", longPress.stop);
  window.visualViewport?.removeEventListener("resize", syncVisualViewport);
  window.visualViewport?.removeEventListener("scroll", syncVisualViewport);
  document.removeEventListener("visibilitychange", handleVisibility);
  positions.clear();
  folderQueries.clear();
});
</script>

<template>
  <div ref="root" class="file-home" :data-browser-tab="searchMode ? 'search' : 'files'">
    <header class="file-home__header">
      <h1 :id="active ? 'vault-title' : undefined" :aria-live="selecting ? 'polite' : undefined">{{ heading }}</h1>
    </header>
    <form v-if="searchMode" class="file-home__search" @submit.prevent="applySearch">
      <label for="file-search-keyword">搜索保险库文件名</label>
      <input id="file-search-keyword" v-model="draftKeyword" type="search" enterkeyhint="search"
        placeholder="输入文件名" autocomplete="off">
      <button type="submit" class="file-home__sheet-primary">搜索</button>
    </form>
    <nav v-else class="file-home__path" aria-label="文件位置">
      <button v-if="folder" type="button" class="file-home__back" @click="selectFolder(null)">
        <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m14 5-7 7 7 7"/></svg>保险库
      </button>
      <strong v-else>保险库</strong>
      <span v-if="folder" class="file-home__location" aria-current="location">
        <span class="aperture-corners" aria-hidden="true" />
        {{ folder.name }}
      </span>
      <button type="button" class="file-home__sort" aria-haspopup="dialog" :aria-label="`排序，${sortLabel}`" @click="openSheet('filter')">
        {{ sortLabel }}
      </button>
    </nav>

    <div class="file-home__content" :aria-busy="loading">
      <div v-if="error || (loading && !files.length)" class="file-home__status" :role="error ? 'alert' : 'status'">
        {{ error ? "文件加载失败" : "正在读取文件…" }}
        <p v-if="error">{{ error }}</p>
        <button v-if="error" type="button" @click="emit('retry')">重试</button>
      </div>

      <section v-if="!searchMode && !selecting && !folder && orderedFolders.length && !scopedQuery.keyword" aria-label="文件夹">
        <h2>文件夹 <span>{{ orderedFolders.length }}</span></h2>
        <button
          v-for="entry in orderedFolders" :key="entry.id" type="button" class="file-home__folder"
          :aria-label="`打开文件夹 ${entry.name}`" :aria-describedby="`file-home-folder-count-${entry.id}`"
          :data-folder-id="entry.id" @click="selectFolder(entry.id)"
        >
          <span class="file-home__icon file-home__icon--folder" aria-hidden="true">
            <svg viewBox="0 0 24 24"><path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>
          </span>
          <span class="file-home__row-text"><strong>{{ entry.name }}</strong><small :id="`file-home-folder-count-${entry.id}`">{{ folderCounts[entry.id] ?? 0 }} 项</small></span>
          <span v-if="peeks.has(entry.id)" class="file-home__peek" aria-hidden="true">
            <img v-for="image in peeks.get(entry.id)" :key="image.id" :src="image.source" alt="" draggable="false">
          </span>
          <svg aria-hidden="true" class="file-home__chevron" viewBox="0 0 24 24"><path d="m9 5 7 7-7 7"/></svg>
        </button>
      </section>

      <div v-if="filtering" class="file-home__query">
        <p aria-live="polite">
          <span v-if="scopedQuery.keyword">
            {{ wholeVault || !folder ? "整个保险库" : "当前文件夹" }} · 搜索「{{ scopedQuery.keyword }}」
          </span>
          <span v-if="scopedQuery.favoriteOnly">已收藏</span>
          <span v-if="scopedQuery.type !== 'all'">{{ TYPES.find(([value]) => value === scopedQuery.type)?.[1] }}</span>
          <span v-if="scopedQuery.importRange !== 'all'">{{ DATE_RANGES.find(([value]) => value === scopedQuery.importRange)?.[1] }}导入</span>
        </p>
        <button type="button" aria-label="清除文件筛选条件" @click="clearFilters">清除</button>
      </div>

      <section v-if="visible.length" aria-label="文件列表">
        <h2>{{ scopedQuery.keyword ? "搜索结果" : "文件" }} <span>{{ matched.length }}</span></h2>
        <ul :class="{ 'file-home__grid': viewMode === 'grid' }">
          <li
            v-for="file in visible" :key="file.id" v-observe-file="file.id" :data-file-id="file.id"
            class="file-home__row"
            :class="{ 'file-home__row--selected': selectedIds.has(file.id) }"
          >
            <span v-if="selectedIds.has(file.id)" class="aperture-corners" aria-hidden="true" />
            <button
              type="button" class="file-home__file"
              :aria-label="file.favorite ? `${file.name}，已收藏` : file.name"
              :aria-describedby="`${pageId}-meta-${file.id}`"
              :aria-pressed="selecting ? selectedIds.has(file.id) : undefined"
              :disabled="selecting && selectionBusy"
              @pointerdown="startPress($event, file.id)" @pointermove="longPress.move($event.clientX, $event.clientY)"
              @pointerup="longPress.stop" @pointercancel="longPress.stop" @pointerleave="longPress.stop"
              @contextmenu.prevent @click="clickFile(file, $event)"
            >
              <span class="file-home__icon" aria-hidden="true">
                <img v-if="thumbnailState[file.id]?.url" :src="thumbnailState[file.id].url" alt="" draggable="false">
                <svg v-else-if="fileTypeCategory(file.name) === 'video'" viewBox="0 0 24 24"><rect x="3" y="5" width="18" height="14" rx="2"/><path d="m10 9 5 3-5 3z"/></svg>
                <svg v-else viewBox="0 0 24 24"><path d="M5 3h9l5 5v13H5zM14 3v6h5M8 13h8M8 17h5"/></svg>
              </span>
              <span class="file-home__row-text">
                <span class="file-home__name"><strong>{{ file.name }}</strong>
                  <span v-if="file.favorite" class="file-home__favorite" aria-label="已收藏">★</span>
                </span>
                <span :id="`${pageId}-meta-${file.id}`" class="file-home__meta"><span>{{ fileExtensionLabel(file.name) }}</span><span>{{ formatFileSize(file.size) }}</span><span>{{ formatDate(file.importedAt) }}</span></span>
              </span>
              <span v-if="selecting" class="file-home__selected" aria-hidden="true">
                <svg v-if="selectedIds.has(file.id)" viewBox="0 0 24 24"><path d="m5 12 4 4L19 6"/></svg>
                <span v-else class="file-home__empty-dot" />
              </span>
            </button>
            <button
              v-if="!selecting" type="button" class="file-home__more" :aria-label="`${file.name}的操作`"
              aria-haspopup="dialog" @click="openSheet('file', file)"
            ><svg aria-hidden="true" viewBox="0 0 24 24"><circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/></svg></button>
          </li>
        </ul>
      </section>

      <div v-else-if="!loading && !error" class="file-home__status">
        {{ searchPending ? "输入文件名以搜索保险库" : filtering ? "没有匹配的文件" : "还没有文件" }}
        <button v-if="filtering" type="button" @click="clearFilters">清除条件</button>
      </div>
      <button v-if="matched.length > visible.length" type="button" class="file-home__load-more" @click="loadedCount += PHOTO_PAGE_SIZE">
        显示更多（还有 {{ matched.length - visible.length }} 项）
      </button>
    </div>

    <ApertureTaskDock :active="active">
      <template v-if="selecting">
        <button type="button" :disabled="selectionBusy" @click="exitSelection">取消</button>
        <button type="button" class="aperture-dock__primary" :disabled="selectionBusy || !selectedIds.size" @click="emit('batch-move')">移动</button>
        <button type="button" :disabled="selectionBusy" @click="openSheet('selected')">更多</button>
      </template>
      <template v-else>
        <button v-if="searchMode" type="button" aria-haspopup="dialog" @click="openSheet('filter')">
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 6h16M7 12h10m-7 6h4"/></svg>筛选
        </button>
        <button v-else type="button" aria-haspopup="dialog" @click="openSheet('search')">
          <svg aria-hidden="true" viewBox="0 0 24 24"><circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/></svg>搜索
        </button>
        <button type="button" class="aperture-dock__primary" :disabled="importDisabled || importing" @click="emit('import', folderId)">
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>{{ importing ? "正在导入…" : "导入" }}
        </button>
        <button type="button" aria-haspopup="dialog" @click="openSheet('actions')">
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 6h16M4 12h16M4 18h16M9 4v4m6 2v4m-5 2v4"/></svg>操作
        </button>
      </template>
    </ApertureTaskDock>

    <dialog
      ref="dialog" class="file-home__sheet" :aria-labelledby="`${pageId}-sheet-title`"
      :style="{ '--file-keyboard-offset': `${keyboardOffset}px` }"
      @cancel.prevent="closeSheet()" @click.self="closeSheet()"
    >
      <div class="file-home__sheet-content">
        <div class="file-home__sheet-head">
          <h2 :id="`${pageId}-sheet-title`">{{ sheetTitle }}</h2>
          <button type="button" @click="closeSheet()">取消</button>
        </div>
        <form v-if="sheet === 'search'" class="file-home__search" @submit.prevent="applySearch">
          <label :for="`${pageId}-search`">文件名称</label>
          <input :id="`${pageId}-search`" ref="searchInput" v-model="draftKeyword" type="search" placeholder="搜索文件名" autocomplete="off">
          <label v-if="folder" class="file-home__toggle"><input v-model="draftWholeVault" type="checkbox">搜索整个保险库</label>
          <p role="status">{{ searchHitCount }} 项结果</p>
          <button type="submit" class="file-home__sheet-primary">查看结果</button>
        </form>
        <template v-else-if="sheet === 'actions'">
          <button type="button" class="file-home__sheet-row" @click="dispatch('create-folder')">新建文件夹</button>
          <button type="button" class="file-home__sheet-row" :disabled="!visible.length || selectionBusy" @click="beginSelection">选择</button>
          <button type="button" class="file-home__sheet-row" @click="sheet = 'filter'">筛选与排序</button>
          <button v-if="folder" type="button" class="file-home__sheet-row" @click="selectFolder(null)">返回保险库</button>
          <button v-if="folder" type="button" class="file-home__sheet-row" @click="item = folder; dispatch('rename-folder')">重命名文件夹</button>
          <button v-if="folder" type="button" class="file-home__sheet-row file-home__danger" @click="item = folder; dispatch('delete-folder')">删除文件夹</button>
          <button type="button" class="file-home__sheet-row" @click="dispatch('lock')">锁定保险库</button>
        </template>
        <div v-else-if="sheet === 'filter'" class="file-home__filters">
          <label>文件类型<select :value="scopedQuery.type" @change="applyQueryPatch({ type: $event.target.value })"><option v-for="[id, label] in TYPES" :key="id" :value="id">{{ label }}</option></select></label>
          <label>导入时间<select :value="scopedQuery.importRange" @change="applyQueryPatch({ importRange: $event.target.value })"><option v-for="[id, label] in DATE_RANGES" :key="id" :value="id">{{ label }}</option></select></label>
          <label v-if="orderedFolders.length">
            浏览文件夹
            <select :value="folderId ?? ''" @change="selectFolder($event.target.value || null)">
              <option value="">整个保险库</option>
              <option v-for="entry in orderedFolders" :key="entry.id" :value="entry.id">{{ entry.name }}</option>
            </select>
          </label>
          <label>排序方式<select :value="sortValue" @change="setSort($event.target.value)"><option v-for="[id, label] in SORTS" :key="id" :value="id">{{ label }}</option></select></label>
          <label class="file-home__toggle"><input type="checkbox" :checked="scopedQuery.favoriteOnly" @change="applyQueryPatch({ favoriteOnly: $event.target.checked })">仅显示收藏</label>
          <label>显示方式<select :value="viewMode" @change="setViewMode($event.target.value)">
            <option value="list">列表</option><option value="grid">网格</option>
          </select></label>
          <button type="button" class="file-home__sheet-primary" @click="closeSheet()">完成</button>
        </div>
        <template v-else-if="sheet === 'selected'">
          <button
            type="button" class="file-home__sheet-row" :disabled="selectionBusy || !visible.length"
            @click="closeSheet(); allSelected ? emit('clear-selection') : emit('select-loaded', visible)"
          >{{ allSelected ? "取消全选" : "全选当前已加载项" }}</button>
          <button type="button" class="file-home__sheet-row file-home__danger" :disabled="selectionBusy || !selectedIds.size" @click="dispatch('batch-delete')">删除所选文件</button>
        </template>
        <template v-else-if="sheet === 'file' && item">
          <button
            v-for="[action, label] in FILE_ACTIONS" :key="action" type="button" class="file-home__sheet-row"
            :class="{ 'file-home__danger': action === 'delete' }" @click="dispatch(action)"
          >{{ action === "favorite" && item.favorite ? "取消收藏" : label }}</button>
        </template>
      </div>
    </dialog>
  </div>
</template>
