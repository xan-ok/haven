<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import ApertureTaskDock from "./ApertureTaskDock.vue";
import { fileTypeCategory } from "../lib/fileFormat.js";
import { normalizeKeyword } from "../lib/fileBrowser.js";
import { createThumbnailController } from "../lib/thumbnailController.js";
import { previewThumbnail } from "../lib/vaultClient.js";
import { createPhotoLongPress, derivePhotoHome, PHOTO_PAGE_SIZE } from "./photoHomeModel.js";
import "./photoHome.css";

const props = defineProps({
  active: Boolean,
  pauseThumbnails: Boolean,
  files: { type: Array, required: true },
  folders: { type: Array, required: true },
  loading: Boolean,
  error: { type: String, default: "" },
  importing: Boolean,
  importDisabled: Boolean,
  durations: { type: Map, required: true },
  selectedIds: { type: Set, required: true },
  highlighted: { type: Set, default: () => new Set() },
  selectionBusy: Boolean,
});

const emit = defineEmits([
  "import", "retry", "lock", "open", "select", "select-loaded",
  "clear-selection", "batch-move", "batch-delete", "favorite", "details",
  "rename", "move", "export", "delete", "active-ids", "create-folder",
  "rename-folder", "delete-folder",
]);

const MEDIA = [["all", "全部"], ["photo", "照片"], ["video", "视频"]];
const RANGES = [["all", "全部时间"], ["month", "本月"], ["year", "今年"], ["prior", "去年"]];
const DEFAULT_FILTER = Object.freeze({
  kind: "all", range: "all", favoriteOnly: false, folderId: null, keyword: "", monthKey: null,
});
const ACTIONS = [
  ["favorite", "收藏"], ["details", "详情"], ["rename", "重命名"],
  ["move", "移动"], ["export", "导出"], ["delete", "删除"],
];

const root = ref(null);
const dialog = ref(null);
const selecting = ref(false);
const loadedCount = ref(PHOTO_PAGE_SIZE);
const now = ref(new Date());
const filters = ref({ ...DEFAULT_FILTER });
const draft = ref({ ...DEFAULT_FILTER });
const searchDraft = ref("");
const searchInput = ref(null);
const sheet = ref("");
const itemId = ref(null);
const filterPicker = ref(null);
const filterOpener = ref(null);

function openFilterPicker(field, event) {
  filterOpener.value = event.currentTarget;
  filterPicker.value = field;
  nextTick(() => dialog.value?.querySelector("#photo-home-sheet-title")?.focus({ preventScroll: true }));
}

function closeFilterPicker() {
  filterPicker.value = null;
  const button = filterOpener.value;
  filterOpener.value = null;
  nextTick(() => button?.focus({ preventScroll: true }));
}
const thumbnailState = ref({});
const keyboardOffset = ref(0);

const hasMedia = computed(() => props.files.some(({ name }) => ["image", "video"].includes(fileTypeCategory(name))));
const timeline = computed(() => derivePhotoHome(props.files, filters.value, loadedCount.value, now.value));
const draftMonths = computed(() => derivePhotoHome(props.files, draft.value, 0, now.value).monthIndex);
const folder = computed(() => props.folders.find(({ id }) => id === filters.value.folderId));
const selectedItem = computed(() => props.files.find(({ id }) => id === itemId.value));
const selectedCount = computed(() => props.selectedIds.size);
const singleSelectedItem = computed(() =>
  selectedCount.value === 1 ? props.files.find(({ id }) => props.selectedIds.has(id)) : undefined
);
const allLoadedSelected = computed(() =>
  timeline.value.items.length > 0 && timeline.value.items.every(({ id }) => props.selectedIds.has(id))
);
const filterSummary = computed(() => [
  filters.value.kind !== "all" && MEDIA.find(([value]) => value === filters.value.kind)?.[1],
  filters.value.range !== "all" && RANGES.find(([value]) => value === filters.value.range)?.[1],
  filters.value.favoriteOnly && "收藏",
  folder.value?.name,
].filter(Boolean).join(" · "));
const hasFilters = computed(() => Boolean(filters.value.keyword || filterSummary.value || filters.value.monthKey));
const monthLabel = computed(() =>
  timeline.value.monthIndex.find(({ key }) => key === filters.value.monthKey)?.label
);
const sheetTitle = computed(() => {
  switch (sheet.value) {
    case "filter": return "筛选照片";
    case "folders": return "文件夹";
    case "search": return "搜索照片";
    case "dates": return "时间索引";
    case "selection": return "选择操作";
    case "file": return selectedItem.value?.name;
    default: return "";
  }
});

let viewport;
let observer;
let restoreTicket = 0;
const positions = new Map();
const elements = new Map();
const nearby = new Set();
const requested = new Map();
const thumbnails = createThumbnailController({
  loadBytes: previewThumbnail,
  isImage: name => fileTypeCategory(name) === "image",
  createObjectUrl: blob => URL.createObjectURL(blob),
  revokeObjectUrl: url => URL.revokeObjectURL(url),
  notify: next => { thumbnailState.value = next; },
});

watch(() => props.pauseThumbnails, (paused) => {
  if (paused) thumbnails.pause();
  else thumbnails.resume();
}, { immediate: true, flush: "sync" });
defineExpose({ waitForThumbnailReads: thumbnails.whenIdle });

function syncThumbnails() {
  if (!props.active || document.hidden) return;
  for (const [id, name] of requested) {
    if (nearby.has(id) && elements.get(id)?.file.name === name) continue;
    requested.delete(id);
    thumbnails.release(id);
  }
  for (const id of nearby) {
    const file = elements.get(id)?.file;
    if (!file || requested.has(id) || fileTypeCategory(file.name) !== "image") continue;
    requested.set(id, file.name);
    thumbnails.request(file);
  }
}

function observeTiles() {
  if (!props.active || document.hidden || !viewport || observer) return;
  const next = new IntersectionObserver(entries => {
    if (!props.active || observer !== next) return;
    for (const entry of entries) {
      const id = entry.target.dataset.photoId;
      if (elements.get(id)?.element !== entry.target) continue;
      if (entry.isIntersecting) nearby.add(id);
      else nearby.delete(id);
    }
    syncThumbnails();
  }, { root: viewport, rootMargin: "240px 0px" });
  observer = next;
  for (const { element } of elements.values()) observer.observe(element);
}

function releaseThumbnails() {
  observer?.disconnect();
  observer = undefined;
  nearby.clear();
  requested.clear();
  thumbnails.releaseAll();
}

function handleVisibility() {
  if (document.hidden) {
    longPress.stop();
    closeSheet();
    releaseThumbnails();
  } else {
    observeTiles();
  }
}

const vObservePhoto = {
  mounted(element, { value: file }) {
    elements.set(file.id, { element, file });
    observer?.observe(element);
  },
  updated(element, { value: file, oldValue }) {
    if (file === oldValue) return;
    elements.set(file.id, { element, file });
    if (file.name !== oldValue.name) syncThumbnails();
  },
  beforeUnmount(element, { value: file }) {
    observer?.unobserve(element);
    if (elements.get(file.id)?.element !== element) return;
    elements.delete(file.id);
    nearby.delete(file.id);
    if (requested.delete(file.id)) thumbnails.release(file.id);
  },
};

function currentFilterKey() {
  const { kind, range, favoriteOnly, folderId, keyword, monthKey } = filters.value;
  return JSON.stringify([kind, range, favoriteOnly, folderId, keyword, monthKey]);
}

function rememberPosition() {
  if (!viewport) return;
  const top = viewport.getBoundingClientRect().top;
  const end = viewport.getBoundingClientRect().bottom;
  const scrollTop = viewport.scrollTop;
  let anchor;
  if (scrollTop > 1) {
    for (const element of root.value?.querySelectorAll("[data-photo-id]") ?? []) {
      const rect = element.getBoundingClientRect();
      if (rect.bottom > top && rect.top < end) {
        anchor = { id: element.dataset.photoId, offset: rect.top - top };
        break;
      }
    }
  }
  const key = currentFilterKey();
  positions.delete(key);
  positions.set(key, { anchor, scrollTop, loadedCount: loadedCount.value });
  if (positions.size > 32) positions.delete(positions.keys().next().value);
}

async function restorePosition(position) {
  if (!viewport) return;
  const ticket = ++restoreTicket;
  if (position?.anchor) {
    const index = timeline.value.matched.findIndex(({ id }) => id === position.anchor.id);
    if (index >= loadedCount.value) loadedCount.value = Math.ceil((index + 1) / PHOTO_PAGE_SIZE) * PHOTO_PAGE_SIZE;
  }
  await nextTick();
  if (!props.active || ticket !== restoreTicket) return;
  const element = position?.anchor && elements.get(position.anchor.id)?.element;
  if (!element) {
    viewport.scrollTop = position?.scrollTop ?? 0;
    return;
  }
  viewport.scrollTop += element.getBoundingClientRect().top - viewport.getBoundingClientRect().top - position.anchor.offset;
}

function changeFilters(patch) {
  rememberPosition();
  filters.value = { ...filters.value, ...patch };
  now.value = new Date();
  const position = positions.get(currentFilterKey());
  loadedCount.value = position?.loadedCount ?? PHOTO_PAGE_SIZE;
  void restorePosition(position);
}

function exitSelection() {
  selecting.value = false;
  emit("clear-selection");
}

const longPress = createPhotoLongPress({
  onLongPress(id) {
    if (props.selectionBusy || sheet.value || !props.active) return;
    const file = elements.get(id)?.file;
    if (!file) return;
    selecting.value = true;
    emit("select", file, true);
  },
});

function startPress(event, id) {
  if (!event.isPrimary || event.button !== 0 || selecting.value || props.selectionBusy) {
    longPress.stop();
    // A new gesture during selection can follow a long press that didn't
    // synthesize a click (for example, WebKit cancelled it after a scroll).
    if (event.isPrimary && event.button === 0) longPress.consumeClick(id);
    return;
  }
  longPress.start(id, event.clientX, event.clientY);
}

function movePress(event) {
  longPress.move(event.clientX, event.clientY);
}

function clickPhoto(file, event) {
  if (longPress.consumeClick(file.id) && event.detail !== 0) return;
  if (!selecting.value) emit("open", file, { items: timeline.value.items });
  else if (!props.selectionBusy) emit("select", file, !props.selectedIds.has(file.id));
}

function durationLabel(id) {
  const duration = props.durations.get(id);
  if (!Number.isFinite(duration) || duration <= 0) return "";
  const seconds = Math.floor(duration);
  const tail = String(seconds % 60).padStart(2, "0");
  if (seconds < 3600) return `${Math.floor(seconds / 60)}:${tail}`;
  return `${Math.floor(seconds / 3600)}:${String(Math.floor(seconds / 60) % 60).padStart(2, "0")}:${tail}`;
}

function syncVisualViewport() {
  const visual = window.visualViewport;
  keyboardOffset.value = visual ? Math.max(0, window.innerHeight - visual.height - visual.offsetTop) : 0;
}

function openSheet(name, file) {
  if (!props.active || dialog.value?.open) return;
  longPress.stop();
  sheet.value = name;
  if (name === "filter") draft.value = { ...filters.value };
  if (name === "search") searchDraft.value = filters.value.keyword;
  if (file) itemId.value = file.id;
  void nextTick(() => {
    if (!props.active || sheet.value !== name) return;
    syncVisualViewport();
    dialog.value?.showModal();
    if (name === "search") searchInput.value?.focus();
  });
}

function closeSheet() {
  filterOpener.value = null;
  dialog.value?.close();
  filterPicker.value = null;
  sheet.value = "";
  itemId.value = null;
}

function applyFilters() {
  closeSheet();
  const monthKey = draftMonths.value.some(({ key }) => key === draft.value.monthKey) ? draft.value.monthKey : null;
  changeFilters({ ...draft.value, monthKey });
}

function applySearch(keyword) {
  closeSheet();
  changeFilters({ keyword: normalizeKeyword(keyword), monthKey: null });
}

async function jumpToMonth(date) {
  closeSheet();
  if (!viewport) return;
  const ticket = ++restoreTicket;
  if (filters.value.monthKey) {
    rememberPosition();
    filters.value = { ...filters.value, monthKey: null };
  }
  if (date.index >= loadedCount.value) {
    loadedCount.value = Math.ceil((date.index + 1) / PHOTO_PAGE_SIZE) * PHOTO_PAGE_SIZE;
  }
  await nextTick();
  if (!props.active || ticket !== restoreTicket) return;
  const header = elements.get(date.firstId)?.element.closest(".photo-home__month-group")
    ?.querySelector(".photo-home__month");
  if (!header) return;
  // The heading may already be sticky. The section always marks its natural start.
  const section = header.parentElement.getBoundingClientRect();
  const bounds = viewport.getBoundingClientRect();
  const safeTop = Number.parseFloat(getComputedStyle(root.value).scrollMarginTop) || 0;
  const top = viewport.scrollTop + section.top - bounds.top - safeTop;
  const behavior = window.matchMedia("(prefers-reduced-motion: reduce)").matches
    || Math.abs(viewport.scrollTop - top) > bounds.height * 2 ? "auto" : "smooth";
  viewport.scrollTo({ top, behavior });
  header.focus({ preventScroll: true });
}

function selectFolder(folderId) {
  closeSheet();
  changeFilters({ folderId, monthKey: null });
}

function fileAction(action) {
  const file = selectedItem.value;
  closeSheet();
  if (file) emit(action, file);
}

function folderAction(action, folder) {
  closeSheet();
  emit(action, folder);
}

function choosePhotos() {
  closeSheet();
  selecting.value = true;
}

function deleteSelection() {
  closeSheet();
  emit("batch-delete");
}

watch(() => [props.active, timeline.value.items], ([active, items]) => {
  if (active) emit("active-ids", items.map(({ id }) => id));
}, { immediate: true });

watch(() => props.active, async active => {
  if (!active) {
    rememberPosition();
    restoreTicket++;
    longPress.stop();
    closeSheet();
    exitSelection();
    releaseThumbnails();
    return;
  }
  now.value = new Date();
  await restorePosition(positions.get(currentFilterKey()));
  observeTiles();
});

watch(() => props.files, () => {
  if (!props.active || !viewport?.scrollTop) return;
  rememberPosition();
  void restorePosition(positions.get(currentFilterKey()));
});

watch(() => props.folders, () => {
  if (filters.value.folderId && !folder.value) changeFilters({ folderId: null, monthKey: null });
});

watch(() => props.selectionBusy, (busy, wasBusy) => {
  if (wasBusy && !busy && selecting.value && !selectedCount.value) exitSelection();
});

onMounted(() => {
  viewport = root.value?.closest(".haven-screen__content");
  viewport?.addEventListener("scroll", longPress.stop, { passive: true });
  window.visualViewport?.addEventListener("resize", syncVisualViewport);
  window.visualViewport?.addEventListener("scroll", syncVisualViewport);
  document.addEventListener("visibilitychange", handleVisibility);
  observeTiles();
});

onBeforeUnmount(() => {
  restoreTicket++;
  viewport?.removeEventListener("scroll", longPress.stop);
  window.visualViewport?.removeEventListener("resize", syncVisualViewport);
  window.visualViewport?.removeEventListener("scroll", syncVisualViewport);
  document.removeEventListener("visibilitychange", handleVisibility);
  longPress.stop();
  closeSheet();
  observer?.disconnect();
  thumbnails.dispose();
  positions.clear();
});
</script>

<template>
  <div ref="root" class="photo-home">
    <header class="photo-home__header">
      <div class="photo-home__heading">
        <h1 :id="active ? 'vault-title' : undefined" tabindex="-1" :aria-live="selecting ? 'polite' : undefined">
          {{ selecting ? `已选 ${selectedCount} 项` : "照片" }}
        </h1>
      </div>
      <div v-if="hasFilters" class="photo-home__query photo-home__query-bar">
        <p aria-live="polite">
          <span v-if="filters.keyword">搜索「{{ filters.keyword }}」</span>
          <span v-if="filterSummary">{{ filterSummary }}</span>
          <span v-if="monthLabel">{{ monthLabel }}</span>
        </p>
        <button type="button" aria-label="清除照片筛选条件" @click="changeFilters(DEFAULT_FILTER)">清除</button>
      </div>
    </header>

    <div class="photo-home__content" :aria-busy="loading">
      <p v-if="!timeline.items.length" class="photo-home__query">按导入时间</p>
      <div v-if="error" class="photo-home__state" role="alert">
        <strong>照片加载失败</strong>
        <p>{{ error }}</p>
        <button type="button" class="photo-home__tool--primary" :disabled="loading" @click="emit('retry')">重试</button>
      </div>
      <template v-if="loading && !timeline.items.length && !error">
        <p class="photo-home__quiet" role="status">正在读取照片…</p>
        <div class="photo-home__grid" aria-hidden="true">
          <span v-for="index in 9" :key="index" class="photo-home__placeholder" />
        </div>
      </template>
      <div v-else-if="!timeline.items.length && !error" class="photo-home__state">
        <svg aria-hidden="true" viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="m3 16 5-5 4 4 3-3 6 6"/><circle cx="15.5" cy="8.5" r="1"/></svg>
        <strong>{{ hasMedia ? "没有匹配的照片与视频" : "还没有照片与视频" }}</strong>
        <button v-if="hasMedia && hasFilters" type="button" class="photo-home__tool--primary" @click="changeFilters(DEFAULT_FILTER)">清除条件</button>
        <button v-else type="button" class="photo-home__tool--primary" :disabled="importDisabled || importing" @click="emit('import')">导入照片或视频</button>
      </div>
      <section v-for="(year, index) in timeline.years" :key="year.key" class="photo-home__year-group">
        <div class="photo-home__year-band">
          <h2 class="photo-home__year">{{ year.label }}</h2>
          <small v-if="index === 0" class="photo-home__order">按导入时间</small>
          <button v-if="index === 0 && !selecting" type="button" class="photo-home__date-index"
            aria-haspopup="dialog" @click="openSheet('dates')">
            <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m6 9 6 6 6-6"/></svg>时间索引
          </button>
        </div>
        <section v-for="month in year.months" :key="month.key" class="photo-home__month-group">
          <div class="photo-home__month" tabindex="-1">
            <h3 v-if="month.label"><small>{{ year.label }} · </small>{{ month.label }}</h3>
            <h3 v-else>日期未知</h3>
            <span>{{ month.items.length }} 项</span>
          </div>
          <div class="photo-home__grid">
            <article
              v-for="file in month.items"
              :key="file.id"
              v-observe-photo="file"
              class="photo-home__cell"
              :class="{ 'photo-home__cell--selected': selectedIds.has(file.id) }"
              :data-photo-id="file.id"
            >
              <button
                type="button"
                class="photo-home__tile"
                :aria-label="[
                  file.name,
                  fileTypeCategory(file.name) === 'video' ? (durationLabel(file.id) ? `视频 ${durationLabel(file.id)}` : '视频') : '',
                  file.favorite ? '已收藏' : '',
                  highlighted.has(file.id) ? '新导入' : '',
                ].filter(Boolean).join('，')"
                :aria-pressed="selecting ? selectedIds.has(file.id) : undefined"
                @click="clickPhoto(file, $event)"
                @pointerdown="startPress($event, file.id)"
                @pointermove="movePress"
                @pointerup="longPress.stop"
                @pointercancel="longPress.stop"
                @pointerleave="longPress.stop"
                @contextmenu.prevent
              >
                <img v-if="thumbnailState[file.id]?.status === 'ready'" :src="thumbnailState[file.id].url" alt="" draggable="false" decoding="async">
                <svg v-else-if="fileTypeCategory(file.name) === 'image'" aria-hidden="true" class="photo-home__placeholder-icon" viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="m3 16 5-5 4 4 3-3 6 6"/></svg>
                <span v-if="fileTypeCategory(file.name) === 'video'" class="photo-home__video">
                  <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m8 5 11 7-11 7z"/></svg>{{ durationLabel(file.id) }}
                </span>
                <span v-if="file.favorite && !selecting" class="photo-home__favorite" aria-label="已收藏">
                  <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-2.9-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"/></svg>
                </span>
                <span v-if="selectedIds.has(file.id)" class="aperture-corners photo-home__corners" aria-hidden="true"></span>
                <span v-if="highlighted.has(file.id) && !selecting" class="photo-home__new" aria-hidden="true">新</span>
                <span v-if="selecting" class="photo-home__check" aria-hidden="true">
                  <svg v-if="selectedIds.has(file.id)" viewBox="0 0 24 24"><path d="m5 12 4 4L19 6"/></svg>
                </span>
              </button>
            </article>
          </div>
        </section>
      </section>
      <button
        v-if="timeline.total > timeline.items.length"
        type="button"
        class="photo-home__load-more"
        @click="loadedCount += PHOTO_PAGE_SIZE"
      >显示更多（还有 {{ timeline.total - timeline.items.length }} 项）</button>
    </div>

    <ApertureTaskDock :active="active">
      <template v-if="selecting">
        <button type="button" :disabled="selectionBusy" @click="exitSelection">完成</button>
        <button type="button" class="aperture-dock__primary" :disabled="selectionBusy || !selectedCount" @click="emit('batch-move')">移动</button>
        <button type="button" :disabled="selectionBusy" aria-haspopup="dialog" @click="openSheet('selection')">更多</button>
      </template>
      <template v-else>
        <button type="button" aria-haspopup="dialog" :aria-pressed="Boolean(filters.keyword)" @click="openSheet('search')">
          <svg aria-hidden="true" viewBox="0 0 24 24"><circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/></svg>搜索
        </button>
        <button type="button" class="aperture-dock__primary" aria-haspopup="dialog"
          :disabled="importDisabled || importing" @click="emit('import')">
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>{{ importing ? "正在导入…" : "导入" }}
        </button>
        <button type="button" aria-haspopup="dialog" :aria-pressed="Boolean(filterSummary || monthLabel)" @click="openSheet('filter')">
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 6h16M4 12h16M4 18h16M9 4v4m6 2v4m-5 2v4"/></svg>筛选
        </button>
      </template>
    </ApertureTaskDock>

    <dialog
      ref="dialog"
      class="photo-home__sheet"
      aria-labelledby="photo-home-sheet-title"
      :style="{ '--photo-keyboard-offset': keyboardOffset + 'px' }"
      @cancel.prevent="filterPicker ? closeFilterPicker() : closeSheet()"
      @click.self="closeSheet"
    >
      <div class="photo-home__sheet-inner">
        <div class="photo-home__sheet-head">
          <h2 id="photo-home-sheet-title" tabindex="-1" :autofocus="sheet !== 'search'">{{ filterPicker === "folderId" ? "选择文件夹" : filterPicker === "monthKey" ? "选择月份" : sheetTitle }}</h2>
          <button type="button" class="photo-home__quiet ios-touch-focus" @click="filterPicker ? closeFilterPicker() : closeSheet()">取消</button>
        </div>
        <form v-if="sheet === 'search'" class="photo-home__search-form" @submit.prevent="applySearch(searchDraft)">
          <label for="photo-home-keyword">照片或视频名称</label>
          <input id="photo-home-keyword" ref="searchInput" v-model="searchDraft" type="search" enterkeyhint="search" autofocus>
          <div class="photo-home__sheet-foot">
            <button type="button" class="photo-home__quiet" @click="applySearch('')">清除搜索</button>
            <button type="submit" class="photo-home__import">搜索</button>
          </div>
        </form>
        <template v-else-if="sheet === 'dates'">
          <button v-for="date in timeline.monthIndex" :key="date.key" type="button" class="photo-home__sheet-row"
            @click="jumpToMonth(date)">{{ date.label }}</button>
        </template>
        <template v-else-if="sheet === 'filter'">
          <fieldset v-show="!filterPicker">
            <legend>媒体类型</legend>
            <div class="photo-home__choices">
              <label v-for="[value, label] in MEDIA" :key="value">
                <input v-model="draft.kind" type="radio" name="photo-kind" :value="value">{{ label }}
              </label>
            </div>
          </fieldset>
          <fieldset v-show="!filterPicker">
            <legend>导入时间</legend>
            <div class="photo-home__choices">
              <label v-for="[value, label] in RANGES" :key="value">
                <input v-model="draft.range" type="radio" name="photo-range" :value="value">{{ label }}
              </label>
            </div>
          </fieldset>
          <label v-show="!filterPicker" class="photo-home__option">
            <input v-model="draft.favoriteOnly" type="checkbox">仅显示已收藏
          </label>
          <div v-show="!filterPicker" class="photo-home__filter-fields">
            <button type="button" class="photo-home__filter-value" @click="openFilterPicker('folderId', $event)">
              <span>文件夹</span><strong>{{ folders.find(item => item.id === draft.folderId)?.name ?? "全部文件夹" }}</strong><span aria-hidden="true">›</span>
            </button>
            <button type="button" class="photo-home__filter-value" @click="openFilterPicker('monthKey', $event)">
              <span>月份</span><strong>{{ draftMonths.find(date => date.key === draft.monthKey)?.label ?? "全部月份" }}</strong><span aria-hidden="true">›</span>
            </button>
            <div class="photo-home__sheet-foot photo-home__filter-footer">
              <button type="button" class="photo-home__quiet" @click="draft = { ...DEFAULT_FILTER, keyword: filters.keyword }">重置</button>
              <button type="button" class="photo-home__import" @click="applyFilters">应用筛选</button>
            </div>
          </div>
          <div v-if="filterPicker" class="photo-home__filter-values" aria-label="可选项目">
            <button v-for="choice in (filterPicker === 'folderId'
              ? [{ id: null, name: '全部文件夹' }, ...folders]
              : [{ id: null, name: '全部月份' }, ...draftMonths.map(date => ({ id: date.key, name: date.label }))])"
              :key="choice.id ?? 'all'" type="button" class="photo-home__sheet-row photo-home__filter-value"
              :aria-pressed="draft[filterPicker] === choice.id"
              @click="draft[filterPicker] = choice.id; closeFilterPicker()">
              <strong>{{ choice.name }}</strong><span v-if="draft[filterPicker] === choice.id" aria-hidden="true">✓</span>
            </button>
          </div>
          <button v-show="!filterPicker" type="button" class="photo-home__sheet-row" @click="closeSheet(); openSheet('folders')">管理文件夹</button>
          <button v-show="!filterPicker" type="button" class="photo-home__sheet-row" :disabled="selectionBusy || !timeline.items.length" @click="choosePhotos">选择照片</button>
          <button v-show="!filterPicker" type="button" class="photo-home__sheet-row" @click="closeSheet(); emit('lock')">锁定保险库</button>
        </template>
        <template v-else-if="sheet === 'folders'">
          <button type="button" class="photo-home__sheet-row" :aria-pressed="!filters.folderId" @click="selectFolder(null)">全部文件夹</button>
          <div v-for="item in folders" :key="item.id" class="photo-home__folder">
            <button type="button" :aria-pressed="filters.folderId === item.id" @click="selectFolder(item.id)">{{ item.name }}</button>
            <button type="button" class="photo-home__quiet" :aria-label="`重命名文件夹 ${item.name}`" @click="folderAction('rename-folder', item)">改名</button>
            <button type="button" class="photo-home__danger" :aria-label="`删除文件夹 ${item.name}`" @click="folderAction('delete-folder', item)">删除</button>
          </div>
          <button type="button" class="photo-home__sheet-row" @click="folderAction('create-folder')">新建文件夹</button>
        </template>
        <template v-else-if="sheet === 'selection'">
          <button type="button" class="photo-home__sheet-row" :disabled="selectionBusy || !timeline.items.length"
            @click="closeSheet(); allLoadedSelected ? emit('clear-selection') : emit('select-loaded', timeline.items)">
            {{ allLoadedSelected ? "取消全选" : "全选当前已加载项" }}
          </button>
          <button v-if="singleSelectedItem" type="button" class="photo-home__sheet-row"
            @click="closeSheet(); openSheet('file', singleSelectedItem)">单项操作</button>
          <button type="button" class="photo-home__sheet-row photo-home__danger"
            :disabled="selectionBusy || !selectedCount" @click="deleteSelection">删除所选项目</button>
        </template>
        <template v-else-if="sheet === 'file' && selectedItem">
          <button
            v-for="[action, label] in ACTIONS"
            :key="action"
            type="button"
            class="photo-home__sheet-row"
            :class="{ 'photo-home__danger': action === 'delete' }"
            @click="fileAction(action)"
          >{{ action === "favorite" && selectedItem.favorite ? "取消收藏" : label }}</button>
        </template>
      </div>
    </dialog>
  </div>
</template>
