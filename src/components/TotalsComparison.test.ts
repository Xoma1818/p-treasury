import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import type { ComparisonInput, ComparisonRow, TotalsComparison } from "../lib/api";
import { today } from "../lib/dates";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { ComparisonEntries, comparisonGroups, TotalsComparisonDialog } from "./TotalsComparison";

const row: ComparisonRow = {
  ids: ["one"], date: "2025-01-19", payee: "Учебный магазин", reason: "Нет отметки банка",
  regularIncome: 0, regularExpense: 12345, bankIncome: 0, bankExpense: 0,
};
const input: ComparisonInput = { from: "2025-01-01", to: "2025-01-31", accountId: "card", counted: false, withoutTransfers: true };
const bank = { baseCurrency: "RUB", count: 1, income: 67891, expense: 0, total: 67891, missingRates: [] };
const data: TotalsComparison = {
  regular: { ...bank, expense: 12345, total: 55546 }, bank, rows: [row],
};

afterEach(() => vi.unstubAllGlobals());

function render(scope: ComparisonInput, result: TotalsComparison, hide?: boolean) {
  vi.stubGlobal("document", { activeElement: null });
  vi.stubGlobal("HTMLElement", class {});
  const client = new QueryClient();
  client.setQueryData(["compareTotals", currentBudgetGeneration(), scope], result);
  client.setQueryData(["accounts", true, today()], [{ id: "card", name: "Учебная карта" }]);
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  if (hide !== undefined) client.setQueryData(["settings"], { settings: { hide_amounts: hide ? "1" : "0" } });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(TotalsComparisonDialog, { input: scope, onClose: () => {} })));
}

it("сохраняет встречные расхождения и считает «Как в банке» минус Kazna отдельно для доходов и расходов", () => {
  const opposite = { ...row, ids: ["two"], regularExpense: 0, bankExpense: 12345 };
  const transfer = { ...row, ids: ["three"], reason: "Перевод", regularExpense: 800, regularIncome: 2500, bankIncome: 100 };
  expect(comparisonGroups([row, transfer, opposite])).toEqual([
    { reason: row.reason, rows: [row, opposite], income: 0, expense: 0 },
    { reason: transfer.reason, rows: [transfer], income: -2400, expense: -800 },
  ]);
});

it("суммирует все позиции, но не выводит тысячи деталей до раскрытия группы", () => {
  const rows = Array.from({ length: 2701 }, (_, index) => ({ ...row, ids: [String(index)] }));
  expect(comparisonGroups(rows)?.[0].expense).toBe(-12345 * 2701);
  const html = render(input, { ...data, rows }, false);
  expect(html).toMatch(/Нет отметки банка\s·\s2701/);
  expect(html).not.toContain("Учебный магазин");
  expect(html).not.toContain("comparison-position");
});

it("показывает счёт, период, направление разницы и особенности каждого режима", () => {
  const html = render(input, data, false);
  expect(html).toContain("Учебная карта · 01.01.2025 – 31.01.2025");
  expect(html).toContain("даты движения денег");
  expect(html).toContain("всю категорию");
  expect(html).toContain("−123,45");
  expect(html).toContain("678,91");
  const home = render({ counted: true, withoutTransfers: false }, data, false);
  expect(home).toContain("Все счета · За всё время");
  expect(home).toContain("доли расходов");
  expect(home).toContain("настройки переводов");
});

it("не объявляет совпадение при отсутствии курса, разных валютах или потере точности", () => {
  const match = { regular: bank, bank, rows: [] };
  expect(render(input, match, false)).toContain("совпадают");
  const partial = render(input, { ...match, regular: { ...bank, missingRates: ["EUR"] } }, false);
  expect(partial).toContain("Добавьте курсы для EUR");
  expect(partial).not.toContain("совпадают");
  expect(render(input, { ...match, bank: { ...bank, baseCurrency: "USD" } }, false)).toContain("Проверьте выбор");
  expect(comparisonGroups([{ ...row, bankIncome: Number.MAX_SAFE_INTEGER + 1 }])).toBeNull();
  expect(comparisonGroups([{ ...row, bankIncome: Number.MAX_SAFE_INTEGER }, { ...row, bankIncome: 1 }])).toBeNull();
});

it("скрывает суммы в обеих колонках, разницах и группах до загрузки настроек и в режиме приватности", () => {
  for (const hide of [true, undefined]) {
    const html = render(input, data, hide);
    expect(html.match(/•••/g)).toHaveLength(8);
    expect(html).not.toMatch(/123,45|678,91/);
  }
});

it("раскрывает возврат за пределами периода по ID без ограничения датой и счётом", () => {
  const client = new QueryClient();
  const ids = ["purchase", "refund"];
  const key = ["comparisonEntries", currentBudgetGeneration(), { paymentIds: ids, bankMode: true }];
  const account = { id: "card", currencyCode: "RUB", currencySymbol: "₽", minorUnits: 2, name: "Учебная карта" };
  const txn = { ...account, accountName: account.name, id: ids[0], type: "expense", date: "2025-01-31", amount: 8765 };
  client.setQueryData(["accounts", true, today()], [account]);
  client.setQueryData(key, { total: 2, items: [txn, {
    ...txn, id: ids[1], type: "income", date: "2025-02-01", amount: 1234, refund: true,
    bankLegs: [{ accountId: "card", date: "2025-02-02", signedAmount: 1235,
      inclusionOverride: null, inAnalytics: true, refundPurchaseDate: txn.date }],
  }] });
  const markup = () => renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(ComparisonEntries, { ids, input })));
  expect(markup()).not.toMatch(/87,65|12,34|12,35/);
  client.setQueryData(["settings"], { settings: { hide_amounts: "0" } });
  const html = markup();
  expect(html).toContain("01.02.2025 · Возврат · вне периода");
  expect(html).toContain("к покупке от 31.01.2025");
  expect(html).toContain("Выписка от 02.02.2025");
  for (const amount of ["−87,65", "+12,34", "+12,35"]) expect(html).toContain(amount);
});
