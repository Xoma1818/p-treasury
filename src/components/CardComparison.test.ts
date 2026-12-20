import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { AccountForecast, AccountLine } from "../lib/accountForecast";
import type { CardProjection, PossiblePayment, PurchaseChoice } from "../lib/purchase";
import { formatMoney } from "../lib/money";
import { CardComparison } from "./CardComparison";

const today = "2026-11-01";
const tomorrow = "2026-11-02";

function projection(start: number, closing = start, date = today): CardProjection {
  const firstGap = closing < 0 ? { date, gap: -closing, payments: [{ title: "Занятия", amount: 180_000 }] } : null;
  return {
    start, closing, minimum: closing, minimumDate: date, freeClosing: closing, freeMinimum: closing,
    freeMinimumDate: date, needed: firstGap?.gap ?? 0, available: Math.max(0, closing),
    firstGap, pendingGap: 0, transferNeeded: firstGap?.gap ?? 0, shortfall: firstGap, reserveRisk: null,
  };
}

const a: AccountLine = {
  id: "a", name: "Первая карта", currencyCode: "RUB", minorUnits: 2, symbol: "₽",
  reserved: 0, open: true, canPay: true, reconciledOn: "2026-10-28", lastEntryOn: "2026-10-31",
  before: projection(200_000, 20_000, tomorrow),
};
const b: AccountLine = { ...a, id: "b", name: "Вторая карта", before: projection(800_000), reconciledOn: null };
const accounts: AccountForecast = {
  today, until: "2026-11-06", baseCurrency: "RUB", free: 820_000,
  accounts: [a, b], missingRates: [], unassigned: [], trial: null,
};
const choice: PurchaseChoice = {
  purchaseDate: today,
  accountId: "a", transfer: null, possible: [], included: [], withSeries: null,
  planned: {
    earliestDate: null, dateIncomplete: false,
    dailyImpact: { remainingBefore: 164_000, remainingAfter: 94_000, excessBefore: 0, excessAfter: 0,
      pendingGap: 0 },
    before: projection(1_000_000, 820_000, tomorrow), after: projection(930_000, 750_000, tomorrow),
    afterPerDay: 150_000, alternatives: ["b"], sources: ["b"],
    accounts: [
      { id: "a", before: a.before as CardProjection, after: projection(130_000, -50_000, tomorrow) },
      { id: "b", before: b.before as CardProjection, after: projection(800_000) },
    ],
  },
};
const render = (options = choice, plan = accounts) => renderToStaticMarkup(createElement(CardComparison, {
  accounts: plan, beforePerDay: 164_000, choice: options, compare: () => {},
  money: (v: number) => formatMoney(v, "₽", 2, false),
})).replace(/\u00a0/g, " ");

it("различает общую сумму, риск на карте, последнюю запись и сверку", () => {
  const html = render();
  expect(html).toContain("02.11.2026 на счёте «Первая карта» не хватит 500 ₽");
  expect(html).toContain("7 500 ₽");
  expect(html).not.toContain("с завтрашнего дня");
  expect(html).toContain("940 ₽");
  expect(html).toContain("Сравнить с «Вторая карта»");
  expect(html).toContain("Примерить перевод 500 ₽");
  expect(html).toContain("Сверено на 28.10.2026 · Последняя запись 31.10.2026");
  expect(html).toContain("Последняя запись не подтверждает полноту выписки");
  expect(html).toContain("Занятия");
  expect(html).not.toContain("платежи хватит");
});

it("показывает ближайшую дату и пересчитывает её с подписками", () => {
  const planned = { ...choice.planned, earliestDate: tomorrow };
  const html = render({ ...choice, planned });
  expect(html).toContain("Проверить 02.11.2026");
  expect(html).toContain("дождитесь поступлений");
  const changed = render({ ...choice, planned, withSeries: choice.planned });
  expect(changed).toContain("подходящего дня нет");
  expect(changed).not.toContain("purchase-earliest");
});

it("общая сумма не скрывает риск до поступлений на карте оплаты", () => {
  const planned = { ...choice.planned, accounts: [
    { ...choice.planned.accounts[0], after: { ...projection(600, 1_800), pendingGap: 200, transferNeeded: 200 } },
    choice.planned.accounts[1],
  ] };
  const html = render({ ...choice, planned });
  expect(html).toContain("на счёте «Первая карта» может не хватить 2 ₽");
  expect(html).toContain("Дождитесь сегодняшних поступлений");
  expect(html).toContain("Примерить перевод 2 ₽");
  expect(html).not.toMatch(/платежи хватит|по прогнозу — сегодня/);
});

it("при дополнительном списании показывает риск в валюте счёта", () => {
  const withSeries = { ...choice.planned, sources: [], alternatives: [], accounts: [
    { ...choice.planned.accounts[0], after: projection(600, 1_800) },
    { ...choice.planned.accounts[1], after: { ...projection(100, 30), pendingGap: 20, transferNeeded: 20 } },
  ] };
  const html = render({ ...choice, withSeries }, { ...accounts, accounts: [a, { ...b, currencyCode: "EUR", symbol: "€" }] });
  expect(html).toContain("на счёте «Вторая карта» может не хватить 0,20 €");
  expect(html).not.toMatch(/платежи хватит|по прогнозу — сегодня/);
});

it("при неполном прогнозе не выдаёт достаточный общий итог за разрешение на покупку", () => {
  const planned = { ...choice.planned, alternatives: [], sources: [],
    accounts: choice.planned.accounts.map(line => ({ ...line, after: line.before })) };
  const html = render({ ...choice, planned }, { ...accounts,
    unassigned: [{ date: tomorrow, title: "Списание", amount: -200, currencyCode: "RUB" }] });
  expect(html).toContain("Расчёт неполный");
  expect(html).toContain("Недостаточно данных для выбора дня");
  expect(html).toContain("только в общей сумме · Списание");
  expect(html).not.toMatch(/платежи хватит|purchase-transfer|purchase-alternative|purchase-daily/);
});

it("показывает пробный перевод, нулевой минимум и отмену", () => {
  const planned = { ...choice.planned, sources: [], accounts: [
    { ...choice.planned.accounts[0], after: projection(180_000, 0, tomorrow) },
    { ...choice.planned.accounts[1], after: projection(750_000) },
  ] };
  const html = render({ ...choice, planned,
    transfer: { fromAccountId: "b", toAccountId: "a", amount: 50_000, currencyCode: "RUB" } });
  expect(html).toContain("Пробный перевод до покупки · 500 ₽");
  expect(html).toContain(">0 ₽<");
  expect(html).toContain("Отменить примерку перевода");
  expect(html).toContain("940 ₽");
  expect(html).not.toContain("не хватит");
});

it("сравнивает обе суммы дневного плана с выбранными списаниями", () => {
  const withSeries = { ...choice.planned, dailyImpact: { ...choice.planned.dailyImpact!,
    remainingBefore: 156_000, remainingAfter: 156_000 } };
  const html = render({ ...choice, purchaseDate: tomorrow, withSeries });
  expect(html.match(/1 560 ₽/g)).toHaveLength(2);
  expect(html).not.toContain("940 ₽");
  expect(html).toContain("В обоих вариантах учли");
  expect(html).toContain("вычитаем цену в выбранную дату");
});

it("не позволяет второй раз включить известный платёж и спрашивает о похожем", () => {
  const payment: PossiblePayment = {
    id: "s", date: tomorrow, period: "month", payee: "Кино", accountId: "b",
    amount: 40_000, baseAmount: 40_000, scheduled: true, similar: null, repeatSource: null,
  };
  const known = render({ ...choice, possible: [payment] });
  expect(known).toContain("Уже учтено");
  expect(known).not.toContain('type="checkbox"');
  const paid = render({ ...choice, possible: [{ ...payment, scheduled: false, paidOn: today, paidAccount: "Третья карта" }] });
  expect(paid).toContain("Третья карта · 01.11.2026");
  expect(paid).toContain("Уже списано со счёта");
  expect(paid).not.toContain('type="checkbox"');
  const similar = { title: "Фильмы", date: tomorrow, accountId: "b", amount: 39_999 };
  const uncertain = render({ ...choice, possible: [{ ...payment, scheduled: false, similar }] });
  expect(uncertain).toContain("Это тот же платёж?");
  expect(uncertain).toContain("399,99 ₽");
  expect(uncertain).toContain("Это другой платёж, учесть отдельно");
  expect(uncertain).not.toContain("checked=");
});
