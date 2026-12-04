<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import PdfPreview from "../components/PdfPreview.vue";
import VideoPreview from "../components/VideoPreview.vue";
import { clampPan, fitImage, gestureAction, gestureAxis, zoomAt } from "./viewerGesture.js";
import "./apertureViewer.css";

const props = defineProps({
  item: { type: Object, required: true },
  kind: { type: String, required: true },
  state: { type: Object, required: true },
  index: { type: Number, required: true },
  count: { type: Number, required: true },
  sourceRect: { type: Object, default: null },
  busyFavorite: Boolean,
});
const emit = defineEmits(["close", "step", "retry", "action", "duration"]);

const viewer = ref(null);
const stage = ref(null);
const imagePlane = ref(null);
const actions = ref(null);
const closeButton = ref(null);
const actionsButton = ref(null);
const showControlsButton = ref(null);
const cornerStart = ref(null);
const cornerEnd = ref(null);
const controls = ref(true);
const closing = ref(false);
const imageFailed = ref(false);
const zoom = ref(1);
const panControls = ref(false);
const pan = ref({ x: 0, y: 0 });
const drag = ref({ x: 0, y: 0 });
const image = ref({ width: 0, height: 0 });
const frame = ref({ width: 0, height: 0 });
const fitted = computed(() => fitImage(image.value, frame.value));
const canZoom = computed(() => props.kind === "image" && props.state.status === "ready" && !!fitted.value.width && !imageFailed.value);
const controlsVisible = computed(() => controls.value || !canZoom.value);
const imageStyle = computed(() => ({
  width: fitted.value.width + "px",
  height: fitted.value.height + "px",
  transform: `translate(${pan.value.x + drag.value.x}px, ${pan.value.y + drag.value.y}px) scale(${zoom.value})`,
}));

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

function clearPress() {
  clearTimeout(pressTimer);
  pressTimer = null;
}

function clearTap() {
  clearTimeout(tapTimer);
  tapTimer = null;
  tap = null;
}

function cancelPointer() {
  clearPress();
  if (pointer && imagePlane.value?.hasPointerCapture(pointer.id)) imagePlane.value.releasePointerCapture(pointer.id);
  pointer = null;
  drag.value = { x: 0, y: 0 };
}

function cancelInput() {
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
  image.value = { width: 0, height: 0 };
  imageFailed.value = false;
}

watch(() => [props.item.id, props.state.url], resetMedia);
watch(() => props.item.id, () => { controls.value = true; });

function imageLoaded(event) {
  image.value = { width: event.target.naturalWidth, height: event.target.naturalHeight };
  if (!entered && props.item.id === entryId) {
    entered = true;
    nextTick(() => markAnchor());
  }
}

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

function openActions() {
  if (!mounted || closing.value) return;
  cancelInput();
  if (actions.value && !actions.value.open) actions.value.showModal();
}

function closeActions(restoreFocus = true) {
  if (!actions.value?.open) return;
  actions.value.close();
  if (restoreFocus) nextTick(() => focus(controlsVisible.value ? actionsButton.value : showControlsButton.value));
}

function retry() {
  resetMedia();
  closeActions();
  emit("retry");
}

function applyAction(action) {
  closeActions(action === "favorite");
  if (action !== "favorite" && viewer.value?.open) viewer.value.close();
  emit("action", action);
}

function step(delta) {
  if (closing.value || (delta < 0 && props.index <= 0) || (delta > 0 && props.index >= props.count - 1)) return;
  cancelInput();
  emit("step", delta);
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
  if (event.button !== 0 || closing.value || !canZoom.value || actions.value?.open) return;
  const bounds = imagePlane.value.getBoundingClientRect();
  if (event.clientX < bounds.left || event.clientX > bounds.right) return;
  pointer = {
    id: event.pointerId,
    x: event.clientX,
    y: event.clientY,
    time: event.timeStamp,
    axis: null,
    moved: false,
    pan: { ...pan.value },
  };
  event.currentTarget.setPointerCapture(event.pointerId);
  if (zoom.value !== 1) return;
  pressTimer = setTimeout(openActions, 480);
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
  pointer.axis ||= gestureAxis(dx, dy);
  if (pointer.axis === "horizontal") drag.value = { x: Math.sign(dx) * Math.min(Math.abs(dx) * 0.36, 72), y: 0 };
  if (pointer.axis === "vertical") drag.value = { x: 0, y: Math.sign(dy) * Math.min(Math.abs(dy) * 0.28, 56) };
}

function pointerUp(event) {
  if (event.pointerId !== pointer?.id) return;
  const current = pointer;
  cancelPointer();
  const dx = event.clientX - current.x;
  const dy = event.clientY - current.y;
  if (current.moved || Math.hypot(dx, dy) > 9) {
    clearTap();
    if (zoom.value !== 1) return;
    const action = gestureAction(current.axis || gestureAxis(dx, dy), dx, dy, event.timeStamp - current.time, frame.value);
    if (action === "next") step(1);
    if (action === "previous") step(-1);
    if (action === "close") void requestClose();
    if (action === "actions") openActions();
    return;
  }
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
    aria-label="媒体预览"
    @cancel.prevent="requestClose"
    @keydown="onViewerKey"
  >
    <div ref="stage" class="aperture-viewer__stage" :class="`aperture-viewer__stage--${kind}`">
      <div v-if="state.status === 'loading'" class="aperture-viewer__status" role="status">
        正在打开预览…
      </div>
      <div v-else-if="state.status === 'error' || imageFailed" class="aperture-viewer__status" role="alert">
        <p>{{ imageFailed ? '无法显示此图片。' : state.message }}</p>
        <button type="button" @click="retry">重新载入</button>
      </div>
      <template v-else-if="state.status === 'ready'">
        <template v-if="kind === 'image'">
          <img
            :key="state.url"
            class="aperture-viewer__image"
            :src="state.url"
            :alt="item.name"
            :style="imageStyle"
            draggable="false"
            @load="imageLoaded"
            @error="imageFailed = true"
          >
          <div
            ref="imagePlane"
            class="aperture-viewer__gesture-plane"
            aria-hidden="true"
            @pointerdown="pointerDown"
            @pointermove="pointerMove"
            @pointerup="pointerUp"
            @pointercancel="cancelInput"
            @lostpointercapture="lostPointerCapture"
            @contextmenu.prevent
          ></div>
        </template>
        <VideoPreview
          v-else-if="kind === 'video'"
          :key="item.id"
          :url="state.url"
          :name="item.name"
          track-duration
          @played-duration="emit('duration', $event)"
        />
        <PdfPreview v-else-if="kind === 'pdf'" :key="item.id" :bytes="state.bytes" />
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
            <button ref="closeButton" type="button" autofocus :disabled="closing" @click="requestClose">
              <svg aria-hidden="true" viewBox="0 0 24 24"><path d="m6 6 12 12M18 6 6 18"/></svg>
              关闭
            </button>
            <button ref="actionsButton" type="button" :disabled="closing" aria-haspopup="dialog" @click="openActions">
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
          <button type="button" autofocus @click="closeActions()">返回预览</button>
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
