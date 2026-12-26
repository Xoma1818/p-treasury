import { ArrowDown, ArrowUp, GripVertical, PanelsTopLeft } from "lucide-react";
import { useRef, useState } from "react";
import { menuSection } from "../lib/directDrag";
import { useModules } from "../lib/modules";
import { isDefaultNav, moveSection, NAV_FIXED, navSections, resetNavPrefs, saveAddMain, saveNav, splitNavigation, useNavPrefs, type AddMain, type NavLayout } from "../lib/navLayout";
import { section, type SectionId } from "../lib/sections";
import { ADD_LABEL, ADD_TYPES } from "./AddMenu";
import { SectionIcon } from "./SectionIcon";
import "./navOrder.css";

/** Г4 и Г6: «Меню и кнопка «+»» в Настройках. Порядок разделов стрелками, галочка — показывать
 *  в меню, «Мои виды» можно поднять наверх. «Как было» возвращает меню и кнопку по умолчанию. */
export function NavCard() {
  const { nav: saved, addMain } = useNavPrefs();
  const [preview, setPreview] = useState<{ baseline: string; draft: NavLayout } | null>(null);
  const [announcement, announce] = useState("");
  const mainAction = useRef<HTMLSelectElement>(null);
  const previewButton = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLOListElement>(null);
  const { sectionOn } = useModules();
  const nav = preview?.draft ?? saved;
  const externalChange = preview && JSON.stringify(saved) !== preview.baseline;
  const shortcuts = navSections(nav, sectionOn).slice(0, 9);
  const { tabs, more } = splitNavigation(nav, sectionOn);
  const set = (next: Partial<NavLayout>) => {
    const updated = { ...nav, ...next };
    if (preview) setPreview({ ...preview, draft: updated });
    else saveNav(updated);
  };
  const endPreview = (apply: boolean) => {
    if (apply && !externalChange) saveNav(nav);
    setPreview(null);
    announce(apply ? "Меню изменено." : "Предпросмотр отменён.");
    requestAnimationFrame(() => previewButton.current?.focus());
  };
  const move = (id: SectionId, index: number) => {
    const next = moveSection(nav, id, index);
    if (next === nav) return;
    const from = document.activeElement;
    set(next);
    announce(`«${section(id).title}» — позиция ${index + 1} из ${nav.order.length}.`);
    requestAnimationFrame(() => {
      if (document.activeElement !== from && document.activeElement !== document.body) return;
      const row = list.current?.querySelector<HTMLElement>(`[data-section="${id}"]`);
      const control = from instanceof HTMLElement && row?.contains(from) && !from.matches(":disabled")
        ? from : row?.querySelector<HTMLElement>("button:enabled");
      control?.focus({ preventScroll: true });
      control?.scrollIntoView({ block: "nearest", inline: "nearest" });
    });
  };
  const toggle = (id: (typeof nav.order)[number]) =>
    set({ hidden: nav.hidden.includes(id) ? nav.hidden.filter((x) => x !== id) : [...nav.hidden, id] });
  const custom = !isDefaultNav(nav) || addMain !== "expense";
  return (
    <div className="card nav-settings" data-testid="nav-card" onKeyDown={event => {
      if (preview && event.key === "Escape" && !event.defaultPrevented && !event.repeat && !event.nativeEvent.isComposing) {
        event.preventDefault();
        endPreview(false);
      }
    }}>
      <h2>Меню и кнопка «+»</h2>
      <p className="muted">Перетащите раздел или нажмите Alt + ↑ или ↓. Порядок задаёт сочетания Ctrl+1…9 и список в «Ещё». Вкладки меняются через «Ещё» → «Настроить вкладки».</p>
      <div className="nav-preview-tools">
        {preview ? <>
          <button type="button" className="btn primary" data-testid="nav-apply" disabled={!!externalChange}
            onClick={() => endPreview(true)}>Применить меню</button>
          <button type="button" className="btn" data-testid="nav-cancel" onClick={() => endPreview(false)}>Отмена</button>
          <span className="hint">Предпросмотр. Изменения ещё не сохранены.</span>
        </> : <>
          <button type="button" className="btn" ref={previewButton} data-testid="nav-preview" onClick={() => {
            setPreview({ baseline: JSON.stringify(saved), draft: saved });
            announce("Предпросмотр меню.");
            requestAnimationFrame(() => list.current?.querySelector<HTMLElement>("button:enabled")?.focus());
          }}><PanelsTopLeft size={16} aria-hidden /> Примерить меню</button>
          <span className="hint">Без предпросмотра изменения применяются сразу.</span>
        </>}
      </div>
      {externalChange && <p className="error" role="alert">Настройки меню изменились. Отмените предпросмотр и откройте его заново.</p>}
      {preview && <div className="nav-preview" data-testid="nav-preview-layout">
        <strong>Вкладки</strong>
        <div>{tabs.map(item => <span key={item.id}><SectionIcon id={item.id} />{item.title}</span>)}</div>
        <strong>Разделы в «Ещё»</strong>
        <div>{more.length ? more.map(item => <span key={item.id}>{item.title}</span>) : "Все видимые разделы на панели"}</div>
      </div>}
      <span className="sr-only" role="status">{announcement}</span>
      <ol className="nav-order" ref={list}>
        {nav.order.map((id, i) => {
          const s = section(id);
          const off = !sectionOn(id);
          const shortcut = shortcuts.findIndex(item => item.id === id);
          return (
            <li key={id} data-testid={`nav-order-${id}`} data-section={id}
              {...menuSection.source(id)}
              {...menuSection.target(source => source !== id, source => move(source, i))}
              onKeyDown={event => {
                if (!event.altKey || event.shiftKey || event.ctrlKey || event.metaKey) return;
                const index = event.key === "ArrowUp" ? i - 1 : event.key === "ArrowDown" ? i + 1
                  : event.key === "Home" ? 0 : event.key === "End" ? nav.order.length - 1 : null;
                if (index === null) return;
                event.preventDefault();
                move(id, index);
              }}>
              <GripVertical size={17} aria-hidden className="muted" />
              <label className="check">
                <input
                  type="checkbox"
                  name={`nav-${id}`}
                  checked={!nav.hidden.includes(id)}
                  disabled={NAV_FIXED.includes(id)}
                  onChange={() => toggle(id)}
                />
                <span>
                  {s.title}
                  {off && <span className="sub">Выключено в «Возможностях»</span>}
                </span>
              </label>
              {shortcut >= 0 && <kbd>Ctrl+{shortcut + 1}</kbd>}
              <span className="nav-order-move">
                <button type="button" className="icon-btn" aria-label={`${s.title}: выше`} title="Выше · Alt + ↑" disabled={i === 0} onClick={() => move(id, i - 1)}>
                  <ArrowUp size={16} aria-hidden />
                </button>
                <button type="button" className="icon-btn" aria-label={`${s.title}: ниже`} title="Ниже · Alt + ↓" disabled={i === nav.order.length - 1} onClick={() => move(id, i + 1)}>
                  <ArrowDown size={16} aria-hidden />
                </button>
              </span>
            </li>
          );
        })}
      </ol>
      <label className="check">
        <input type="checkbox" name="navViewsTop" checked={nav.viewsTop} onChange={(e) => set({ viewsTop: e.target.checked })} />
        <span>«Мои виды» в начале меню «Ещё»</span>
      </label>
      <div className="field">
        <label htmlFor="addMain">Главная кнопка на Главной</label>
        <select id="addMain" name="addMain" ref={mainAction} disabled={!!preview} value={addMain} onChange={(e) => saveAddMain(e.target.value as AddMain)}>
          {ADD_TYPES.map((t) => (
            <option key={t} value={t}>
              {ADD_LABEL[t].replace("+ ", "")}
            </option>
          ))}
        </select>
        <span className="sub muted">Остальные действия открываются стрелкой рядом с кнопкой.</span>
      </div>
      {custom && !preview && (
        <button
          className="btn"
          data-testid="nav-reset"
          onClick={() => {
            mainAction.current?.focus({ preventScroll: true });
            resetNavPrefs();
          }}
        >
          Как было
        </button>
      )}
    </div>
  );
}
