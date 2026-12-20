// Автопрокрутка при Tab может поменять строку под неподвижной мышью.
export function pointerMoved(e: React.PointerEvent) {
  return e.pointerType !== "touch" && (e.movementX !== 0 || e.movementY !== 0);
}
