import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { EventsCard } from "../components/Events";
import { BaseMoney } from "../components/Money";
import { Palette } from "../components/Palette";
import { Accounts } from "../screens/Accounts";
import { api } from "./api";
import { today } from "./dates";
import { loadPrefs, pushPref, uiPrefsReadRevision } from "./uiPrefs";

// Имитируем только набранный текст и значение после задержки поиска.
// React рендерит настоящие компоненты без окна Tauri и обращения к базе.
const search = vi.hoisted(() => ({
  initial: [] as string[],
  editing: null as object | null,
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
  Modal: ({ title, children }: { title: string; children: ReactElement<{ onSubmit: typeof search.submit }> }) => {
    if (title === "Счёт") search.submit = children.props.onSubmit;
    return null;
  },
}));

function render(element: ReactElement, hidden: boolean, text = "", debounced = text, currencyReady = true) {
  const client = new QueryClient();
  client.setQueryData(["settings"], {
    settings: { base_currency: "JPY", hide_amounts: hidden ? "1" : "0", hints: "0" },
    prefsRevision: 0,
  });
  if (currencyReady) client.setQueryData(["currencies"], [{ code: "JPY", symbol: "¥", minorUnits: 0 }]);
  client.setQueryData(["events"], [{
    id: "ev", name: "Отпуск", state: "past", startDate: "2026-03-01", endDate: "2026-03-03",
    budget: 45678, spent: 11223, baseSymbol: "¥", baseMinorUnits: 0, unassigned: 0,
  }]);
  client.setQueryData(["accounts", false, today()], [{
    id: "acc", name: "Синтетика", balance: 12345, currencySymbol: "¥", minorUnits: 0,
  }]);
  client.setQueryData(["paletteTxns", "Синтетика"], {
    items: [{ id: "tx", payee: "Синтетика Тест", amount: 98765, date: "2026-03-01", currencySymbol: "¥", minorUnits: 0 }],
  });
  search.initial = text ? [text, debounced] : [];
  try {
    return renderToStaticMarkup(createElement(QueryClientProvider, { client }, element)).replace(/\s/g, "");
  } finally {
    search.initial = [];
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

function accountSubmission(currencyReady: boolean) {
  search.record.mockReset();
  search.submit = null;
  search.editing = {
    id: "acc", name: "Синтетика", type: "debit", currencyCode: "JPY", openingBalance: 12345,
    openingDate: "2026-03-01", minorUnits: 0,
  };
  render(createElement(Accounts), true, "", "", currencyReady);
  const submit = search.submit as typeof search.submit | ((event: { preventDefault(): void }) => void);
  if (!submit) throw new Error("Не найден обработчик формы счёта");
  submit({ preventDefault() {} });
  return search.record.mock.calls[0]?.[0]?.openingBalance;
}

it("контроль аудита — с загруженным справочником сумма JPY сохраняется точно", () => {
  expect(accountSubmission(true)).toBe(12345);
});

// AUDIT_STRICT=1 запускает эти же проверки с обычными утверждениями.
const defect = process.env.AUDIT_STRICT === "1" ? it : it.fails;
defect("неизменённый остаток JPY не умножается на 100 без справочника", () => {
  expect(accountSubmission(false)).not.toBe(1234500);
});
defect("Ctrl+H скрывает остаток счёта в результатах Ctrl+K", () => {
  expect(render(createElement(Palette), true, "Синтетика")).not.toContain("12345¥");
});
defect("Ctrl+H скрывает сумму операции в результатах Ctrl+K", () => {
  expect(render(createElement(Palette), true, "Синтетика")).not.toContain("98765¥");
});
defect("Ctrl+H скрывает плановый бюджет события", () => {
  expect(render(createElement(EventsCard), true)).not.toContain("45678¥");
});
defect("до загрузки валют сумма JPY не выводится в рублях", () => {
  expect(render(createElement(BaseMoney, { amount: 12345 }), false, "", "", false)).not.toContain("123,45₽");
});
defect("в течение задержки поиска не предлагается операция из прошлого запроса", () => {
  expect(render(createElement(Palette), false, "zzz000", "Синтетика")).not.toContain("СинтетикаТест");
});

defect("после ошибки записи темы повторный выбор повторяет запись в бюджет", async () => {
  const key = "p-treasury-theme";
  const persist = vi.spyOn(api, "setSetting")
    .mockRejectedValueOnce(new Error("Нет места"))
    .mockResolvedValue(undefined);
  try {
    loadPrefs(JSON.stringify({ [key]: "light" }), { getItem: () => null, setItem: () => {} });
    pushPref(key, "dark");
    await vi.waitFor(() => expect(uiPrefsReadRevision()).not.toBeNull());
    pushPref(key, "dark");
    await vi.waitFor(() => expect(uiPrefsReadRevision()).not.toBeNull());
    expect(persist).toHaveBeenCalledTimes(2);
  } finally {
    persist.mockRestore();
  }
});
