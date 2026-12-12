<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import PdfPreview from "../components/PdfPreview.vue";
import VideoPreview from "../components/VideoPreview.vue";
import DocumentPreview from "./DocumentPreview.vue";
import { clampPan, fitImage, gestureAction, gestureAxis, zoomAt } from "./viewerGesture.js";
import { createImageDeck } from "./imageDeck.js";
import { previewTypeFor } from "../lib/previewController.js";
import { previewImage } from "../lib/vaultClient.js";
import "./apertureViewer.css";

const props = defineProps({
  item: { type: Object, required: true },
  kind: { type: String, required: true },
  state: { type: Object, required: true },
  index: { type: Number, required: true },
  count: { type: Number, required: true },
  adjacent: { type: Object, required: true },
  sourceRect: { type: Object, default: null },
  busyFavorite: Boolean,
});
const emit = defineEmits(["close", "locked", "step", "retry", "action", "duration"]);

const viewer = ref(null);
const stage = ref(null);
const imagePlane = ref(null);
const picture = ref(null);
const actions = ref(null);
const closeButton = ref(null);
const actionsButton = ref(null);
const showControlsButton = ref(null);
const cornerStart = ref(null);
const cornerEnd = ref(null);
const controls = ref(true);
const closing = ref(false);
const entries = shallowRef(new Map());
const deck = createImageDeck({ loadBytes: previewImage, notify: next => { entries.value = next; } });
const imageError = ref("");
const current = computed(() => entries.value.get(props.item.id));
const state = computed(() => props.kind === "image" ? current.value ?? { status: "loading" } : props.state);
const deckFiles = computed(() => [
  { file: props.adjacent.previous, offset: -1 },
  { file: props.item, offset: 0 },
  { file: props.adjacent.next, offset: 1 },
].filter(({ file }) => previewTypeFor(file?.name)));
const slides = computed(() => deckFiles.value.flatMap(({ file, offset }) => {
  const image = entries.value.get(file.id)?.image;
  return image ? [{ file, offset, image }] : [];
}));
const vDecodedImage = {
  mounted(element, { value }) { element.append(value.element); },
};
const zoom = ref(1);
const panControls = ref(false);
const pan = ref({ x: 0, y: 0 });
const drag = ref({ x: 0, y: 0 });
const frame = ref({ width: 0, height: 0 });
const fitted = computed(() => fitImage(current.value?.image ?? {}, frame.value));
const canZoom = computed(() => props.kind === "image" && state.value.status === "ready" && !!fitted.value.width);
const gestureStyle = computed(() => {
  const progress = Math.min(1, Math.max(0, drag.value.y) / Math.max(1, frame.value.height * .72));
  return { "--viewer-shade": 1 - progress, "--viewer-reveal": Math.min(1, Math.max(0, -drag.value.y) / 96) };
});
const controlsVisible = computed(() => controls.value || !canZoom.value);
function slideStyle({ image, offset }) {
  const size = fitImage(image, frame.value);
  return {
    transform: `translateX(${offset * 100}%)`,
    "--image-width": size.width + "px",
    "--image-height": size.height + "px",
    "--image-transform": offset === 0
      ? `translate(${pan.value.x}px, ${pan.value.y}px) scale(${zoom.value})`
      : "none",
  };
}

let pointer = null;
let tap = null;
let pressTimer = null;
let tapTimer = null;
let resize = null;
let mounted = false;
let entryId = null;
let initialViewport = null;
let entered = false;
let folds = [];
let motion;
let gestureGeneration = 0;

function clearPress() {
  clearTimeout(pressTimer);
  pressTimer = null;
}

function clearTap() {
  clearTimeout(tapTimer);
  tapTimer = null;
  tap = null;
}

function cancelPointer(preserveDrag = false) {
  clearPress();
  const id = pointer?.id;
  pointer = null;
  if (id !== undefined && imagePlane.value?.hasPointerCapture(id)) imagePlane.value.releasePointerCapture(id);
  if (!preserveDrag) drag.value = { x: 0, y: 0 };
}

function cancelInput() {
  gestureGeneration += 1;
  motion?.cancel();
  motion = null;
  cancelPointer();
  clearTap();
}

function measure() {
  if (!stage.value) return;
  const { width, height } = stage.value.getBoundingClientRect();
  if (width === frame.value.width && height === frame.value.height) return;
  cancelInput();
  stopFolds();
  frame.value = { width, height };
  pan.value = clampPan(pan.value, zoom.value, fitted.value, frame.value);
}

function resetMedia() {
  cancelInput();
  zoom.value = 1;
  panControls.value = false;
  pan.value = { x: 0, y: 0 };
  imageError.value = "";
}

watch(() => [props.kind, ...deckFiles.value.map(({ file }) => file.id)], async (_, __, onCleanup) => {
  let active = true;
  onCleanup(() => { active = false; });
  if (props.kind !== "image") {
    deck.clear();
    return;
  }
  const id = props.item.id;
  deck.retain(new Set(deckFiles.value.map(({ file }) => file.id)), id);
  await deck.request(props.item);
  if (!active || id !== props.item.id || closing.value || !current.value?.image) return;
  // Preload only immediate, reasonably sized neighbors, one decode at a time.
  for (const { file, offset } of deckFiles.value) {
    if (!active || id !== props.item.id || closing.value) break;
    if (offset && file.size <= 8 * 1024 * 1024) await deck.request(file, { preload: true });
  }
}, { immediate: true });

watch(() => props.item.id, () => {
  controls.value = true;
  resetMedia();
});

watch(entries, () => {
  if ([...entries.value.values()].some(entry => entry.code === "NOT_UNLOCKED")) {
    deck.clear();
    emit("locked");
  }
});

watch(() => current.value?.image, (image) => {
  if (image && !entered && props.item.id === entryId) {
    entered = true;
    nextTick(() => markAnchor());
  }
});

function focus(target) {
  target?.focus({ preventScroll: true });
}

function toggleControls() {
  controls.value = !controls.value;
  nextTick(() => focus(controls.value ? closeButton.value : showControlsButton.value));
}

function toggleZoom(point = null) {
  if (!canZoom.value) return;
  const rect = stage.value.getBoundingClientRect();
  const center = point
    ? { x: point.x - rect.left - rect.width / 2, y: point.y - rect.top - rect.height / 2 }
    : { x: 0, y: 0 };
  const next = zoom.value === 1 ? 2.5 : 1;
  pan.value = clampPan(zoomAt(center, pan.value, zoom.value, next), next, fitted.value, frame.value);
  zoom.value = next;
  if (next === 1) panControls.value = false;
}

function moveImage(x, y) {
  pan.value = clampPan({ x: pan.value.x + x, y: pan.value.y + y }, zoom.value, fitted.value, frame.value);
}

function reducedMotion() {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

async function settleDrag(action) {
  const generation = ++gestureGeneration;
  const start = drag.value;
  const end = {
    x: action === "next" ? -frame.value.width : action === "previous" ? frame.value.width : 0,
    y: action === "close" ? frame.value.height : 0,
  };
  const duration = action ? 180 : 210;
  if (action === "actions") {
    openActions(Math.max(0, -start.y));
    return;
  }
  if (picture.value && !reducedMotion()) {
    motion = picture.value.animate(
      [start, end].map(({ x, y }) => ({ transform: `translate(${x}px, ${y}px)` })),
      { duration, easing: "cubic-bezier(.19,.79,.29,1)", fill: "forwards" },
    );
    drag.value = end;
    try { await motion.finished; } catch { return; }
  }
  if (!mounted || generation !== gestureGeneration) return;
  if (action === "close") {
    closing.value = true;
    viewer.value?.close();
    emit("close");
    return;
  }
  drag.value = { x: 0, y: 0 };
  if (action === "next" || action === "previous") {
    emit("step", action === "next" ? 1 : -1);
    await nextTick();
  }
  if (generation === gestureGeneration) {
    motion?.cancel();
    motion = null;
  }
}

function openActions(reveal = 0) {
  if (!mounted || closing.value) return;
  cancelInput();
  if (!actions.value || actions.value.open) return;
  actions.value.showModal();
  if (reveal && !reducedMotion()) {
    const remaining = Math.max(0, actions.value.offsetHeight - reveal);
    actions.value.animate(
      [{ transform: `translateY(${remaining}px)` }, { transform: "translateY(0)" }],
      { duration: 200, easing: "ease-out" },
    );
  }
}

function closeActions(restoreFocus = true) {
  if (!actions.value?.open) return;
  actions.value.close();
  if (restoreFocus) nextTick(() => focus(controlsVisible.value ? actionsButton.value : showControlsButton.value));
}

function retry() {
  resetMedia();
  closeActions();
  if (props.kind === "image") void deck.request(props.item, { retry: true });
  else emit("retry");
}

function applyAction(action) {
  closeActions(action === "favorite");
  if (action !== "favorite" && viewer.value?.open) viewer.value.close();
  emit("action", action);
}

async function step(delta, swipe = false) {
  const file = delta < 0 ? props.adjacent.previous : props.adjacent.next;
  if (closing.value || motion || !file) return;
  if (props.kind !== "image" || !previewTypeFor(file.name)) {
    cancelInput();
    emit("step", delta);
    return;
  }

  const ticket = ++gestureGeneration;
  imageError.value = "";
  if (!entries.value.get(file.id)?.image) deck.retain(new Set([props.item.id, file.id]), props.item.id);
  const image = await deck.request(file, { retry: true });
  if (ticket !== gestureGeneration || !mounted || closing.value) return;
  if (!image) {
    imageError.value = entries.value.get(file.id)?.message || "无法打开相邻图片。";
    await settleDrag(null);
    return;
  }
  await nextTick();
  if (ticket !== gestureGeneration) return;
  if (swipe && canZoom.value) await settleDrag(delta < 0 ? "previous" : "next");
  else emit("step", delta);
}

function stopFolds() {
  folds.forEach(animation => animation.cancel());
  folds = [];
}

function markAnchor(reverse = false) {
  const origin = props.sourceRect;
  if (!mounted || !origin || !canZoom.value || props.item.id !== entryId ||
      initialViewport.width !== window.innerWidth || initialViewport.height !== window.innerHeight ||
      window.matchMedia("(prefers-reduced-motion: reduce)").matches ||
      typeof cornerStart.value?.animate !== "function") return null;
  const right = origin.left + origin.width;
  const bottom = origin.top + origin.height;
  if (origin.width < 20 || origin.height < 20 || origin.left < 0 || origin.top < 0 ||
      right > window.innerWidth || bottom > window.innerHeight) return null;

  const bounds = stage.value.getBoundingClientRect();
  const width = fitted.value.width;
  const height = fitted.value.height;
  if (width < 40 || height < 40) return null;
  const x = bounds.left + (bounds.width - width) / 2;
  const y = bounds.top + (bounds.height - height) / 2;

  stopFolds();
  const pairs = [
    [cornerStart.value, [origin.left, origin.top], [x, y]],
    [cornerEnd.value, [right - 22, bottom - 22], [x + width - 22, y + height - 22]],
  ];
  folds = pairs.map(([element, start, end]) => {
    const [from, to] = reverse ? [end, start] : [start, end];
    return element.animate([
      { transform: `translate(${from[0]}px, ${from[1]}px)`, opacity: 0 },
      { opacity: 1, offset: 0.22 },
      { transform: `translate(${to[0]}px, ${to[1]}px)`, opacity: 0 },
    ], { duration: 180, easing: "ease-out" });
  });
  return Promise.allSettled(folds.map(animation => animation.finished));
}

async function requestClose() {
  if (closing.value) return;
  closing.value = true;
  cancelInput();
  closeActions(false);
  const transition = zoom.value === 1 && markAnchor(true);
  if (transition) await transition;
  if (!mounted || !viewer.value?.open) return;
  viewer.value.close();
  emit("close");
}

function handleVisibility() {
  if (document.visibilityState !== "hidden") return;
  cancelInput();
  deck.clear();
  stopFolds();
  closeActions(false);
  if (viewer.value?.open) viewer.value.close();
  closing.value = true;
  emit("close");
}

function lostPointerCapture(event) {
  if (event.pointerId === pointer?.id) cancelInput();
}

function pointerDown(event) {
  if (!event.isPrimary) {
    cancelInput();
    return;
  }
  if (event.button !== 0 || motion || closing.value || !canZoom.value || actions.value?.open) return;
  const bounds = imagePlane.value.getBoundingClientRect();
  if (event.clientX < bounds.left || event.clientX > bounds.right) return;
  gestureGeneration += 1;
  drag.value = { x: 0, y: 0 };
  imageError.value = "";
  pointer = {
    id: event.pointerId,
    x: event.clientX,
    y: event.clientY,
    time: event.timeStamp,
    axis: null,
    samples: [{ x: event.clientX, y: event.clientY, time: event.timeStamp }],
    moved: false,
    pan: { ...pan.value },
  };
  event.currentTarget.setPointerCapture(event.pointerId);
  if (zoom.value !== 1) return;
  pressTimer = setTimeout(() => openActions(), 480);
}

function pointerMove(event) {
  if (event.pointerId !== pointer?.id) return;
  const dx = event.clientX - pointer.x;
  const dy = event.clientY - pointer.y;
  if (Math.hypot(dx, dy) > 9) {
    pointer.moved = true;
    clearPress();
    clearTap();
  }
  if (zoom.value !== 1) {
    if (pointer.moved) {
      pan.value = clampPan({ x: pointer.pan.x + dx, y: pointer.pan.y + dy }, zoom.value, fitted.value, frame.value);
    }
    return;
  }
  const now = event.timeStamp;
  pointer.samples = pointer.samples.filter(sample => now - sample.time <= 110);
  pointer.samples.push({ x: event.clientX, y: event.clientY, time: now });
  pointer.axis ||= gestureAxis(dx, dy);
  if (pointer.axis === "horizontal") {
    const target = dx < 0 ? props.adjacent.next : props.adjacent.previous;
    const ready = entries.value.get(target?.id)?.status === "ready";
    drag.value = { x: ready ? Math.min(frame.value.width, Math.max(-frame.value.width, dx)) : dx / (1 + Math.abs(dx) / 56), y: 0 };
  }
  if (pointer.axis === "vertical") drag.value = { x: 0, y: dy >= 0 ? dy : dy / (1 + Math.abs(dy) / 170) };
}

function pointerUp(event) {
  if (event.pointerId !== pointer?.id) return;
  const current = pointer;
  cancelPointer(true);
  const dx = event.clientX - current.x;
  const dy = event.clientY - current.y;
  if (current.moved || Math.hypot(dx, dy) > 9) {
    clearTap();
    if (zoom.value !== 1) return;
    const recent = current.samples.find(sample => event.timeStamp - sample.time <= 110);
    const ms = recent ? Math.max(16, event.timeStamp - recent.time) : 1;
    const velocity = recent ? { x: (event.clientX - recent.x) / ms, y: (event.clientY - recent.y) / ms } : { x: 0, y: 0 };
    let action = gestureAction(current.axis || gestureAxis(dx, dy), dx, dy, event.timeStamp - current.time, frame.value, velocity);
    if ((action === "next" && props.index >= props.count - 1) || (action === "previous" && props.index <= 0)) action = null;
    if (action === "next" || action === "previous") void step(action === "next" ? 1 : -1, true);
    else void settleDrag(action);
    return;
  }
  drag.value = { x: 0, y: 0 };
  const point = { x: event.clientX, y: event.clientY };
  if (tap && Math.hypot(point.x - tap.x, point.y - tap.y) < 32) {
    clearTap();
    toggleZoom(point);
    return;
  }
  clearTap();
  tap = point;
  tapTimer = setTimeout(() => {
    clearTap();
    toggleControls();
  }, 260);
}

function onViewerKey(event) {
  if (event.key === "Escape") {
    event.stopPropagation();
    return;
  }
  if (actions.value?.open || closing.value || event.target.closest("video, .pdf-preview")) return;
  if (zoom.value !== 1) {
    const direction = {
      ArrowLeft: [-48, 0], ArrowRight: [48, 0], ArrowUp: [0, -48], ArrowDown: [0, 48],
    }[event.key];
    if (!direction) return;
    event.preventDefault();
    moveImage(...direction);
    return;
  }
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  event.preventDefault();
  step(event.key === "ArrowLeft" ? -1 : 1);
}

onMounted(() => {
  mounted = true;
  entryId = props.item.id;
  initialViewport = { width: window.innerWidth, height: window.innerHeight };
  viewer.value.showModal();
  measure();
  resize = new ResizeObserver(measure);
  resize.observe(stage.value);
  document.addEventListener("visibilitychange", handleVisibility);
});

onBeforeUnmount(() => {
  mounted = false;
  cancelInput();
  deck.clear();
  stopFolds();
  resize?.disconnect();
  document.removeEventListener("visibilitychange", handleVisibility);
  closeActions(false);
  if (viewer.value?.open) viewer.value.close();
});
</script>

<template>
  <dialog
    ref="viewer"
    class="aperture-viewer"
    :style="gestureStyle"
    aria-label="媒体预览"
    @cancel.prevent="requestClose"
    @keydown="onViewerKey"
  >
    <div ref="stage" class="aperture-viewer__stage" :class="`aperture-viewer__stage--${kind}`">
      <template v-if="kind === 'image'">
        <div ref="picture" class="aperture-viewer__picture" :style="{ transform: `translate(${drag.x}px, ${drag.y}px)` }">
          <div
            v-for="slide in slides"
            :key="slide.file.id"
            v-decoded-image="slide.image"
            class="aperture-viewer__slide"
            :style="slideStyle(slide)"
            :aria-hidden="slide.offset !== 0"
          ></div>
        </div>
        <div class="aperture-viewer__action-peek" aria-hidden="true">文件操作</div>
        <div
          v-if="canZoom"
          ref="imagePlane"
          class="aperture-viewer__gesture-plane"
          aria-hidden="true"
          @pointerdown="pointerDown"
          @pointermove="pointerMove"
          @pointerup="pointerUp"
          @pointercancel="cancelPointer(true); void settleDrag(null)"
          @lostpointercapture="lostPointerCapture"
          @contextmenu.prevent
        ></div>
      </template>
      <div v-if="state.status === 'loading'" class="aperture-viewer__status" role="status">
        正在打开预览…
      </div>
      <div v-else-if="state.status === 'error'" class="aperture-viewer__status" role="alert">
        <p>{{ state.message }}</p>
        <button type="button" @click="retry">重新载入</button>
      </div>
      <div v-else-if="imageError" class="aperture-viewer__status aperture-viewer__image-error" role="status">
        {{ imageError }}
      </div>
      <template v-else-if="state.status === 'ready' && kind !== 'image'">
        <VideoPreview
          v-if="kind === 'video'"
          :key="item.id"
          :url="state.url"
          :name="item.name"
          track-duration
          @played-duration="emit('duration', $event)"
        />
        <PdfPreview v-else-if="kind === 'pdf'" :key="item.id" :bytes="state.bytes" />
        <DocumentPreview
          v-else-if="kind === 'document'"
          :item="item"
          @locked="emit('close')"
          @export="applyAction('export')"
        />
      </template>
    </div>

    <span ref="cornerStart" class="aperture-viewer__fold" aria-hidden="true"></span>
    <span ref="cornerEnd" class="aperture-viewer__fold aperture-viewer__fold--end" aria-hidden="true"></span>

    <Transition name="aperture-viewer-controls">
      <div v-show="controlsVisible" class="aperture-viewer__controls" :inert="!controlsVisible">
        <header class="aperture-viewer__identity">
          <span class="aperture-viewer__title">{{ item.name }}</span>
          <span class="aperture-viewer__position" role="status" aria-live="polite">
            {{ index + 1 }} / {{ count }}
          </span>
        </header>
        <div class="aperture-viewer__foot">
          <div v-if="canZoom" class="aperture-viewer__image-tools" role="group" aria-label="图片显示">
            <button type="button" @click="toggleZoom()">{{ zoom === 1 ? '放大' : '恢复适配' }}</button>
            <button
              v-if="zoom !== 1"
              type="button"
              :aria-expanded="panControls"
              @click="panControls = !panControls"
            >平移</button>
            <button type="button" @click="toggleControls">隐藏控制</button>
            <div v-if="panControls" class="aperture-viewer__pan" role="group" aria-label="平移图片">
              <button type="button" aria-label="向左移动图片" @click="moveImage(-48, 0)">←</button>
              <button type="button" aria-label="向上移动图片" @click="moveImage(0, -48)">↑</button>
              <button type="button" aria-label="向下移动图片" @click="moveImage(0, 48)">↓</button>
              <button type="button" aria-label="向右移动图片" @click="moveImage(48, 0)">→</button>
            </div>
          </div>
          <div class="aperture-viewer__nav" role="group" aria-label="预览操作">
            <button type="button" :disabled="index === 0 || closing" @click="step(-1)">
              <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m15 5-7 7 7 7"/></svg>
              上一项
            </button>
            <button ref="closeButton" type="button" class="ios-touch-focus" autofocus :disabled="closing" @click="requestClose">
              <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m6 6 12 12M18 6 6 18"/></svg>
              关闭
            </button>
            <button ref="actionsButton" type="button" :disabled="closing" aria-haspopup="dialog" @click="openActions()">
              <svg aria-hidden="true" viewBox="0 0 24 24"><circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/></svg>
              操作
            </button>
            <button type="button" :disabled="index >= count - 1 || closing" @click="step(1)">
              <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m9 5 7 7-7 7"/></svg>
              下一项
            </button>
          </div>
        </div>
      </div>
    </Transition>
    <button
      v-if="!controlsVisible"
      ref="showControlsButton"
      class="aperture-viewer__reveal"
      type="button"
      aria-label="显示预览控制"
      @click="toggleControls"
    >
      <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m6 14 6-6 6 6"/></svg>
    </button>

    <dialog
      ref="actions"
      class="aperture-viewer__sheet"
      aria-labelledby="aperture-viewer-actions"
      @cancel.prevent="closeActions()"
      @click.self="closeActions()"
    >
      <section class="aperture-viewer__sheet-content">
        <header>
          <div>
            <h2 id="aperture-viewer-actions">文件操作</h2>
            <p>{{ item.name }}</p>
          </div>
          <button type="button" class="ios-touch-focus" autofocus @click="closeActions()">返回预览</button>
        </header>
        <button type="button" :disabled="busyFavorite" @click="applyAction('favorite')">
          {{ item.favorite ? '取消收藏' : '收藏' }}
        </button>
        <button type="button" @click="applyAction('details')">详情</button>
        <button type="button" @click="applyAction('move')">移动</button>
        <button type="button" @click="applyAction('export')">导出</button>
        <button v-if="kind !== 'image'" type="button" @click="retry">重新载入</button>
        <button type="button" class="aperture-viewer__danger" @click="applyAction('delete')">删除</button>
      </section>
    </dialog>
  </dialog>
</template>
