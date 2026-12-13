import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { goalOperations, goalStatus, targetCount, type HabitGoal } from "../lib/habitGoal";
import { journalTransactionFilter } from "../lib/journalFilters";
import { Checkpoints } from "./HabitGoalProgress";

function sample(): HabitGoal {
  const previous = { count: 8, total: 240_000, purchases: 240_000, refunds: 0, interest: 0, allocationAdjustment: 0, average: 30_000 };
  const current = { ...previous, count: 6, total: 190_000, purchases: 210_000, refunds: 20_000, average: 35_000 };
  return {
    id: "goal", scope: { kind: "tag", key: "coffee" }, categoryId: null, categoryName: "Кофе", available: true,
    baseCurrency: "RUB", state: "active", from: "2026-11-01", to: "2026-11-28", through: "2026-11-08",
    prevFrom: "2026-10-04", prevTo: "2026-10-31", days: 8, target: 6, previous, current, coverage: [],
    met: null, remaining: 0, repeatTarget: null, expected: 180_000, expectedSaving: 60_000, missingRates: [],
    purchaseChange: null, expenseChange: null, averageEffect: null, frequencyEffect: null,
    projectedCount: 24, projectedPurchases: 840_000, previousPaymentIds: null, currentPaymentIds: null,
    pauses: [], checkpoints: [{
      days: 7, prevTo: "2026-10-10", through: "2026-11-07", previous, current, covered: true, missingRates: [],
      expenseChange: -50_000, frequencyEffect: -60_000, averageEffect: 30_000,
    }],
  };
}

function render(goal: HabitGoal, hidden = false) {
  const client = new QueryClient();
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  client.setQueryData(["settings"], { settings: { hide_amounts: hidden ? "1" : "0" } });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(Checkpoints, { goal })));
}

it("сравнивает равные недели, объясняет средний чек и отдельно показывает возвраты", () => {
  const html = render(sample());
  expect(html).toContain("10.10.2026");
  expect(html).toContain("07.11.2026");
  expect(html).toContain("Рост среднего чека");
  expect(html).toContain("Возвраты");
  expect(html).toContain("24 покупки");
  expect(html).not.toContain("Цель по числу покупок достигнута");
  expect(html).toContain("600");
  expect(render(sample(), true)).not.toMatch(/600|300|500|₽/);
});

it("не показывает частичные суммы недели без курса", () => {
  const goal = sample();
  goal.projectedCount = goal.projectedPurchases = null;
  Object.assign(goal.checkpoints[0], { expenseChange: null, missingRates: ["USD"], covered: false });
  const html = render(goal);
  expect(html).toContain("USD");
  expect(html).toContain("неполная");
  expect(html).not.toMatch(/Потратили|при таком темпе|<table/i);
});

it("переход в журнал учитывает тег и точный список операций после паузы", () => {
  const goal = sample();
  expect(goalOperations(goal, true)).toEqual({ tagId: "coffee", dateFrom: "2026-10-04", dateTo: "2026-10-31", counted: true, types: ["expense"] });
  goal.currentPaymentIds = [];
  expect(goalOperations(goal, false)).toEqual({ paymentIds: [], dateFrom: "2026-11-01", dateTo: "2026-11-08", counted: true, types: ["expense"] });
  goal.countedDates = ["2026-11-01", "2026-11-08"];
  const current = goalOperations(goal, false);
  expect(journalTransactionFilter(current).countedDates).toEqual(goal.countedDates);
  expect(journalTransactionFilter({ ...current, bankMode: true }).countedDates).toBeUndefined();
  expect(goalOperations(goal, true).countedDates).toBeUndefined();
  goal.state = "paused";
  expect(goalStatus(goal)).toContain("на паузе");
  goal.available = false;
  expect(goalStatus(goal)).toContain("Тег недоступен");
});

it("разрешает сохранить только подтверждённый ядром прежний лимит", () => {
  expect(targetCount("6", 6)).toBeNull();
  expect(targetCount("6", 6, 6)).toBe(6);
  expect(targetCount("5", 4, 6)).toBeNull();
  expect(targetCount("0", 0, 0)).toBe(0);
});
