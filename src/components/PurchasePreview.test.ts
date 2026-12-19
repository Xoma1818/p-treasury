import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { freeBalanceQuery, samePurchasePlan, type PurchasePreview } from "../lib/purchase";
import { FreeBalance, PurchaseResult } from "./PurchasePreview";

const currency = { code: "JPY", name: "Иена", symbol: "¥", minorUnits: 0 };
const preview: PurchasePreview = {
  todayAvailable: 650,
  dailyPlan: { amount: 243, spent: 79, remaining: 164, limitingDate: "2026-10-12", freeByDay: [890, 731, 650, 1345, 1345] },
  before: {
    baseCurrency: "JPY", today: "2026-10-10", until: "2026-10-15", income: null, days: 5,
    liquid: 12_345, paymentsTotal: 7_000, reservedTotal: 4_000, inflowTotal: 0,
    free: 1_345, perDay: 269, payments: [], reserves: [], missingRates: [],
  },
  salaryTitle: null, amount: 1_000, inflows: [], afterFree: 345, afterPerDay: 69,
  beforeShortfall: 0, beforeShortfallDate: null, shortfall: 0, shortfallDate: null,
};

function card(hide?: boolean, plan = preview) {
  const client = new QueryClient();
  client.setQueryData(freeBalanceQuery(preview.before.today).queryKey, plan);
  client.setQueryData(["currencies"], [currency]);
  if (hide !== undefined) client.setQueryData(["settings"], { settings: { hide_amounts: hide ? "1" : "0" } });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(FreeBalance, { date: preview.before.today, onExplain: () => {}, onPurchase: () => {} })));
}

it("показывает остаток и раскладку по последний день бюджетного месяца", () => {
  const html = card(false);
  expect(html).toContain("по 14.10.2026");
  expect(html).toContain("1 345 ¥");
  expect(html).toContain("12 345 ¥");
  expect(html).toContain("−7 000 ¥");
  expect(html).toContain("−4 000 ¥");
  expect(html).toContain("269 ¥");
  expect(html).toContain("650 ¥");
  expect(html).toContain("Разовый максимум сегодня");
  expect(html).toContain("Настроить зарплату");
  expect(html).toContain("243 ¥");
  expect(html).toContain("79 ¥");
  expect(html).toContain("164 ¥");
  expect(html).toContain("Хватит на покупку?");
});

it("скрывает суммы Главной и при неизвестной пока настройке", () => {
  for (const hidden of [true, undefined]) {
    const html = card(hidden);
    expect(html.match(/•••/g)).toHaveLength(9);
    expect(html).not.toMatch(/345|269|243|164|¥/);
  }
});

it("не советует тратить при неполном прогнозе", () => {
  const html = card(false, { ...preview, dailyPlan: null, todayAvailable: null });
  expect(html).toContain("Дневной ориентир пока недоступен");
  expect(html).not.toMatch(/Потрачено сегодня|Осталось на сегодня|650 ¥/);
});

const result = (p: PurchasePreview) => renderToStaticMarkup(createElement(PurchaseResult, { preview: p, currency }));

it("сравнивает целые иены до и после покупки", () => {
  const html = result(preview);
  expect(html).toContain("платежи хватит");
  expect(html).toContain(">1 345 ¥<");
  expect(html).toContain(">345 ¥<");
  expect(html).toContain(">69 ¥<");
});

it("предупреждает о временной нехватке даже при положительном итоге периода", () => {
  const html = result({ ...preview, shortfall: 127, shortfallDate: "2026-10-12" });
  expect(html).toContain("12.10.2026 не хватит 127 ¥");
  expect(html).toContain("Максимальный дефицит");
});

it("не обещает покупку при пропущенном курсе", () => {
  const html = result({ ...preview, before: { ...preview.before, missingRates: ["EUR"] } });
  expect(html).toContain("Добавьте курс для EUR");
  expect(html).not.toMatch(/хватит|¥/);
});

it("повторная проверка нужна после изменения баланса или даты платежа, но не после перечитывания того же плана", () => {
  const payment = { kind: "cleared" as const, title: "Аренда", date: "2026-10-12", amount: 7000 };
  const plan = { ...preview, before: { ...preview.before, payments: [payment] } };
  const initial = { ...structuredClone(plan), amount: null, afterFree: 1345, afterPerDay: 269 };
  expect(samePurchasePlan(initial, plan)).toBe(true);
  expect(samePurchasePlan(initial, { ...plan, todayAvailable: null })).toBe(false);
  expect(samePurchasePlan(initial, { ...plan, dailyPlan: null })).toBe(false);
  expect(samePurchasePlan(initial, { ...plan, before: { ...plan.before, liquid: 456 } })).toBe(false);
  expect(samePurchasePlan(initial, {
    ...plan, before: { ...plan.before, payments: [{ ...payment, date: "2026-10-11" }] },
  })).toBe(false);
  expect(samePurchasePlan(initial, { ...plan, before: { ...plan.before, missingRates: ["USD"] } })).toBe(false);
});
