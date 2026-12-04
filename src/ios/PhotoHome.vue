<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { fileTypeCategory } from "../lib/fileFormat.js";
import { createThumbnailController } from "../lib/thumbnailController.js";
import { previewThumbnail } from "../lib/vaultClient.js";
import { createPhotoLongPress, derivePhotoHome, PHOTO_PAGE_SIZE } from "./photoHomeModel.js";
import "./photoHome.css";

const props = defineProps({
  active: Boolean,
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
  "import", "search", "retry", "lock", "open", "select", "select-loaded",
  "clear-selection", "batch-move", "batch-delete", "favorite", "details",
  "rename", "move", "export", "delete", "active-ids", "create-folder",
  "rename-folder", "delete-folder",
]);

const MEDIA = [["all", "全部"], ["photo", "照片"], ["video", "视频"]];
const RANGES = [["all", "全部时间"], ["month", "本月"], ["year", "今年"], ["prior", "去年"]];
const DEFAULT_FILTER = Object.freeze({ kind: "all", range: "all", favoriteOnly: false, folderId: null });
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
const sheet = ref("");
const itemId = ref(null);
const thumbnailState = ref({});
const keyboardOffset = ref(0);

const timeline = computed(() => derivePhotoHome(props.files, filters.value, loadedCount.value, now.value));
const folder = computed(() => props.folders.find(({ id }) => id === filters.value.folderId));
const selectedItem = computed(() => props.files.find(({ id }) => id === itemId.value));
const selectedCount = computed(() => props.selectedIds.size);
const allLoadedSelected = computed(() =>
  timeline.value.items.length > 0 && timeline.value.items.every(({ id }) => props.selectedIds.has(id))
);
const filterSummary = computed(() => [
  filters.value.kind !== "all" && MEDIA.find(([value]) => value === filters.value.kind)?.[1],
  filters.value.range !== "all" && RANGES.find(([value]) => value === filters.value.range)?.[1],
].filter(Boolean).join(" · "));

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
  const { kind, range, favoriteOnly, folderId } = filters.value;
  return JSON.stringify([kind, range, favoriteOnly, folderId]);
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
  if (!selecting.value) emit("open", file);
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
  if (file) itemId.value = file.id;
  void nextTick(() => {
    if (!props.active || sheet.value !== name) return;
    syncVisualViewport();
    dialog.value?.showModal();
  });
}

function closeSheet() {
  dialog.value?.close();
  sheet.value = "";
  itemId.value = null;
}

function applyFilters() {
  closeSheet();
  changeFilters(draft.value);
}

function selectFolder(folderId) {
  closeSheet();
  changeFilters({ folderId });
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
  if (filters.value.folderId && !folder.value) changeFilters({ folderId: null });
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
      <div class="photo-home__mast">
        <span class="photo-home__brand">
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 11 12 4l8 7v8a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1zM9 11v6m6-6v6m-6-3h6"/></svg>
          HAVEN
        </span>
        <div class="photo-home__mast-actions">
          <button v-if="!selecting" type="button" class="photo-home__quiet" aria-label="锁定保险库" @click="emit('lock')">
            <svg aria-hidden="true" viewBox="0 0 24 24"><rect x="5" y="10" width="14" height="10" rx="2"/><path d="M8 10V7a4 4 0 1 1 8 0v3m-4 3v3"/></svg>
          </button>
          <button v-if="selecting" type="button" :disabled="selectionBusy" @click="exitSelection">完成</button>
          <button v-else type="button" :disabled="!timeline.items.length" @click="selecting = true">选择</button>
        </div>
      </div>
      <div class="photo-home__heading">
        <h1 :id="active ? 'vault-title' : undefined" :aria-live="selecting ? 'polite' : undefined">
          {{ selecting ? `已选 ${selectedCount} 项` : "照片" }}
        </h1>
        <button
          v-if="!selecting"
          type="button"
          class="photo-home__import"
          :disabled="importDisabled || importing"
          aria-label="从相册导入"
          @click="emit('import')"
        >
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>
          {{ importing ? "正在导入…" : "导入" }}
        </button>
      </div>
      <p class="photo-home__order">
        按导入时间 · 最新优先
        <span v-if="filterSummary"> · {{ filterSummary }}</span>
        <span v-if="folder"> · {{ folder.name }}</span>
      </p>
      <div v-if="!selecting" class="photo-home__tools" aria-label="照片工具">
        <button
          type="button"
          class="photo-home__tool photo-home__tool--primary"
          aria-haspopup="dialog"
          :aria-pressed="Boolean(filterSummary)"
          @click="openSheet('filter')"
        ><svg aria-hidden="true" viewBox="0 0 24 24"><path d="M4 6h16M4 12h16M4 18h16M9 4v4m6 2v4m-5 2v4"/></svg>筛选</button>
        <button type="button" class="photo-home__tool photo-home__tool--primary" @click="emit('search')">
          <svg aria-hidden="true" viewBox="0 0 24 24"><circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/></svg>搜索
        </button>
        <div class="photo-home__secondary">
          <button type="button" class="photo-home__tool photo-home__quiet" :aria-pressed="filters.favoriteOnly" @click="changeFilters({ favoriteOnly: !filters.favoriteOnly })">
            <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-2.9-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"/></svg>收藏
          </button>
          <button type="button" class="photo-home__tool photo-home__quiet" aria-haspopup="dialog" @click="openSheet('folders')">
            <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>文件夹
          </button>
        </div>
      </div>
    </header>

    <div class="photo-home__content" :aria-busy="loading">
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
        <strong>{{ files.length ? "没有匹配的照片与视频" : "还没有照片与视频" }}</strong>
        <button v-if="files.length" type="button" class="photo-home__tool--primary" @click="changeFilters(DEFAULT_FILTER)">清除条件</button>
        <button v-else type="button" class="photo-home__import" :disabled="importDisabled || importing" @click="emit('import')">{{ importing ? "正在导入…" : "从相册导入" }}</button>
      </div>
      <section v-for="year in timeline.years" :key="year.key" class="photo-home__year-group">
        <h2 class="photo-home__year">
          {{ year.label }} <small v-if="year.key !== 'unknown'">年</small>
        </h2>
        <section v-for="month in year.months" :key="month.key" class="photo-home__month-group">
          <div class="photo-home__month">
            <h3 v-if="month.label">{{ month.label }}</h3>
            <span>{{ month.items.length }} 项</span>
          </div>
          <div class="photo-home__grid">
            <article
              v-for="file in month.items"
              :key="file.id"
              v-observe-photo="file"
              class="photo-home__cell"
              :class="{ 'photo-home__cell--selected': selectedIds.has(file.id), 'photo-home__cell--new': highlighted.has(file.id) }"
              :data-photo-id="file.id"
            >
              <button
                type="button"
                class="photo-home__tile"
                :aria-label="file.name + (fileTypeCategory(file.name) === 'video' ? '，视频' : '')"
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
                <span v-if="selecting" class="photo-home__check" aria-hidden="true">
                  <svg v-if="selectedIds.has(file.id)" viewBox="0 0 24 24"><path d="m5 12 4 4L19 6"/></svg>
                </span>
              </button>
              <button
                v-if="!selecting"
                type="button"
                class="photo-home__more"
                :aria-label="`${file.name}的操作`"
                aria-haspopup="dialog"
                @click="openSheet('file', file)"
              >
                <span aria-hidden="true"><svg viewBox="0 0 24 24"><circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/></svg></span>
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

    <div v-if="selecting" class="photo-home__selection" aria-label="批量操作">
      <button type="button" :disabled="selectionBusy || !timeline.items.length" @click="allLoadedSelected ? emit('clear-selection') : emit('select-loaded', timeline.items)">
        {{ allLoadedSelected ? "取消全选" : "全选当前已加载项" }}
      </button>
      <button type="button" :disabled="selectionBusy || !selectedCount" @click="emit('batch-move')">移动</button>
      <button type="button" class="photo-home__danger" :disabled="selectionBusy || !selectedCount" @click="emit('batch-delete')">删除</button>
    </div>

    <dialog
      ref="dialog"
      class="photo-home__sheet"
      aria-labelledby="photo-home-sheet-title"
      :style="{ '--photo-keyboard-offset': keyboardOffset + 'px' }"
      @cancel.prevent="closeSheet"
      @click.self="closeSheet"
    >
      <div class="photo-home__sheet-inner">
        <div class="photo-home__sheet-head">
          <h2 id="photo-home-sheet-title">{{ sheet === "filter" ? "筛选照片" : sheet === "folders" ? "文件夹" : selectedItem?.name }}</h2>
          <button type="button" class="photo-home__quiet" autofocus @click="closeSheet">取消</button>
        </div>
        <template v-if="sheet === 'filter'">
          <fieldset>
            <legend>媒体类型</legend>
            <div class="photo-home__choices">
              <label v-for="[value, label] in MEDIA" :key="value">
                <input v-model="draft.kind" type="radio" name="photo-kind" :value="value">{{ label }}
              </label>
            </div>
          </fieldset>
          <fieldset>
            <legend>导入时间</legend>
            <div class="photo-home__choices">
              <label v-for="[value, label] in RANGES" :key="value">
                <input v-model="draft.range" type="radio" name="photo-range" :value="value">{{ label }}
              </label>
            </div>
          </fieldset>
          <div class="photo-home__sheet-foot">
            <button type="button" class="photo-home__quiet" @click="draft.kind = 'all'; draft.range = 'all'">重置</button>
            <button type="button" class="photo-home__import" @click="applyFilters">应用筛选</button>
          </div>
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
