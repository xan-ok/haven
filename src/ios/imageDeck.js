import { PREVIEW_MAX_BYTES, previewTypeFor } from "../lib/previewController.js";

// Decode and keep the same element that will be painted by WebKit.
const RESIDENT_PIXEL_BUDGET = 24 * 1024 * 1024;
const JPEG_FRAMES = new Set([0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7, 0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf]);

function headerPixels(bytes, mime) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (mime === "image/png") {
    if (view.byteLength < 24 || view.getUint32(0) !== 0x89504e47 ||
        view.getUint32(4) !== 0x0d0a1a0a || view.getUint32(8) !== 13 ||
        view.getUint32(12) !== 0x49484452) return 0;
    return view.getUint32(16) * view.getUint32(20);
  }
  if (view.byteLength < 4 || view.getUint16(0) !== 0xffd8) return 0;
  let offset = 2;
  let pixels = 0;
  while (offset + 4 <= bytes.length && bytes[offset++] === 0xff) {
    while (bytes[offset] === 0xff) offset++;
    const marker = bytes[offset++];
    if (offset + 2 > bytes.length) return 0;
    const length = view.getUint16(offset);
    if (length < 2 || offset + length > bytes.length) return 0;
    if (marker === 0xda) return pixels;
    if (JPEG_FRAMES.has(marker)) {
      if (pixels || length < 8) return 0;
      pixels = view.getUint16(offset + 3) * view.getUint16(offset + 5);
    }
    offset += length;
  }
  return 0;
}

async function decodeDeckImage(bytes, mime, name, signal) {
  const blob = new Blob([bytes], { type: mime });
  bytes.fill(0);
  const element = new Image();
  const url = URL.createObjectURL(blob);
  let released = false;
  const release = () => {
    if (released) return;
    released = true;
    element.removeAttribute("src");
    URL.revokeObjectURL(url);
  };
  signal.addEventListener("abort", release, { once: true });
  try {
    element.className = "aperture-viewer__image";
    element.alt = name;
    element.draggable = false;
    element.src = url;
    await element.decode();
    return { element, width: element.naturalWidth, height: element.naturalHeight, release };
  } catch (error) {
    if (!signal.aborted) release();
    throw error;
  } finally {
    signal.removeEventListener("abort", release);
  }
}

export function createImageDeck({ loadBytes, decode = decodeDeckImage, notify }) {
  const entries = new Map();

  function publish() {
    notify(new Map(entries));
  }

  function release(id) {
    const entry = entries.get(id);
    if (!entry) return;
    entries.delete(id);
    entry.operation?.abort();
    entry.image?.release();
  }

  function residentPixels() {
    return [...entries.values()].reduce((sum, entry) =>
      sum + (entry.image ? entry.image.width * entry.image.height : 0), 0);
  }

  function retain(ids, activeId) {
    for (const id of entries.keys()) if (!ids.has(id)) release(id);
    let pixels = residentPixels();
    for (const [id, entry] of entries) {
      if (pixels <= RESIDENT_PIXEL_BUDGET) break;
      if (id === activeId || !entry.image) continue;
      pixels -= entry.image.width * entry.image.height;
      release(id);
    }
    publish();
  }

  function request(file, { retry = false, preload = false } = {}) {
    const existing = entries.get(file.id);
    if (existing && (!retry || existing.status === "ready" || existing.status === "loading")) {
      if (!preload) existing.required = true;
      return existing.promise;
    }

    if (preload && residentPixels() >= RESIDENT_PIXEL_BUDGET) return;
    const operation = new AbortController();
    const entry = { operation, status: "loading", required: !preload };
    entries.set(file.id, entry);
    entry.promise = Promise.resolve().then(async () => {
      let bytes;
      try {
        if (operation.signal.aborted) return;
        const type = previewTypeFor(file.name);
        if (!type || file.size > PREVIEW_MAX_BYTES) throw new Error("此图片超出预览限制。");
        const raw = await loadBytes(file.id);
        bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw);
        if (operation.signal.aborted) return;
        if (!bytes.length) throw new Error("图片内容为空。");
        if (!entry.required) {
          const pixels = headerPixels(bytes, type.mime);
          if (!pixels || residentPixels() + pixels > RESIDENT_PIXEL_BUDGET) {
            entries.set(file.id, { status: "deferred", promise: entry.promise });
            publish();
            return;
          }
        }
        const image = await decode(bytes, type.mime, file.name, operation.signal);
        if (operation.signal.aborted) {
          image.release();
          return;
        }
        if (!entry.required && residentPixels() + image.width * image.height > RESIDENT_PIXEL_BUDGET) {
          image.release();
          entries.set(file.id, { status: "deferred", promise: entry.promise });
          publish();
          return;
        }
        entries.set(file.id, { status: "ready", image, promise: entry.promise });
        publish();
        return image;
      } catch (error) {
        if (operation.signal.aborted) return;
        entries.set(file.id, {
          status: "error",
          code: error?.code,
          message: error?.code ? error.message : "无法显示此图片。可以重试。",
          promise: entry.promise,
        });
        publish();
      } finally {
        bytes?.fill(0);
      }
    });
    // Publish after the task promise has been established.
    if (entries.get(file.id) === entry) publish();
    return entry.promise;
  }

  return { request, retain, clear: () => retain(new Set()) };
}
