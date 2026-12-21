import { describe, expect, it, vi } from "vitest";
import { api } from "./api";
import { ADD_KEY, DEFAULT_NAV, isDefaultNav, moveSection, NAV_KEY, navSections, parseAddMain, parseNav, replaceTab, resetNavPrefs, saveAddMain, savedAddMain, savedNav, splitNavigation } from "./navLayout";
import { afterUiPrefsSaved, loadPrefs, prefsToApply, uiPrefsReadRevision } from "./uiPrefs";

const all = () => true;

describe("Панель разделов", () => {
  it("добавляет пять вкладок к старому меню без изменения сочетаний клавиш", () => {
    const nav = parseNav(JSON.stringify({ order: ["debts", "budget", "notes"], viewsTop: true }));
    const { tabs, more } = splitNavigation(nav, all);
    expect(tabs.map(t => t.id)).toEqual(["home", "transactions", "calendar", "accounts", "reports"]);
    expect(more.map(t => t.id)).toEqual(["debts", "budget", "notes", "forecast", "categories"]);
    expect(navSections(nav, all)[0].id).toBe("debts");
    expect(nav.viewsTop).toBe(true);
  });

  it("очищает повторы, неизвестные вкладки и настройки, отсекает избыток", () => {
    const tabs = ["notes", "notes", "none", "settings", "forecast", "calendar", "accounts", "debts", "home"];
    expect(parseNav(JSON.stringify({ tabs })).tabs).toEqual(["notes", "forecast", "calendar", "accounts", "debts"]);
    expect(parseNav('{"tabs":["notes"]}').tabs).toEqual(["notes", "home", "transactions", "calendar", "accounts"]);
  });

  it("сохраняет замены и перестановки независимо от Ctrl+1…9", () => {
    const first = replaceTab(DEFAULT_NAV.tabs, splitNavigation(DEFAULT_NAV, all).tabs, 0, "budget");
    const tabs = replaceTab(first, splitNavigation({ ...DEFAULT_NAV, tabs: first }, all).tabs, 0, "calendar");
    expect(tabs).toEqual(["calendar", "transactions", "budget", "accounts", "reports"]);
    const saved = parseNav(JSON.stringify({ ...DEFAULT_NAV, tabs }));
    expect(isDefaultNav(saved)).toBe(false);
    expect(splitNavigation(saved, all).more[0].id).toBe("home");
    expect(navSections(saved, all)).toEqual(navSections(DEFAULT_NAV, all));
    expect(DEFAULT_NAV.tabs[0]).toBe("home");
  });

  it("скрытый Календарь возвращается на своё место после замены Отчётов", () => {
    const nav = parseNav('{"hidden":["calendar"]}');
    const visible = splitNavigation(nav, all).tabs;
    expect(visible[2].id).toBe("budget");
    const tabs = replaceTab(nav.tabs, visible, 4, "notes");
    const saved = parseNav(JSON.stringify({ ...nav, tabs }));
    expect(saved.tabs).toEqual(["home", "transactions", "calendar", "accounts", "notes"]);
    expect(splitNavigation({ ...saved, hidden: [] }, all).tabs.map(t => t.id)).toEqual(saved.tabs);
  });

  it("переставляет видимые вкладки, сохраняя пустые позиции отключённых модулей", () => {
    const visible = splitNavigation(DEFAULT_NAV, id => ["home", "accounts", "reports"].includes(id)).tabs;
    expect(visible.map(t => t.slot)).toEqual([0, 3, 4]);
    const tabs = replaceTab(DEFAULT_NAV.tabs, visible, 1, "reports");
    expect(tabs).toEqual(["home", "transactions", "calendar", "reports", "accounts"]);
  });

  it("переставляет выбранную временную замену без перезаписи остальных скрытых вкладок", () => {
    const nav = parseNav('{"hidden":["calendar","reports"]}');
    const visible = splitNavigation(nav, all).tabs;
    const tabs = replaceTab(nav.tabs, visible, 0, "budget");
    expect(tabs).toEqual(["budget", "transactions", "home", "accounts", "reports"]);
  });

  it("временно подставляет доступные разделы, даже когда их меньше пяти", () => {
    const nav = parseNav('{"hidden":["calendar"]}');
    const { tabs, more } = splitNavigation(nav, id => id !== "reports");
    expect(tabs.map(t => t.id)).toEqual(["home", "transactions", "budget", "accounts", "forecast"]);
    expect(more.map(t => t.id)).toEqual(["debts", "categories", "notes"]);
    const few = splitNavigation(nav, id => ["home", "calendar", "debts", "accounts"].includes(id));
    expect(few.tabs.map(t => t.id)).toEqual(["home", "debts", "accounts"]);
    expect(few.more).toEqual([]);
    expect(splitNavigation({ ...nav, hidden: [] }, all).tabs.map(t => t.id)).toEqual(DEFAULT_NAV.tabs);
  });
});

describe("Г4: своё меню", () => {
  it("предпросмотр переносит раздел в начало и конец без записи, сохранение не меняет вкладки", () => {
    const nav = parseNav('{"hidden":["calendar"], "viewsTop":true}');
    const before = JSON.stringify(nav);
    const draft = moveSection(nav, "notes", 0);
    const active = (id: string) => id !== "forecast";
    expect(navSections(draft, active)[0].id).toBe("notes");
    // Временно заменяет скрытый календарь. После включения снова первая в «Ещё».
    expect(splitNavigation(draft, active).tabs[2].id).toBe("notes");
    expect(splitNavigation({ ...draft, hidden: [] }, active).more[0].id).toBe("notes");
    expect(parseNav(JSON.stringify(draft))).toEqual(draft);
    expect(draft.tabs).toBe(nav.tabs);
    expect(draft.hidden).toEqual(["calendar"]);
    expect(draft.viewsTop).toBe(true);
    expect(moveSection(draft, "notes", nav.order.length - 1)).toEqual(nav);
    expect(JSON.stringify(nav)).toBe(before);
  });

  it("не переставляет недоступные позиции и не добавляет в список «Настройки»", () => {
    for (const index of [-1, 0, DEFAULT_NAV.order.length]) expect(moveSection(DEFAULT_NAV, "home", index)).toBe(DEFAULT_NAV);
    expect(moveSection(DEFAULT_NAV, "settings", 2)).toBe(DEFAULT_NAV);
  });

  it("пустое или испорченное значение — меню как было", () => {
    expect(parseNav(null)).toEqual(DEFAULT_NAV);
    expect(parseNav("{не json")).toEqual(DEFAULT_NAV);
    expect(isDefaultNav(parseNav(""))).toBe(true);
  });

  it("неизвестные разделы отбрасываются, новые встают в конец, Главную и Настройки не скрыть", () => {
    const l = parseNav(JSON.stringify({ order: ["budget", "budget", "nope", "home"], hidden: ["home", "settings", "notes", "x"] }));
    expect(l.order.slice(0, 2)).toEqual(["budget", "home"]);
    expect(l.order).toHaveLength(DEFAULT_NAV.order.length);
    expect(l.order).not.toContain("settings");
    expect(l.hidden).toEqual(["notes"]);
    expect(isDefaultNav(l)).toBe(false);
  });

  it("меню: свой порядок, без скрытых и выключенных модулей, Настройки последними", () => {
    const l = parseNav(JSON.stringify({ order: ["accounts", "home"], hidden: ["calendar"] }));
    const ids = navSections(l, (id) => id !== "notes").map((s) => s.id);
    expect(ids.slice(0, 2)).toEqual(["accounts", "home"]);
    expect(ids).not.toContain("calendar");
    expect(ids).not.toContain("notes");
    expect(ids.at(-1)).toBe("settings");
    expect(navSections(DEFAULT_NAV, all).map((s) => s.id)[0]).toBe("home");
  });

  it("Г6: главная кнопка — расход, если не выбрано иное", () => {
    expect(parseAddMain(null)).toBe("expense");
    expect(parseAddMain("income")).toBe("income");
    expect(parseAddMain("bad")).toBe("expense");
  });

  it("сбрасывает меню и кнопку одним снимком после предыдущего сохранения", async () => {
    const compact = JSON.stringify({ ...DEFAULT_NAV, hidden: ["calendar"] });
    const mem = new Map([[NAV_KEY, compact], [ADD_KEY, "expense"]]);
    const storage = { getItem: (key: string) => mem.get(key) ?? null, setItem: (key: string, value: string) => void mem.set(key, value) };
    const dispatchEvent = vi.fn(() => ({ nav: savedNav(), add: savedAddMain() }));
    vi.stubGlobal("localStorage", storage);
    vi.stubGlobal("window", { dispatchEvent });
    let finishPrevious: () => void = () => {};
    const previous = new Promise<void>((resolve) => { finishPrevious = resolve; });
    const persist = vi.spyOn(api, "setSetting").mockImplementationOnce(() => previous).mockResolvedValue(undefined);
    try {
      loadPrefs(JSON.stringify(Object.fromEntries(mem)), storage);
      const earlierRead = uiPrefsReadRevision();
      saveAddMain("transfer");
      await vi.waitFor(() => expect(persist).toHaveBeenCalledTimes(1));
      dispatchEvent.mockClear();
      resetNavPrefs();
      expect(dispatchEvent).toHaveBeenCalledTimes(1);
      expect(dispatchEvent.mock.results[0].value).toEqual({ nav: DEFAULT_NAV, add: "expense" });
      const old = JSON.stringify({ [NAV_KEY]: compact, [ADD_KEY]: "transfer" });
      const restore = vi.fn(async () => {
        expect(persist).toHaveBeenCalledTimes(2);
        expect(uiPrefsReadRevision()).toBeNull();
      });
      const replacement = afterUiPrefsSaved(restore);
      await Promise.resolve();
      expect(restore).not.toHaveBeenCalled();
      expect(persist).toHaveBeenCalledExactlyOnceWith("ui_prefs", old);
      expect(prefsToApply(old)).toBe(false);
      finishPrevious();
      await replacement;
      expect(restore).toHaveBeenCalledOnce();
      expect(uiPrefsReadRevision()).not.toEqual(earlierRead);
      expect(persist).toHaveBeenCalledTimes(2);
      expect(JSON.parse(persist.mock.calls[1][1])).toEqual({ [NAV_KEY]: JSON.stringify(DEFAULT_NAV), [ADD_KEY]: "expense" });
    } finally {
      finishPrevious();
      persist.mockRestore();
      vi.unstubAllGlobals();
    }
  });
});
