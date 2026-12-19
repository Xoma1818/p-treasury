import { useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from "react";
import { consumeDragClick } from "./directDrag";
import { pastDragThreshold } from "./dragThreshold";

/** У короткого нажатия остаётся обычный click кнопки. Горизонтальный жест
 * завершается ровно один раз, даже когда под курсором уже другой элемент. */
export function useHorizontalDrag() {
  const cancel = useRef<(() => void) | null>(null);
  useLayoutEffect(() => () => cancel.current?.(), []);

  return function start<T>(
    event: ReactPointerEvent<HTMLButtonElement>,
    valueAt: (x: number) => T,
    preview: (value: T | null) => void,
    commit: (value: T) => void,
  ) {
    if (!event.isPrimary || event.button !== 0 || event.pointerType === "touch" ||
        event.ctrlKey || event.altKey || event.metaKey) return;
    cancel.current?.();
    const source = event.currentTarget;
    const { pointerId, clientX } = event;
    const controller = new AbortController();
    const options = { signal: controller.signal, capture: true };
    let active = false;
    let shown: T | null = null;
    const show = (next: T | null) => {
      if (Object.is(next, shown)) return;
      shown = next;
      preview(next);
    };
    const finish = (release?: PointerEvent) => {
      controller.abort();
      cancel.current = null;
      if (active || !release) consumeDragClick();
      show(null);
      if (active && release && pastDragThreshold(release.clientX - clientX, 0) &&
          source.isConnected && !source.disabled && !source.closest("[inert]") &&
          release.clientX >= 0 && release.clientX < innerWidth && release.clientY >= 0 && release.clientY < innerHeight) {
        commit(valueAt(release.clientX));
      }
    };
    const stop = () => finish();
    cancel.current = stop;
    window.addEventListener("pointermove", e => {
      if (e.pointerId !== pointerId) return;
      if (!(e.buttons & 1) || !source.isConnected) return stop();
      if (!pastDragThreshold(e.clientX - clientX, 0)) {
        if (active) show(null);
        return;
      }
      active = true;
      e.preventDefault();
      show(valueAt(e.clientX));
    }, options);
    window.addEventListener("pointerup", e => {
      if (e.pointerId === pointerId && e.button === 0) finish(e);
    }, options);
    window.addEventListener("pointercancel", e => { if (e.pointerId === pointerId) stop(); }, options);
    window.addEventListener("pointerout", e => { if (e.pointerId === pointerId && !e.relatedTarget) stop(); }, options);
    window.addEventListener("blur", stop, { signal: controller.signal });
    window.addEventListener("resize", stop, options);
    window.addEventListener("keydown", e => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
      }
      stop();
    }, options);
  };
}
