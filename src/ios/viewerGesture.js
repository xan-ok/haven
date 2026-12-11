const INTENT_DISTANCE = 12;
const AXIS_RATIO = 1.35;

export function gestureAxis(dx, dy) {
  const x = Math.abs(dx);
  const y = Math.abs(dy);
  if (x >= INTENT_DISTANCE && x >= y * AXIS_RATIO) return "horizontal";
  if (y >= INTENT_DISTANCE && y >= x * AXIS_RATIO) return "vertical";
  return null;
}

export function gestureAction(axis, dx, dy, elapsed, frame, velocity = null) {
  if (axis === "horizontal") {
    const distance = Math.abs(dx);
    const fling = distance >= 40 && (velocity ? velocity.x * Math.sign(dx) >= 0.65 : elapsed > 0 && elapsed <= 260 && distance / elapsed >= 0.65);
    if (distance >= frame.width * 0.2 || fling) return dx < 0 ? "next" : "previous";
  }
  if (axis === "vertical") {
    if (dy >= frame.height * 0.25 || (dy >= 55 && velocity?.y >= .8)) return "close";
    if (dy <= -64 || (dy <= -36 && velocity?.y <= -.7)) return "actions";
  }
  return null;
}

export function fitImage(image, frame) {
  if (!image.width || !image.height || !frame.width || !frame.height) return { width: 0, height: 0 };
  const ratio = Math.min(frame.width / image.width, frame.height / image.height);
  return { width: image.width * ratio, height: image.height * ratio };
}

export function clampPan(point, zoom, image, frame) {
  const maxX = Math.max(0, (image.width * zoom - frame.width) / 2);
  const maxY = Math.max(0, (image.height * zoom - frame.height) / 2);
  return {
    x: Math.min(maxX, Math.max(-maxX, point.x)) || 0,
    y: Math.min(maxY, Math.max(-maxY, point.y)) || 0,
  };
}

export function zoomAt(point, pan, currentZoom, nextZoom) {
  const ratio = nextZoom / currentZoom;
  return { x: point.x - (point.x - pan.x) * ratio, y: point.y - (point.y - pan.y) * ratio };
}
