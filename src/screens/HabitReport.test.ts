import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { addDays, today } from "../lib/dates";
import { habitExpenses, type HabitsReport } from "../lib/habits";
import { journalTransactionFilter } from "../lib/journalFilters";
import { afterUiPrefsSaved, currentBudgetGeneration } from "../lib/uiPrefs";
import { HabitReport } from "./HabitReport";

const period = { month: "2020-01", start: "2020-01-01", end: "2020-01-31" };
function setup() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const generation = currentBudgetGeneration();
  const goal = ["habits", generation, "goal", today()];
  const report = ["habits", generation, "report", "month", period.start, period.end, today(), 2, undefined];
  client.setQueryData(goal, { id: "goal", categoryName: "Старая цель", available: false });
  client.setQueryData(report, { categories: [], hasHistory: false, missingRates: ["XXX"] });
  const render = () => renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(HabitReport, {
      period, kind: "month", showSubscriptions: false, openOperations: () => {}, update: () => {},
    })));
  expect(render()).toContain("Старая цель");
  expect(render()).toContain("XXX");
  return { client, goal, report, render };
}

it("при восстановлении копии закрывает прежнюю цель и не показывает старый отчёт", async () => {
  const { render } = setup();
  await afterUiPrefsSaved(async () => {
    expect(render()).toContain('aria-busy="true"');
  });
  expect(render()).not.toMatch(/Старая цель|XXX/);
});

it("при ошибке обновления прячет устаревшие данные цели и отчёта", async () => {
  const { client, goal, report, render } = setup();
  for (const queryKey of [goal, report]) {
    await expect(client.fetchQuery({ queryKey, queryFn: async () => { throw new Error("Сбой"); } })).rejects.toThrow("Сбой");
  }
  const html = render();
  expect(html).toContain("Не удалось загрузить цель");
  expect(html).toContain("Не удалось загрузить данные");
  expect(html).not.toMatch(/Старая цель|XXX|Показан предыдущий/);
});

function spendingView() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const generation = currentBudgetGeneration();
  const now = today();
  const period = { month: now.slice(0, 7), start: addDays(now, -6), end: now };
  const report = ["habits", generation, "report", "custom", period.start, period.end, now, 2, undefined];
  const pace = ["guidance", "pace", generation, now];
  const spending = { total: 15_000, count: 2, purchases: 15_000, average: 7_500, refunds: 0, interest: 0, allocationAdjustment: 0 };
  const sample: HabitsReport = {
    baseCurrency: "RUB", minorUnits: 2, from: period.start, to: period.end,
    prevFrom: addDays(now, -13), prevTo: addDays(now, -7),
    hasHistory: true, statementGaps: 0, missingRates: [], change: 5_549,
    categories: [{
      categoryId: "food", name: "Питание", previous: spending,
      current: { ...spending, total: 20_549, count: 3, purchases: 21_000, average: 7_000, refunds: 451 },
      diff: 5_549, frequencyEffect: 7_500, checkEffect: -1_500, otherEffect: -451,
      effects: [{ kind: "frequency", amount: 7_500 }, { kind: "average", amount: -1_500 }, { kind: "refunds", amount: -451 }],
      saving: null, annualSaving: null,
    }],
    merchants: [], smallLimit: 50_000, small: { count: 0, days: 0, amount: 0, paymentIds: [] }, payday: null,
    subscriptions: [{
      key: "музыка", payee: "Музыка", period: "month", currencyCode: "RUB", currencySymbol: "₽",
      minorUnits: 2, baseAmount: 12_789, amount: 12_789, lastDate: addDays(now, -25), nextDate: addDays(now, 5),
      yearly: null, count: 3, paymentIds: ["a", "b", "c"], state: "active", hidden: false, categoryName: null,
    }],
    calendar: [{ paymentId: "c", status: "missing", date: addDays(now, 5), repeatSource: "c", plan: null }],
    priceRises: [],
  };
  client.setQueryData(["settings"], { settings: { hide_amounts: "0", base_currency: "RUB" } });
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  client.setQueryData(report, sample);
  client.setQueryData(pace, {
    currency: "RUB", until: addDays(now, 5), pace: { firstGap: now, firstGapAmount: 85_831 },
  });
  const render = () => renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(HabitReport, {
      period, kind: "custom", showSubscriptions: true, openOperations: () => {}, update: () => {},
    })));
  return { client, sample, report, pace, render };
}

it("ведёт из сводной разницы и разбора категории в журнал за те же периоды", () => {
  const { sample, render } = spendingView();
  const html = render();
  expect(html).toContain("Изменение расходов по всем категориям");
  expect(html).toContain("Больше покупок");
  expect(html).toContain("Ниже средний чек");
  expect(html).toContain("Больше возвратов");
  expect(html).toContain("55,49");
  expect(journalTransactionFilter(habitExpenses(sample, true, "food"))).toEqual({
    categoryId: "food", dateFrom: sample.prevFrom, dateTo: sample.prevTo, counted: true, types: ["expense"],
  });
  expect(journalTransactionFilter(habitExpenses(sample, false))).toEqual({
    dateFrom: sample.from, dateTo: sample.to, counted: true, types: ["expense"],
  });
  expect(html).toContain('data-report-source="habit-all-previous"');
  expect(html).toContain('data-report-source="habit-current"');
});

it("отдельно показывает риск и незапланированный повтор, при совпадении не предлагает создавать ещё один", () => {
  const { client, sample, report, render } = spendingView();
  expect(render()).toContain("Сегодня до поступлений может не хватить");
  expect(render()).toContain("858,31");
  expect(render()).toContain("Запланировать повтор");
  expect(render()).toContain('data-report-source="habit-series-c"');
  for (const status of ["scheduled", "similar", "paid", "linked"]) {
    client.setQueryData(report, { ...sample, calendar: [{ ...sample.calendar[0], status, repeatSource: null }] });
    expect(render()).not.toContain("Запланировать повтор");
  }
});

it("не показывает объяснения по неполным курсам и скрывает чувствительные выводы вместе с суммами", () => {
  const { client, sample, report, render } = spendingView();
  client.setQueryData(report, { ...sample, statementGaps: 1, missingRates: ["USD"], change: null });
  expect(render()).toContain("выписка может быть неполной");
  expect(render()).not.toMatch(/habit-highlights|habit-change/);
  client.setQueryData(report, sample);
  client.setQueryData(["settings"], { settings: { hide_amounts: "1", base_currency: "RUB" } });
  expect(render()).not.toMatch(/55,49|Музыка|858,31|127,89|habit-highlights|habit-change|habit-pace|habit-repeat/);
});

it("показывает подорожание вместе с серией, переходом к новому платежу и проверкой повтора", () => {
  const { client, sample, report, render } = spendingView();
  const subscription = sample.subscriptions[0];
  client.setQueryData(report, { ...sample, priceRises: [{
    payee: subscription.payee, transactionId: "c", date: subscription.lastDate, period: "month",
    oldAmount: 10_000, newAmount: subscription.amount, currencySymbol: "₽", minorUnits: 2,
  }] });
  const html = render();
  expect(html.match(/Музыка/g)).toHaveLength(1);
  expect(html).toContain('data-report-source="habit-series-c"');
  expect(html).toContain('data-report-source="habit-rise-c"');
  expect(html).toContain("Платёж с новой ценой");
  expect(html).toContain('data-testid="habit-repeat-missing"');
  expect(html).toContain("Запланировать повтор");
});

it("связанное неактивное расписание можно открыть без предложения создать дубликат", () => {
  const { client, sample, report, render } = spendingView();
  for (const active of [false, true]) {
    client.setQueryData(report, { ...sample, calendar: [{
      ...sample.calendar[0], repeatSource: null, plan: { id: "old", active, nextAt: null },
    }] });
    const html = render();
    expect(html).toContain("Нет в календаре");
    expect(html).toContain(active ? "расписание завершено" : "расписание выключено");
    expect(html).toContain("Проверить расписание");
    expect(html).not.toContain("Запланировать повтор");
  }
});

it("не подставляет прежнюю нехватку при ошибке нового прогноза", async () => {
  const { client, pace, render } = spendingView();
  await expect(client.fetchQuery({ queryKey: pace, queryFn: async () => { throw new Error("Сбой"); } })).rejects.toThrow("Сбой");
  expect(render()).toContain("Не удалось проверить темп трат");
  expect(render()).not.toContain("858,31");
});
