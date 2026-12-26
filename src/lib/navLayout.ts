// Г4 и Г6: своё меню и главная кнопка «+». Настройки вида этого компьютера (localStorage),
// копия уходит в базу через uiPrefs, поэтому переживает перенос и восстановление копии.
import { useEffect, useState } from "react";
import { SECTIONS, type SectionId } from "./sections";
import { pushPrefs } from "./uiPrefs";

export const NAV_KEY = "kazna.navLayout";
export const ADD_KEY = "kazna.addMain";
const NAV_EVENT = "kazna:nav";

/** Порядок меню и Ctrl+1…9 независим от вкладок верхней панели. */
export type NavLayout = { order: SectionId[]; hidden: SectionId[]; viewsTop: boolean; tabs: SectionId[] };
export type AddMain = "expense" | "income" | "transfer";

/** Разделы, которые нельзя убрать из меню: без них не вернуться к настройке. */
export const NAV_FIXED: SectionId[] = ["home", "settings"];
const MOVABLE = SECTIONS.map((s) => s.id).filter((id) => id !== "settings") as SectionId[];

const DEFAULT_TABS: SectionId[] = ["home", "transactions", "calendar", "accounts", "reports"];
export const DEFAULT_NAV: NavLayout = { order: MOVABLE, hidden: [], viewsTop: false, tabs: DEFAULT_TABS };

const isId = (x: unknown): x is SectionId => typeof x === "string" && MOVABLE.includes(x as SectionId);

/** Разобрать сохранённое меню: неизвестные разделы отбрасываются, новые (из обновления) встают в конец. */
export function parseNav(raw: string | null | undefined): NavLayout {
  try {
    const v = JSON.parse(raw || "{}");
    if (!v || typeof v !== "object") return DEFAULT_NAV;
    const order: SectionId[] = Array.isArray(v.order) ? [...new Set((v.order as unknown[]).filter(isId))] : [];
    for (const id of MOVABLE) if (!order.includes(id)) order.push(id);
    const hidden: SectionId[] = Array.isArray(v.hidden) ? [...new Set((v.hidden as unknown[]).filter(isId))].filter((id) => !NAV_FIXED.includes(id)) : [];
    const tabs = Array.isArray(v.tabs)
      ? [...new Set([...(v.tabs as unknown[]).filter(isId), ...DEFAULT_TABS])].slice(0, DEFAULT_TABS.length)
      : DEFAULT_TABS;
    return { order, hidden, viewsTop: v.viewsTop === true, tabs };
  } catch {
    return DEFAULT_NAV;
  }
}

export function isDefaultNav(l: NavLayout): boolean {
  return !l.viewsTop && l.hidden.length === 0 && l.order.every((id, i) => id === DEFAULT_NAV.order[i]) &&
    l.tabs.every((id, i) => id === DEFAULT_TABS[i]);
}

/** Перенос в указанную позицию, независимо от способа ввода. Вкладки на панели не меняются. */
export function moveSection(nav: NavLayout, id: SectionId, index: number): NavLayout {
  const source = nav.order.indexOf(id);
  if (source < 0 || !Number.isInteger(index) || index < 0 || index >= nav.order.length || source === index) return nav;
  const order = [...nav.order];
  order.splice(source, 1);
  order.splice(index, 0, id);
  return { ...nav, order };
}

export function parseAddMain(raw: string | null | undefined): AddMain {
  return raw === "income" || raw === "transfer" ? raw : "expense";
}

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(values: Record<string, string>) {
  for (const [key, value] of Object.entries(values)) {
    try {
      localStorage.setItem(key, value);
    } catch {
      /* без запоминания */
    }
  }
  pushPrefs(values);
  notifyNav();
}

export const savedNav = () => parseNav(read(NAV_KEY));
export const savedAddMain = () => parseAddMain(read(ADD_KEY));
export const saveNav = (l: NavLayout) => write({ [NAV_KEY]: JSON.stringify(l) });
export const saveAddMain = (v: AddMain) => write({ [ADD_KEY]: v });
export const resetNavPrefs = () => write({ [NAV_KEY]: JSON.stringify(DEFAULT_NAV), [ADD_KEY]: "expense" });

/** Сообщить меню и кнопке «+», что настройки пришли из базы (после восстановления копии). */
export const notifyNav = () => window.dispatchEvent(new Event(NAV_EVENT));

/** Текущее меню и главная кнопка; обновляются сразу после изменения в Настройках. */
export function useNavPrefs() {
  const [state, setState] = useState(() => ({ nav: savedNav(), addMain: savedAddMain() }));
  useEffect(() => {
    const on = () => setState({ nav: savedNav(), addMain: savedAddMain() });
    window.addEventListener(NAV_EVENT, on);
    return () => window.removeEventListener(NAV_EVENT, on);
  }, []);
  return state;
}

/** Разделы в порядке меню, без скрытых и выключенных модулей; «Настройки» в конце.
 *  Этот же порядок задаёт Ctrl+1…9. */
export function navSections(l: NavLayout, sectionOn: (id: SectionId) => boolean) {
  const ids = [...l.order.filter((id) => !l.hidden.includes(id)), "settings" as SectionId];
  return ids.filter(sectionOn).map((id) => SECTIONS.find((s) => s.id === id)!);
}

/** Временно заменяем скрытые вкладки доступными, не перезаписывая личный выбор. */
export function splitNavigation(nav: NavLayout, sectionOn: (id: SectionId) => boolean) {
  const sections = navSections(nav, sectionOn).filter(s => s.id !== "settings");
  const extra = sections.filter(s => !nav.tabs.includes(s.id));
  const tabs = nav.tabs.flatMap((id, slot) => {
    const item = sections.find(s => s.id === id) ?? extra.shift();
    return item ? [{ ...item, slot }] : [];
  });
  return { sections, tabs, more: extra };
}

/** Пишем только изменённые позиции. У скрытых вкладок может быть временная замена
 * или пустое место, поэтому номер видимой строки не всегда совпадает с позицией. */
export function replaceTab(draft: SectionId[], tabs: { id: SectionId; slot: number }[], index: number, id: SectionId) {
  const current = tabs[index];
  if (current.id === id) return draft;
  const updated = [...draft];
  const other = tabs.find(item => item.id === id);
  if (other) updated[other.slot] = current.id;
  updated[current.slot] = id;
  return updated;
}
