import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, Fragment, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { AheadCard } from "../components/Ahead";
import { AssetsCard } from "../components/Assets";
import { EventsCard } from "../components/Events";
import { CurrencyWarning, useFormCurrency } from "../components/FormCurrency";
import { GoalsCard } from "../components/Goals";
import { navigateFromShortcut } from "../components/Modal";
import { BaseMoney } from "../components/Money";
import { Palette } from "../components/Palette";
import { Accounts } from "../screens/Accounts";
import { Debts } from "../screens/Debts";
import { FxGain } from "../screens/FxGain";
import { api } from "./api";
import { limitDraft } from "./budgetLevel";
import { today } from "./dates";
import { KEYS_KEY } from "./keymap";
import { useUi } from "./store";
import { afterUiPrefsSaved, currentBudgetGeneration, loadPrefs, prefsToApply, prefsWrite, pushPref, retryPrefs, uiPrefsReadRevision } from "./uiPrefs";

// Имитируем только набранный текст и значение после задержки поиска.
// React рендерит настоящие компоненты без окна Tauri и обращения к базе.
const search = vi.hoisted(() => ({
  initial: [] as string[],
  editing: null as object | "new" | null,
  submit: null as null | ((event: { preventDefault(): void }) => void),
  record: vi.fn(),
}));
vi.mock("react", async importOriginal => {
  const react = await importOriginal<typeof import("react")>();
  return {
    ...react,
    useState: (value: unknown) => {
      if (value === null && search.editing) {
        value = search.editing;
        search.editing = null;
      }
      return react.useState(value === "" && search.initial.length ? search.initial.shift() : value);
    },
  };
});
// Отправляем форму настоящим обработчиком, подменяя только запись в базу.
vi.mock("./useAction", () => ({ useAction: () => ({ run: search.record }) }));
vi.mock("../components/Modal", async importOriginal => ({
  ...await importOriginal<typeof import("../components/Modal")>(),
  Modal: ({ children }: { children: ReactElement<{ onSubmit: typeof search.submit }> }) => {
    search.submit = children.props.onSubmit;
    return children;
  },
}));

// Серверный рендер получает уже загруженный ответ, без автоматического запроса при монтировании.
const paletteClient = () => new QueryClient({ defaultOptions: { queries: { refetchOnMount: false, retry: false } } });

function render(element: ReactElement, hidden: boolean | undefined, text = "", debounced = text, currencyReady = true) {
  const client = paletteClient();
  if (hidden !== undefined) client.setQueryData(["settings"], {
    settings: { base_currency: "JPY", hide_amounts: hidden ? "1" : "0", hints: "0" },
    prefsRevision: 0,
  });
  if (currencyReady) client.setQueryData(["currencies"], [{ code: "JPY", symbol: "¥", minorUnits: 0 }]);
  client.setQueryData(["events"], [{
    id: "ev", name: "Отпуск", state: "past", startDate: "2026-03-01", endDate: "2026-03-03",
    budget: 45678, spent: 11223, baseSymbol: "¥", baseMinorUnits: 0, unassigned: 0,
  }]);
  const palette = ["palette", currentBudgetGeneration()];
  client.setQueryData([...palette, "accounts", today()], [{
    id: "acc", name: "Синтетика", balance: 12345, currencySymbol: "¥", minorUnits: 0,
  }]);
  client.setQueryData([...palette, "transactions", "Синтетика"], {
    items: [{ id: "tx", payee: "Синтетика Тест", amount: 98765, date: "2026-03-01", currencySymbol: "¥", minorUnits: 0 }],
  });
  client.setQueryData([...palette, "globalSearch", "Синтетика"], [{ kind: "note", id: "n", title: "Синтетика Заметка" }]);
  search.initial = text ? [text, debounced] : [];
  try {
    return renderToStaticMarkup(createElement(QueryClientProvider, { client }, element)).replace(/\s/g, "");
  } finally {
    search.initial = [];
    search.editing = null;
    client.clear();
  }
}

it("контроль аудита — синтетические суммы видны при включённом показе", () => {
  const visible = render(createElement(Palette), false, "Синтетика");
  expect(visible).toContain("12345¥");
  expect(visible).toContain("98765¥");
  const events = render(createElement(EventsCard), false);
  expect(events).toContain("45678¥");
  expect(events).toContain("11223¥");
  expect(render(createElement(BaseMoney, { amount: 12345 }), false)).toContain("12345¥");
});

function submitForm(element: ReactElement, editing: object | "new", currencyReady: boolean) {
  search.record.mockReset();
  search.submit = null;
  search.editing = editing;
  const html = render(element, true, "", "", currencyReady);
  const submit = search.submit as typeof search.submit | ((event: { preventDefault(): void }) => void);
  if (!submit) throw new Error("Не найден обработчик формы");
  submit({ preventDefault() {} });
  return html;
}

const yen = { id: "a", name: "Синтетика", currencyCode: "JPY", minorUnits: 0 };
it("неизменённый остаток JPY сохраняется без справочника", () => {
  submitForm(createElement(Accounts), { ...yen, type: "debit", openingBalance: 12345, openingDate: "2026-03-01" }, false);
  expect(search.record).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ openingBalance: 12345 }));
});

it.each([true, false])("остаток и кредитный лимит JPY сохраняются точно, справочник загружен — %s", ready => {
  submitForm(createElement(Accounts), { ...yen, type: "credit", openingBalance: -12345, creditLimit: 43210, openingDate: "2026-03-01" }, ready);
  expect(search.record).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ openingBalance: -12345, creditLimit: 43210 }));
});

it("при смене валюты разбирает сумму только с точностью новой валюты", () => {
  function Change() {
    const updated = useFormCurrency("JPY", { currencyCode: "RUB", minorUnits: 2 });
    return String(updated.parse("12345", 1234500));
  }
  expect(render(createElement(Change), false, "", "", false)).toBe("null");
  expect(render(createElement(Change), false)).toBe("12345");
});

it("счёт без известной точности создать нельзя даже отправкой формы", () => {
  submitForm(createElement(Accounts), "new", false);
  expect(search.record).not.toHaveBeenCalled();
});

it("без справочника скрытые оценка, цель и бюджет события сохраняют точность JPY", () => {
  const asset = submitForm(createElement(AssetsCard), { ...yen, value: 32145, history: [] }, false);
  expect(asset).not.toContain("32145");
  expect(asset).toContain('value="•••"');
  expect(search.record).toHaveBeenCalledExactlyOnceWith(32145);
  const goal = submitForm(createElement(GoalsCard), { ...yen, target: 81354, fundingMode: "monthly", monthlyAmount: 12932 }, false);
  expect(goal).not.toMatch(/81354|12932/);
  expect(goal.match(/value="•••"/g)).toHaveLength(2);
  expect(search.record).toHaveBeenCalledExactlyOnceWith(81354, { mode: "monthly", amount: 12932 });
  const event = submitForm(createElement(EventsCard), { ...yen, baseMinorUnits: 0, baseSymbol: "¥", budget: 45678 }, false);
  expect(event).not.toContain("45678");
  expect(event).toContain('value="•••"');
  expect(search.record).toHaveBeenCalledExactlyOnceWith(45678);
});

it("Ctrl+H скрывает остаток счёта в результатах Ctrl+K", () => {
  expect(render(createElement(Palette), true, "Синтетика")).not.toContain("12345¥");
});
it("Ctrl+H скрывает сумму операции в результатах Ctrl+K", () => {
  expect(render(createElement(Palette), true, "Синтетика")).not.toContain("98765¥");
});
it("Ctrl+H скрывает плановый бюджет события", () => {
  expect(render(createElement(EventsCard), true)).not.toContain("45678¥");
});
it("до загрузки настроек поиск и события скрывают суммы", () => {
  expect(render(createElement(Palette), undefined, "Синтетика")).not.toMatch(/12345|98765/);
  expect(render(createElement(EventsCard), undefined)).not.toMatch(/45678|11223/);
});
it("до загрузки валют вместо суммы JPY остаётся прочерк", () => {
  expect(render(createElement(BaseMoney, { amount: 12345 }), false, "", "", false)).toBe("<span>—</span>");
});

it("ошибка справочника даёт одну кнопку повторной загрузки для нескольких сумм", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retryOnMount: false } } });
  client.setQueryData(["settings"], { settings: { base_currency: "JPY", hide_amounts: "0" } });
  await expect(client.fetchQuery({ queryKey: ["currencies"], queryFn: async () => { throw Error("Нет доступа"); }, retry: false })).rejects.toThrow();
  const value = createElement(BaseMoney, { amount: 12345 });
  const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(Fragment, null, createElement(CurrencyWarning), value, value)));
  expect(html.match(/Повторить загрузку/g)).toHaveLength(1);
  expect(html).not.toContain("₽");
  client.clear();
});

it("к записям, платежу, валютным операциям и прогнозу ведут подписанные кнопки", () => {
  const client = new QueryClient();
  const period = { month: "2026-03", start: "2026-03-01", end: "2026-03-31" };
  const debt = { ...yen, counterparty: "Банк", repaymentType: "annuity", principal: 15000, outstanding: 10000 };
  client.setQueryData(["settings"], { settings: { base_currency: "JPY", hints: "0", hide_amounts: "1" } });
  client.setQueryData(["assets"], [{ ...yen, valuedOn: period.start, history: [], value: 50000, kind: "realty" }]);
  client.setQueryData(["forecast", null, today()], { liquid: 12345, months: [{ ...period, closing: 12345 }] });
  client.setQueryData(["reportFx", period.start, period.end], { rows: [{ ...yen, accountId: "a", endBalance: 1 }], missingRates: [] });
  client.setQueryData(["debts"], [debt]);
  client.setQueryData(["debtSummary"], { missingRates: [], upcoming: [{ ...debt, scheduleId: "p", debtId: "a", dueDate: period.end, payment: 5000 }] });
  const html = renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(Fragment, null,
    createElement(AssetsCard), createElement(AheadCard), createElement(Debts), createElement(FxGain, { period }))));
  for (const label of ["Изменить имущество", "Открыть прогноз", "Открыть долг «Банк»", "Открыть долг «Банк», платёж", "Открыть операции счёта"]) {
    expect(html).toMatch(new RegExp(`<button[^>]+aria-label="${label}`));
  }
  client.clear();
});

it("поиск отсекает заметку и операцию прошлого запроса сразу при изменении текста", () => {
  expect(render(createElement(Palette), false, "Синтетика")).toContain("СинтетикаЗаметка");
  expect(render(createElement(Palette), false, "zzz000", "Синтетика")).not.toContain("Синтетика");
});

it("повторный поиск после восстановления не открывает старую запись даже с тем же ID", async () => {
  const client = paletteClient();
  const query = "Тест42";
  const key = () => ["palette", currentBudgetGeneration(), "transactions", query];
  const result = (payee: string) => ({ items: [{ id: "one", payee, amount: 500, date: today() }] });
  const original = useUi.getState();
  let enter!: () => void;
  function Capture() {
    const palette = Palette();
    const input = palette.props.children.props.children[0].props;
    enter = () => input.onKeyDown({ key: "Enter", nativeEvent: {}, preventDefault() {} });
    return palette;
  }
  const read = () => {
    search.initial = [query, query];
    return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(Capture)));
  };
  try {
    client.setQueryData(key(), result("Старый платёж"));
    expect(read()).toContain("Старый платёж");
    const oldEnter = enter;
    const old = ["palette", currentBudgetGeneration()];
    client.setQueryData([...old, "globalSearch", query], [{ kind: "note", id: "n", title: "Старая заметка" }]);
    client.setQueryData([...old, "accounts", today()], [{ id: "a", name: query + " Старый счёт", balance: 0 }]);
    client.setQueryData([...old, "categories"], [{ id: "c", name: query + " Старая категория" }]);
    client.setQueryData([...old, "views"], [{ id: "v", name: query + " Старый вид" }]);
    expect(read().match(/Стар[аы][яй]/g)).toHaveLength(5);
    const restore = afterUiPrefsSaved(async () => {});
    oldEnter();
    expect(read()).not.toContain("Стар");
    await restore;
    oldEnter();
    expect(read()).not.toContain("Стар");
    expect(useUi.getState().txnForm).toBeNull();

    client.setQueryData(key(), result("Вчерашняя выдача"));
    let reject!: (e: Error) => void;
    const pending = client.fetchQuery({ queryKey: key(), queryFn: () => new Promise<never>((_, fail) => { reject = fail; }) });
    expect(read()).not.toContain("Вчерашняя выдача");
    enter();
    reject(new Error("Недоступно"));
    await expect(pending).rejects.toThrow("Недоступно");
    expect(read()).not.toContain("Вчерашняя выдача");
    enter();
    expect(useUi.getState().txnForm).toBeNull();
    await client.fetchQuery({ queryKey: key(), queryFn: async () => result("Новый платёж") });
    expect(read()).toContain("Новый платёж");
    enter();
    expect(useUi.getState().txnForm).toMatchObject({ mode: "edit", txn: { payee: "Новый платёж" } });
  } finally {
    search.initial = [];
    useUi.setState(original, true);
    client.clear();
  }
});

it("поиск подсказывает назначенные клавиши и не показывает отключённые", () => {
  const keys = { newTransfer: "F7", newExpense: "", newIncome: "F9", help: "F6", hideAmounts: "Ctrl+J" };
  vi.stubGlobal("localStorage", { getItem: (key: string) => key === KEYS_KEY ? JSON.stringify(keys) : null });
  try {
    const palette = render(createElement(Palette), false);
    expect(palette).toContain("F7");
    expect(palette).toContain("F9");
    expect(palette).not.toMatch(/Ctrl\+[NT]/);
    expect(render(createElement(Palette), false, "скрыть суммы")).toContain("Ctrl+J");
    expect(render(createElement(Palette), false, "горячие клавиши")).toContain("F6");
  } finally { vi.unstubAllGlobals(); }
});

it("смена раздела клавишами не обходит активную запись, вложенное окно или чужой диалог", () => {
  const next = vi.fn();
  const dialog = {};
  const doc = { querySelector: vi.fn(), querySelectorAll: vi.fn(() => [] as object[]) };
  vi.stubGlobal("document", doc);
  try {
    doc.querySelector.mockReturnValueOnce({});
    navigateFromShortcut(next);
    doc.querySelectorAll.mockReturnValueOnce([dialog, {}]).mockReturnValueOnce([dialog]);
    navigateFromShortcut(next);
    navigateFromShortcut(next);
    expect(next).not.toHaveBeenCalled();
    navigateFromShortcut(next);
    expect(next).toHaveBeenCalledOnce();
  } finally { vi.unstubAllGlobals(); }
});

it("лимит 7 000 → 14 000 не пересчитывается в неделю по прежней сумме", () => {
  const draft = (shown: number, busy: boolean) => limitDraft("14000", "month", 2, shown, busy);
  expect(draft(700000, false)).toEqual({ value: 1400000, canSwitch: false });
  expect(draft(700000, true).canSwitch).toBe(false);
  expect(draft(1400000, true).canSwitch).toBe(false);
  expect(draft(1400000, false).canSwitch).toBe(true);
  expect(limitDraft("12,5%", "percent", 0, 1250, false).canSwitch).toBe(true);
  expect(limitDraft("", "week", 0, 0, false).canSwitch).toBe(false);
});

it("после ошибки записи темы повторный выбор повторяет запись в бюджет", async () => {
  const key = "p-treasury-theme";
  const persist = vi.spyOn(api, "setSetting")
    .mockRejectedValueOnce(new Error("Нет места"))
    .mockResolvedValue(undefined);
  try {
    loadPrefs(JSON.stringify({ [key]: "light" }), { getItem: () => null, setItem: () => {} });
    pushPref(key, "dark");
    await vi.waitFor(() => expect(uiPrefsReadRevision()).not.toBeNull());
    expect(prefsWrite.getState().failed).toBe(true);
    expect(prefsToApply(JSON.stringify({ [key]: "light" }))).toBe(false);
    pushPref(key, "dark");
    await vi.waitFor(() => expect(uiPrefsReadRevision()).not.toBeNull());
    expect(persist).toHaveBeenCalledTimes(2);
    expect(prefsWrite.getState().failed).toBe(false);
    expect(prefsToApply(JSON.stringify({ [key]: "dark" }))).toBe(false);
  } finally {
    persist.mockRestore();
  }
});

it("повтор сохраняет последний снимок один раз и не переносит его в другой бюджет", async () => {
  const persist = vi.spyOn(api, "setSetting").mockRejectedValue(new Error("Нет места"));
  try {
    loadPrefs("{}", { getItem: () => null, setItem: () => {} });
    pushPref("p-treasury-scale", "130");
    await vi.waitFor(() => expect(uiPrefsReadRevision()).not.toBeNull());
    retryPrefs();
    retryPrefs();
    await afterUiPrefsSaved(async () => {});
    expect(persist).toHaveBeenCalledTimes(2);
    expect(persist.mock.calls[0]).toEqual(persist.mock.calls[1]);
    retryPrefs();
    expect(uiPrefsReadRevision()).not.toBeNull();
    expect(prefsWrite.getState().failed).toBe(false);
    expect(prefsToApply("{}")).toBe(true);
  } finally { persist.mockRestore(); }
});
