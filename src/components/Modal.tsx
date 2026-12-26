import { motionReduced } from "../lib/motion";
import { X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { DecorativeIcon } from "./DecorativeIcon";

const FOCUSABLE = 'a[href], button, input:not([type="hidden"]), select, textarea, summary, [tabindex]';
const DIALOG = '[role="dialog"][aria-modal="true"]';
type Navigate = () => void;
const requestClose = new WeakMap<Element, (next: Navigate) => void>();

/** Сочетание не может закрыть несколько окон, прервать запись или обойти вопрос о черновике. */
export function navigateFromShortcut(next: Navigate) {
  if (document.querySelector('.settings-screen [aria-modal="true"], form[data-write-pending]')) return;
  const dialogs = document.querySelectorAll(DIALOG);
  if (dialogs.length === 0) next();
  else if (dialogs.length === 1) requestClose.get(dialogs[0])?.(next);
}

function tabStops(dialog: HTMLElement) {
  return [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
    (el) => !el.matches(":disabled") && el.tabIndex >= 0 && el.getClientRects().length > 0,
  );
}

// Уходить может только пустая подложка: данные и фокус покидают диалог сразу.
function fadeBackdrop(side: boolean) {
  if (motionReduced()) return;
  const veil = document.createElement("div");
  veil.className = side ? "modal-veil leaving side" : "modal-veil leaving";
  veil.setAttribute("aria-hidden", "true");
  document.body.appendChild(veil);
  const animation = veil.getAnimations()[0];
  if (animation) void animation.finished.then(() => veil.remove(), () => veil.remove());
  else veil.remove();
}

/** `side` — панель справа во всю высоту окна (Р4), а не окно посередине. */
export function Modal({
  title,
  onClose,
  children,
  wide,
  side,
  guardUnsaved,
  dismissDisabled = false,
  focusClose = false,
  returnFocus,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
  side?: boolean;
  guardUnsaved?: boolean;
  dismissDisabled?: boolean;
  focusClose?: boolean;
  /** Для цепочки связанных окон исходная кнопка может пережить несколько форм. */
  returnFocus?: () => HTMLElement | null;
}) {
  const [dirty, setDirty] = useState(false);
  const [asking, setAsking] = useState<{ next?: Navigate } | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const [opener] = useState(() => document.activeElement instanceof HTMLElement ? document.activeElement : null);
  const askedFrom = useRef<HTMLElement | null>(null);
  const resumeEditing = () => {
    setAsking(null);
    if (askedFrom.current?.isConnected) askedFrom.current.focus({ preventScroll: true });
  };
  // Блоки со своим сохранением (заметки) форму «грязной» не делают.
  const markDirty = (e: { target: EventTarget }) => {
    if (!(e.target instanceof Element && e.target.closest("[data-own-save]")))
      setDirty(true);
  };
  const dismiss = (force = false, next?: Navigate) => {
    if (dismissDisabled) return;
    if (guardUnsaved && dirty && !force) {
      if (asking) return;
      askedFrom.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      setAsking({ next });
      return;
    }
    if (!next) return onClose();
    // У следующей формы может быть тот же ключ. Убираем старый черновик до её открытия.
    flushSync(onClose);
    next();
  };
  useLayoutEffect(() => {
    const dialog = box.current;
    // У остальных окон свой сценарий завершения. Сначала закрываем их вручную.
    if (!dialog || guardUnsaved === undefined || asking) return;
    requestClose.set(dialog, next => dismiss(false, next));
    return () => { requestClose.delete(dialog); };
  });
  useLayoutEffect(() => {
    const dialog = box.current;
    if (!dialog) return;
    if (!dialog.contains(document.activeElement)) (tabStops(dialog)[0] ?? dialog).focus({ preventScroll: true });
    return () => queueMicrotask(() => {
      // React StrictMode повторяет эффект без удаления окна.
      if (dialog.isConnected) return;
      const remaining = document.querySelectorAll<HTMLElement>(DIALOG);
      const top = remaining[remaining.length - 1];
      if (document.activeElement === document.body) {
        const origin = returnFocus ? returnFocus() : opener;
        const target = origin?.isConnected && origin !== document.body && !origin.matches(":disabled") &&
          origin.getClientRects().length && (!top || top.contains(origin)) ? origin : null;
        (target ?? top ?? document.querySelector<HTMLElement>('.app-nav [aria-current="page"]'))?.focus({ preventScroll: true });
        if (target && returnFocus) {
          // После правки даты строка может переехать за пределы видимой области.
          const box = target.getBoundingClientRect();
          const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
          if (!target.contains(hit)) target.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
        }
      }
      if (!top) fadeBackdrop(!!side);
    });
  }, [opener, side, returnFocus]);
  // Высота панели меняется при переносе кнопок и увеличении масштаба.
  // Браузер должен прокручивать поле до видимой части диалога.
  useLayoutEffect(() => {
    const dialog = box.current;
    // У редактора операций прокручиваются только поля. Кнопки стоят
    // отдельно в flex-контейнере и не перекрывают область прокрутки.
    if (!dialog || dialog.querySelector(":scope > .txn-editor")) return;
    let panel: HTMLElement | null = null;
    const measure = () => {
      const height = panel?.offsetHeight ?? 0;
      const tooTall = height > dialog.clientHeight / 3;
      dialog.toggleAttribute("data-flow-actions", tooTall);
      dialog.style.setProperty("--footer-space", (tooTall ? 12 : height + 12) + "px");
    };
    const resize = new ResizeObserver(measure);
    resize.observe(dialog);
    const watchPanel = () => {
      // Примерка и корзина имеют свои формы и общую нижнюю панель.
      const current = dialog.querySelector<HTMLElement>(
        ":scope > .actions:last-child, :scope form > .actions:last-child, :scope > .purchase-form > .actions:last-child",
      );
      if (panel === current) return;
      if (panel) resize.unobserve(panel);
      panel = current;
      if (panel) resize.observe(panel);
      measure();
    };
    watchPanel();
    const changes = new MutationObserver(watchPanel);
    changes.observe(dialog, { childList: true, subtree: true });
    return () => { resize.disconnect(); changes.disconnect(); };
  }, []);
  // Если последняя кнопка отключилась во время записи, браузер может вернуть
  // фокус на body. До следующего Tab переносим его на само верхнее окно.
  useLayoutEffect(() => {
    const dialog = box.current;
    if (!dismissDisabled || !dialog || tabStops(dialog).length > 0) return;
    const dialogs = document.querySelectorAll(DIALOG);
    if (dialogs[dialogs.length - 1] === dialog) dialog.focus({ preventScroll: true });
  }, [dismissDisabled]);
  useEffect(() => {
    // Esc при вопросе возвращает к вводу: так случайное второе нажатие ничего не теряет.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const dialogs = document.querySelectorAll(DIALOG);
      if (dialogs[dialogs.length - 1] !== box.current) return;
      e.preventDefault();
      if (e.repeat || e.isComposing) return;
      if (asking) resumeEditing();
      else dismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });
  // Ловушка фокуса: Tab и Shift+Tab ходят по кругу внутри окна, а не уходят на страницу
  // под ним. WebView2 сам этого не делает (прогон Windows, window.test.mjs).
  const trapTab = (e: ReactKeyboardEvent) => {
    if (e.key !== "Tab" || !box.current) return;
    if (e.target instanceof Element && e.target.closest('[role="dialog"]') !== box.current) return;
    const scope = asking ? box.current.querySelector<HTMLElement>('[role="alertdialog"]') : box.current;
    const items = tabStops(scope ?? box.current);
    if (items.length === 0) {
      e.preventDefault();
      box.current.focus({ preventScroll: true });
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const at = document.activeElement;
    const inside = at !== scope && at instanceof Node && scope?.contains(at);
    if (e.shiftKey && (at === first || !inside)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && (at === last || !inside)) {
      e.preventDefault();
      first.focus();
    }
  };
  return (
    <div
      className={side ? "overlay side" : "overlay"}
      onMouseDown={(e) => {
        if (e.target !== e.currentTarget) return;
        if (dismissDisabled) e.preventDefault();
        else dismiss();
      }}
    >
      <div
        className={["modal", wide && "wide", side && "side"].filter(Boolean).join(" ")}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        tabIndex={-1}
        ref={box}
        onKeyDown={trapTab}
        data-side={side || undefined}
        onInputCapture={guardUnsaved !== undefined ? markDirty : undefined}
        onChangeCapture={guardUnsaved !== undefined ? markDirty : undefined}
      >
        <div className="modal-head">
          <h2>{title}</h2>
          <button
            className="icon-btn"
            onClick={() => dismiss()}
            aria-label="Закрыть"
            autoFocus={focusClose}
            disabled={dismissDisabled}
          >
            <DecorativeIcon icon={X} size="control" />
          </button>
        </div>
        {asking && (
          <div
            className="modal-ask"
            role="alertdialog"
            aria-label="Закрыть без сохранения?"
            data-testid="unsaved-ask"
          >
            <span>Закрыть без сохранения? Введённое пропадёт.</span>
            <button
              type="button"
              className="btn small"
              autoFocus
              onClick={resumeEditing}
            >
              Продолжить ввод
            </button>
            <button
              type="button"
              className="btn small danger"
              onClick={() => {
                setAsking(null);
                dismiss(true, asking.next);
              }}
              disabled={dismissDisabled}
            >
              Закрыть
            </button>
          </div>
        )}
        {children}
      </div>
    </div>
  );
}

export function ErrorText({ error }: { error: string | null }) {
  return error ? (
    <p className="error" role="alert">
      {error}
    </p>
  ) : null;
}
