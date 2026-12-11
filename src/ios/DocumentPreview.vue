<script setup>
import { computed, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { closeOfficePreview, normalizeError, openOfficePreview, previewDocument, previewWorkbook } from "../lib/vaultClient.js";
import {
  decodeDocument, DocumentFormatError, documentPreviewType, isOfficeDocument, pageDocument, prettyJson, prettyXml,
  readCsv, readMarkdown, readRtf,
} from "./documentPreview.js";

const props = defineProps({ item: { type: Object, required: true } });
const emit = defineEmits(["locked", "export"]);
const type = computed(() => documentPreviewType(props.item.name));
const office = computed(() => isOfficeDocument(type.value) && type.value !== "xlsx");
const state = shallowRef({ status: "idle" });
const page = ref(0);
const sheetIndex = ref(0);
const viewport = ref(null);
const sheetRows = computed(() => state.value.sheets?.[sheetIndex.value]?.rows);
const pageCount = computed(() => state.value.pages?.length ?? Math.ceil((sheetRows.value?.length ?? state.value.rows?.length ?? 0) / 30));
const tableRows = computed(() => {
  const start = page.value * 30;
  if (sheetRows.value) return sheetRows.value.slice(start, start + 30);
  return state.value.rows?.slice(start, start + 30).map((cells, index) => ({ cells, number: start + index + 1 }));
});
const sheetColumns = computed(() => {
  const count = sheetRows.value?.reduce((number, row) => Math.max(number, row.cells.length), 0) ?? 0;
  return Array.from({ length: count }, (_, index) => index < 26
    ? String.fromCharCode(65 + index) : "A" + String.fromCharCode(65 + index - 26));
});
let request = 0;
let requestedOffice = false;

function release() {
  request += 1;
  state.value = { status: "idle" };
  page.value = 0;
  sheetIndex.value = 0;
  if (requestedOffice) void closeOfficePreview().catch(() => {});
  requestedOffice = false;
}

function fail(error) {
  const normalized = normalizeError(error);
  if (normalized.code === "NOT_UNLOCKED") emit("locked");
  const message = error instanceof DocumentFormatError ? error.message : normalized.message;
  state.value = { status: "error", message: message || "无法读取此文档。" };
}

async function loadText() {
  const ticket = ++request;
  state.value = { status: "loading" };
  let bytes;
  try {
    if (type.value === "xlsx") {
      const workbook = await previewWorkbook(props.item.id);
      if (ticket === request) state.value = { status: "ready", ...workbook };
      return;
    }
    const raw = await previewDocument(props.item.id);
    bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw);
    if (ticket !== request) return;
    let content = decodeDocument(bytes);
    switch (type.value) {
      case "csv":
        state.value = { status: "ready", ...readCsv(content) };
        return;
      case "md":
      case "markdown":
        state.value = { status: "ready", ...readMarkdown(content) };
        return;
      case "json":
        content = prettyJson(content);
        break;
      case "xml":
        content = prettyXml(content);
        break;
      case "rtf":
        content = readRtf(content);
        break;
      default:
        break;
    }
    state.value = { status: "ready", pages: pageDocument(content) };
  } catch (error) {
    if (ticket === request) fail(error);
  } finally {
    bytes?.fill(0);
  }
}

async function showOffice() {
  if (state.value.status === "loading") return;
  const ticket = ++request;
  requestedOffice = true;
  state.value = { status: "loading" };
  try {
    await openOfficePreview(props.item.id);
    if (ticket === request) state.value = { status: "idle" };
  } catch (error) {
    if (ticket === request) fail(error);
  }
}

function changePage(delta) {
  page.value += delta;
  viewport.value?.scrollTo({ top: 0, left: 0 });
}

function selectSheet(index) {
  sheetIndex.value = index;
  page.value = 0;
  viewport.value?.scrollTo({ top: 0, left: 0 });
}

watch(() => [props.item.id, props.item.name], () => {
  release();
  if (!office.value) void loadText();
}, { immediate: true });

onBeforeUnmount(release);
</script>

<template>
  <section ref="viewport" class="document-preview" aria-label="文档内容" tabindex="0">
    <p v-if="state.status === 'loading'" class="document-preview__notice" role="status">正在打开文档…</p>
    <div v-else-if="state.status === 'error'" class="document-preview__notice">
      <p role="alert">{{ state.message }}</p>
      <button type="button" @click="office ? showOffice() : loadText()">重试</button>
      <button type="button" @click="emit('export')">导出文件</button>
    </div>
    <div v-else-if="office" class="document-preview__notice">
      <button type="button" @click="showOffice">打开系统预览</button>
    </div>
    <template v-else-if="state.status === 'ready'">
      <div v-if="state.sheets" class="document-preview__sheets" role="group" aria-label="工作表">
        <button v-for="(sheet, index) in state.sheets" :key="index" type="button"
          :aria-pressed="index === sheetIndex" @click="selectSheet(index)">{{ sheet.name }}</button>
      </div>
      <p v-if="state.truncated" class="document-preview__limit" role="status">预览仅显示部分内容。可导出文件查看完整文档。</p>
      <nav v-if="pageCount > 1" class="document-preview__pager" aria-label="文档翻页">
        <button type="button" :disabled="page <= 0" @click="changePage(-1)">上一页</button>
        <span aria-live="polite">{{ page + 1 }} / {{ pageCount }}</span>
        <button type="button" :disabled="page >= pageCount - 1" @click="changePage(1)">下一页</button>
      </nav>
      <table v-if="tableRows?.length" :aria-label="sheetRows ? '工作表数据' : 'CSV 数据'" class="document-preview__table">
        <thead v-if="sheetColumns.length">
          <tr>
            <th scope="col">行</th>
            <th v-for="heading in sheetColumns" :key="heading" scope="col">{{ heading }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="row in tableRows" :key="row.number">
            <th scope="row">{{ row.number }}</th>
            <td v-for="column in (sheetRows ? sheetColumns.length : row.cells.length)" :key="column">{{ row.cells[column - 1] }}</td>
          </tr>
        </tbody>
      </table>
      <article v-else-if="state.blocks?.length" class="document-preview__markdown">
        <template v-for="(block, index) in state.blocks" :key="index">
          <component :is="'h' + block.level" v-if="block.kind === 'heading'">{{ block.text }}</component>
          <pre v-else-if="block.kind === 'code'">{{ block.text }}</pre>
          <blockquote v-else-if="block.kind === 'quote'">{{ block.text }}</blockquote>
          <p v-else :class="{ 'document-preview__bullet': block.kind === 'bullet' }">{{ block.text }}</p>
        </template>
      </article>
      <pre v-else-if="state.pages?.length" class="document-preview__text">{{ state.pages[page] }}</pre>
      <p v-else class="document-preview__notice">此文档没有可显示的内容。</p>
    </template>
  </section>
</template>

<style scoped>
.document-preview {
  inline-size: min(100%, 54rem);
  block-size: 100%;
  box-sizing: border-box;
  overflow: auto;
  padding: 12px max(14px, env(safe-area-inset-right)) 16px max(14px, env(safe-area-inset-left));
  color: var(--viewer-text);
  overscroll-behavior: contain;
}
.document-preview p { margin: 0 0 .8em; }
.document-preview__notice { max-inline-size: 32rem; margin: 1rem auto; text-align: center; }
.document-preview__notice button, .document-preview__pager button { color: var(--viewer-accent); }
.document-preview__notice button { border: 1px solid var(--viewer-line); border-radius: 8px; margin: .25rem; }
.document-preview__pager { display: flex; align-items: center; justify-content: space-between; gap: .5rem; margin-block-end: 12px; }
.document-preview__limit { color: var(--viewer-muted); font-size: .875rem; }
.document-preview__sheets { display: flex; gap: 6px; overflow: auto; margin-block-end: 12px; }
.document-preview__sheets button { border: 1px solid var(--viewer-line); border-radius: 8px; white-space: nowrap; }
.document-preview__sheets button[aria-pressed="true"] { color: var(--viewer-accent); background: var(--viewer-surface); }
.document-preview pre { max-inline-size: 100%; margin-block: 0 .75em; white-space: pre-wrap; overflow-wrap: anywhere; font-size: .95rem; }
.document-preview__text { font-family: ui-monospace, monospace; }
.document-preview__table { border-collapse: collapse; font-variant-numeric: tabular-nums; }
.document-preview__table th, .document-preview__table td { border: 1px solid var(--viewer-line); padding: 8px 10px; text-align: start; }
.document-preview__table th { color: var(--viewer-muted); background: var(--viewer-surface); }
.document-preview__table td { min-inline-size: 4rem; max-inline-size: 32ch; overflow-wrap: anywhere; white-space: pre-wrap; }
.document-preview__markdown { overflow-wrap: anywhere; line-height: 1.55; }
.document-preview__markdown h1, .document-preview__markdown h2, .document-preview__markdown h3 { line-height: 1.2; }
.document-preview__markdown blockquote, .document-preview__markdown pre { border-inline-start: 3px solid var(--viewer-line); padding-inline: .75rem; }
.document-preview__bullet { display: list-item; margin-inline-start: 1.4em !important; }
</style>
