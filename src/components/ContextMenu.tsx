import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { create } from "zustand";

/** Г2: меню по правой кнопке мыши. Строка вызывает `openContextMenu(e, пункты)`,
 *  меню одно на всё окно и закрывается по Esc, щелчку мимо, прокрутке и выбору пункта. */
export interface CtxItem {
  text: ReactNode;
  onClick: () => void;
  danger?: boolean;
  hint?: string;
}

interface CtxState {
  menu: { x: number; y: number; items: CtxItem[]; trigger?: HTMLElement } | null;
  show: (x: number, y: number, items: CtxItem[], trigger?: HTMLElement) => void;
  hide: () => void;
}

const useCtx = create<CtxState>((set) => ({
  menu: null,
  show: (x, y, items, trigger) => set({ menu: { x, y, items, trigger } }),
  hide: () => set({ menu: null }),
}));

export function openContextMenu(e: React.MouseEvent | React.KeyboardEvent, items: CtxItem[]) {
  if (items.length === 0) return;
  e.preventDefault();
  e.stopPropagation();
  const trigger = e.currentTarget instanceof HTMLElement ? e.currentTarget : undefined;
  if (!("clientX" in e) || (e.type === "click" && e.detail === 0)) {
    const r = e.currentTarget.getBoundingClientRect();
    useCtx.getState().show(r.left, r.bottom, items, trigger);
  } else useCtx.getState().show(e.clientX, e.clientY, items, trigger);
}

export function ContextMenuHost() {
  const { menu, hide } = useCtx();
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  // Меню не выходит за край окна: у правого и нижнего края открывается влево и вверх.
  useLayoutEffect(() => {
    if (!menu || !box.current) return setPos(null);
    const node = box.current;
    const place = () => {
      const { clientWidth, clientHeight } = document.documentElement;
      const left = Math.max(8, Math.min(menu.x, clientWidth - node.offsetWidth - 8));
      const top = Math.max(8, Math.min(menu.y, clientHeight - node.offsetHeight - 8));
      setPos(last => last?.left === left && last.top === top ? last : { left, top });
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(node);
    window.addEventListener("resize", place);
    return () => { observer.disconnect(); window.removeEventListener("resize", place); };
  }, [menu]);
  useEffect(() => {
    if (!menu) return;
    box.current?.querySelector<HTMLButtonElement>("button")?.focus();
    const dismissOutside = (e: Event) => {
      if (!(e.target instanceof Node && box.current?.contains(e.target))) hide();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Tab") {
        e.preventDefault();
        e.stopPropagation();
        hide();
        if (menu.trigger?.isConnected) menu.trigger.focus({ preventScroll: true });
        return;
      }
      if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
      e.preventDefault();
      const btns = [...(box.current?.querySelectorAll<HTMLButtonElement>("button") ?? [])];
      const i = btns.indexOf(document.activeElement as HTMLButtonElement);
      btns[(i + (e.key === "ArrowDown" ? 1 : btns.length - 1)) % btns.length]?.focus();
    };
    window.addEventListener("mousedown", dismissOutside);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("scroll", dismissOutside, true);
    window.addEventListener("blur", hide);
    return () => {
      window.removeEventListener("mousedown", dismissOutside);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("scroll", dismissOutside, true);
      window.removeEventListener("blur", hide);
    };
  }, [menu, hide]);
  if (!menu) return null;
  return (
    <div
      ref={box}
      className="menu-pop ctx-menu"
      role="menu"
      data-testid="context-menu"
      style={{ left: pos?.left ?? menu.x, top: pos?.top ?? menu.y, visibility: pos ? "visible" : "hidden" }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {menu.items.map((it, i) => (
        <button
          type="button"
          key={i}
          role="menuitem"
          className={it.danger ? "menu-item danger" : "menu-item"}
          onClick={() => {
            hide();
            // Следующая форма запоминает открывшую меню строку, а не исчезающий пункт.
            if (menu.trigger?.isConnected) menu.trigger.focus({ preventScroll: true });
            it.onClick();
          }}
        >
          <span>{it.text}</span>
          {it.hint && <kbd>{it.hint}</kbd>}
        </button>
      ))}
    </div>
  );
}
