import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { MonthComparison, MonthTotals } from "../lib/monthComparison";
import { today } from "../lib/dates";
import { MonthSnapshot } from "./MonthSnapshot";

const before: MonthTotals = {
  start: "2026-11-01", end: "2026-11-30", startDay: 1, accountIds: ["a"],
  baseCurrency: "RUB", currencySymbol: "₽", minorUnits: 2,
  withoutTransfers: false, transferSettings: { toPeople: true },
  report: { income: 0, expense: 1_000_000, incomplete: false },
  bank: { income: 0, expense: 1_000_000, incomplete: false },
  bankRows: 1,
  reportMissing: [], bankMissing: [],
};
const now = { ...before, bank: { ...before.bank, expense: 900_000 } };
const comparison: MonthComparison = {
  before, now, changes: [{
    ids: ["a", "b"], reasons: ["В банковском итоге изменился возврат за покупку"],
    previousDate: null, date: "2026-11-07", countedDate: "2026-11-07", bankDate: "2026-11-06",
    refundDates: ["2026-12-09"], reportBefore: before.report, reportNow: now.report, bankBefore: before.bank, bankNow: now.bank,
  }],
};

function render(data: MonthComparison | null, hidden = false, closed = true) {
  const client = new QueryClient();
  client.setQueryData(["settings"], { settings: { hide_amounts: hidden ? "1" : "0" } });
  client.setQueryData(["accounts", true, today()], [{ id: "a", name: "Карта", currencyCode: "RUB" }]);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(MonthSnapshot, { comparison: data, closed, pending: false, busy: false, onOpen() {}, onSelect() {} })));
}

it("показывает дату списания, дату покупки в банке, день зачисления и обе связанные записи", () => {
  const html = render(comparison);
  for (const text of ["При закрытии", "Сейчас", "07.11.2026", "06.11.2026", "09.12.2026", "Открыть связанные операции"]) {
    expect(html).toContain(text);
  }
  expect(html).toMatch(/10\s000/);
  expect(html).toMatch(/9\s000/);
  expect(html).toMatch(/−1\s000/);
  const masked = render(comparison, true);
  expect(masked).toContain("•••");
  expect(masked).not.toMatch(/000|₽/);
});

it("не показывает ложную разницу при неизвестной истории, пропуске курса и смене валюты", () => {
  expect(render(null)).toContain("суммы не сохранялись");
  expect(render({ ...comparison, now: { ...now, baseCurrency: "USD", currencySymbol: "$" } })).not.toMatch(/−1\s000/);
  const missing = render({ ...comparison, changes: [], now: { ...now, bankMissing: ["USD"], bank: { ...now.bank, incomplete: true } } });
  expect(missing).toContain("не хватило курсов USD");
  expect(missing).not.toMatch(/−1\s000/);
});

it("выбор доступен до закрытия, изменения настроек видны и без новой операции", () => {
  const preview = render({ before: null, now, changes: [] }, false, false);
  expect(preview).toContain("Выбрать счета");
  expect(preview).toContain('aria-pressed="true"');
  const current = render({ before, now: { ...before, withoutTransfers: true }, changes: [] });
  expect(current).toContain("Изменились настройки переводов");
  expect(current).toContain("Вклад операций в итоги не изменился");
  expect(current).not.toContain("Выбрать счета");
});
