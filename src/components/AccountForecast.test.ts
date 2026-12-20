import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import {
  firstRisk, sameForecast, sourcesFor, suggestedSource,
  type AccountForecast, type AccountLine, type Projection,
} from "../lib/accountForecast";
import { AccountForecastControl, TrialResult } from "./AccountForecast";

const funded: Projection = {
  start: 800_000, minimum: 800_000, minimumDate: "2026-11-01", closing: 800_000, available: 800_000,
  needed: 0, pendingGap: 0, transferNeeded: 0, shortfall: null, reserveRisk: null,
};
const short: Projection = {
  start: 200_000, minimum: -150_000, minimumDate: "2026-11-02", closing: -150_000, available: 0,
  needed: 150_000, pendingGap: 0, transferNeeded: 150_000, reserveRisk: null,
  shortfall: { date: "2026-11-02", gap: 150_000, payments: [{ title: "Занятия", amount: 350_000 }] },
};
const a: AccountLine = {
  name: "Первая карта", id: "a", currencyCode: "RUB", symbol: "₽", minorUnits: 2, open: true,
  reserved: 0, before: short,
};
const b: AccountLine = { ...a, id: "b", name: "Вторая карта", before: funded };
const plan: AccountForecast = {
  today: "2026-11-01", until: "2026-11-05", free: 650_000, baseCurrency: "RUB",
  accounts: [b, a], missingRates: [], unassigned: [], trial: null,
};
const unknown = { ...plan, unassigned: [{ date: "2026-11-03", amount: -800, currencyCode: "RUB", title: "Взнос" }] };

function render(element: ReactElement, hidden?: boolean) {
  const client = new QueryClient();
  if (hidden !== undefined) client.setQueryData(["settings"], { settings: { hide_amounts: hidden ? "1" : "0" } });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, element));
}

it("показывает риск по карте даже при положительном общем остатке и скрывает сведения при Ctrl+H", () => {
  const control = createElement(AccountForecastControl, { plan, refreshing: false });
  expect(render(control, false)).toContain("Первая карта · 02.11.2026 не хватит");
  expect(render(control, false)).toContain("1 500 ₽");
  for (const hidden of [true, undefined]) {
    const html = render(control, hidden);
    expect(html).toContain("По счетам");
    expect(html).not.toMatch(/Первая карта|не хватит|500|₽/);
  }
  expect(render(createElement(AccountForecastControl, { plan, refreshing: true }), false)).not.toContain("account-risk");
});

it("не советует перевод с сомнительного источника, на тот же счёт или в другой валюте", () => {
  expect(firstRisk(plan.accounts)?.account.id).toBe("a");
  expect(suggestedSource(plan, a)?.id).toBe("b");
  const usd = { ...b, id: "usd", currencyCode: "USD" };
  expect(sourcesFor({ ...plan, accounts: [a, usd, { ...b, open: false }] }, a)).toEqual([]);
  expect(suggestedSource({ ...plan, accounts: [a, { ...b, before: { ...funded, available: 149_999 } }] }, a)).toBeUndefined();
  expect(suggestedSource(unknown, a)).toBeUndefined();
  expect(suggestedSource({ ...plan, missingRates: ["EUR"] }, a)).toBeUndefined();
});

it("учитывает нехватку до сегодняшних поступлений при выборе источника и оценке перевода", () => {
  const pending = { ...funded, available: 0, pendingGap: 200, transferNeeded: 200 };
  const target = { ...a, before: pending };
  const forecast = { ...plan, accounts: [b, target] };
  expect(firstRisk(forecast.accounts)?.kind).toBe("pendingGap");
  expect(suggestedSource(forecast, target)?.id).toBe("b");
  expect(suggestedSource({ ...forecast, accounts: [target, { ...b, before: { ...funded, available: 199 } }] }, target)).toBeUndefined();
  const control = createElement(AccountForecastControl, { plan: forecast, refreshing: false });
  expect(render(control, false)).toContain("Первая карта · до сегодняшних поступлений может не хватить");
  expect(render(control, true)).not.toContain("Первая карта");
  const result = render(createElement(TrialResult, { plan: forecast, from: b, to: target, trial: { from: pending, to: funded } }), false);
  expect(result).toContain("риск на счёте «Вторая карта»");
  expect(result).toContain("2 ₽");
  expect(result).not.toContain("хватает на известные");
});

it("сообщает об оставшемся риске и не обещает успех при неопределённых платежах", () => {
  const result = (p: AccountForecast, from: Projection) =>
    render(createElement(TrialResult, { plan: p, from: b, to: a, trial: { from, to: funded } }), false);
  const shifted = result(plan, short);
  expect(shifted).toContain("риск на счёте «Вторая карта»");
  expect(shifted).toContain("Занятия");
  expect(shifted).not.toContain("хватает на известные");
  expect(result(unknown, funded)).toContain("Результат предварительный");
  expect(result(plan, funded)).toContain("хватает на известные");
});

it("отличает новую примерку от изменения исходного прогноза", () => {
  expect(sameForecast(plan, { ...plan, trial: { from: short, to: funded } })).toBe(true);
  expect(sameForecast(plan, unknown)).toBe(false);
  expect(sameForecast(plan, { ...plan, accounts: [b, { ...a, reserved: 10 }] })).toBe(false);
});

it("заголовок предупреждает о риске обеих карт по порядку дат", () => {
  const risk = (start: number, date: string, amount: number): Projection => ({
    start, minimum: -25_000, minimumDate: date, closing: -25_000, available: 0,
    needed: 25_000, pendingGap: 0, transferNeeded: 25_000, reserveRisk: null,
    shortfall: { date, gap: 25_000, payments: [{ title: "Занятия", amount }] },
  });
  const trial = {
    from: risk(675_000, "2026-11-04", 700_000),
    to: risk(325_000, "2026-11-02", 350_000),
  };
  const heading = () => render(createElement(TrialResult, { plan, from: b, to: a, trial }), false)
    .match(/<strong[^>]*>(.*?)<\/strong>/)?.[1];
  expect(heading()).toMatch(/Первая карта.*Вторая карта/);
  trial.from.reserveRisk = { date: "2026-11-01", gap: 5_000, payments: [] };
  expect(heading()).toMatch(/Вторая карта.*Первая карта/);
});
