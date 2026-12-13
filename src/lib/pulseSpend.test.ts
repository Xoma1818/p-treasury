import { describe, expect, it } from "vitest";
import type { Sums } from "./api";
import { journalTransactionFilter } from "./journalFilters";
import { heatDayLabel, reportExpenseFilter, reportSpendRanges, sameExpense, spendDates, spendFilter, spendJump, spendLabel, spendPlot, spendRanges } from "./pulseSpend";

const march = { month: "2026-03", start: "2026-03-01", end: "2026-03-31" };
const february = { month: "2026-02", start: "2026-02-01", end: "2026-02-28" };
const mode = { bank: false, bankWithoutTransfers: false, includeOwnTransfers: false };

describe("Пульс · тепловая карта календаря", () => {
  const cal = { currencySymbol: "€", minorUnits: 2 };
  const day = { date: "2026-03-08", expense: 0, noSpend: false };
  it("отличает ноль после возврата от дня без покупок по признаку календаря", () => {
    expect(heatDayLabel(day, cal, day.date, false)).toContain("расходы за вычетом возвратов 0");
    expect(heatDayLabel({ ...day, noSpend: true }, cal, day.date, false)).toContain("без трат");
  });
  it("показывает превышение возвратов в валюте календаря и скрывает сумму в подсказке", () => {
    const refund = { ...day, expense: -13764 };
    const shown = heatDayLabel(refund, cal, day.date, false);
    expect(shown).toContain("возвраты превысили расходы на 137,64");
    expect(shown).toContain("€");
    const hidden = heatDayLabel(refund, cal, day.date, true);
    expect(hidden).toContain("•••");
    expect(hidden).not.toMatch(/137|64|€/);
  });
  it("не выдаёт предварительные данные будущего дня за фактические расходы", () => {
    expect(heatDayLabel({ ...day, expense: 850 }, cal, "2026-03-07", false)).toBe("08.03.2026");
  });
});

describe("Пульс · периоды графика", () => {
  it("отсчитывает дни с начала бюджетного месяца, даже если изменился год", () => {
    const current = { month: "2025-12", start: "2025-12-25", end: "2026-01-24" };
    const previous = { month: "2025-11", start: "2025-11-25", end: "2025-12-24" };
    const r = spendRanges("2026-01-03", "month", current, previous);
    expect(r.current).toEqual({ from: "2025-12-25", to: "2026-01-03" });
    expect(r.previous).toEqual({ from: "2025-11-25", to: "2025-12-04" });
    expect(spendLabel(r.current)).toBe("25 дек–3 янв");
  });

  it("сравнивает семь последних дней с предыдущей неделей", () => {
    const r = spendRanges("2026-03-04", "week", march, february);
    expect(r.current).toEqual({ from: "2026-02-26", to: "2026-03-04" });
    expect(r.previous).toEqual({ from: "2026-02-19", to: "2026-02-25" });
  });

  it("не добавляет в короткий февраль дни марта", () => {
    expect(spendRanges("2026-03-31", "month", march, february).previous.to).toBe("2026-02-28");
    const start = spendRanges("2026-03-01", "month", march, february);
    expect(spendLabel(start.current)).toBe("1 мар");
    expect(start.previous).toEqual({ from: "2026-02-01", to: "2026-02-01" });
  });
});

describe("Пульс · структура и дневной график отчёта", () => {
  it("оставляет выбранные дни отчёта и сравнивает с предыдущим таким же интервалом", () => {
    const r = reportSpendRanges({ ...march, start: "2026-02-26", end: "2026-03-04" });
    expect(r?.current).toEqual({ from: "2026-02-26", to: "2026-03-04" });
    expect(r?.previous).toEqual({ from: "2026-02-19", to: "2026-02-25" });
    expect(reportSpendRanges(march)?.current.to).toBe("2026-03-31");
    expect(reportSpendRanges({ ...march, end: "2026-04-01" })).toBeNull();
    expect(reportSpendRanges({ ...march, end: "2026-02-25" })).toBeNull();
  });

  it("передаёт в журнал счёт, тег, выбранную дату и расходы с возвратами", () => {
    const scope = { accountId: "card", tagId: "tag" };
    const point = reportExpenseFilter({ from: "2026-03-07", to: "2026-03-07" }, scope);
    expect(journalTransactionFilter(point)).toEqual({
      ...scope, dateFrom: "2026-03-07", dateTo: "2026-03-07", types: ["expense"], counted: true,
    });
  });

  it("не показывает несопоставимые данные при смене фильтра, валюты или отсутствии курса", () => {
    const daily: Sums = {
      baseCurrency: "RUB", expense: 400, income: 0, total: -400, count: 1, missingRates: [],
      daily: { "2026-03-07": { expense: 400, total: -400, missingRate: false } },
    };
    const report = { baseCurrency: "RUB", total: 400, items: [], missingRates: [] };
    expect(sameExpense(daily, report)).toBe(true);
    expect(sameExpense({ ...daily, daily: undefined }, report)).toBe(false);
    expect(sameExpense({ ...daily, expense: 399 }, report)).toBe(false);
    expect(sameExpense(daily, { ...report, baseCurrency: "USD" })).toBe(false);
    expect(sameExpense(daily, { ...report, missingRates: ["EUR"] })).toBe(false);
  });
});

describe("Пульс · расходы за день и переход в журнал", () => {
  it("различает расходы и сальдо, сохраняет отрицательную сумму возвратов и пропуск курса", () => {
    const sums: Sums = {
      baseCurrency: "RUB", count: 4, expense: 400, income: 1000, total: 600, missingRates: ["USD"],
      daily: {
        "2026-03-01": { expense: 550, total: 450, missingRate: false },
        "2026-03-03": { expense: -150, total: 150, missingRate: false },
        "2026-03-04": { expense: 0, total: 0, missingRate: true },
      },
    };
    const points = spendDates({ from: "2026-03-01", to: "2026-03-04" }, sums);
    expect(points.map(d => d.value)).toEqual([550, 0, -150, 0]);
    expect(points.map(d => d.missing)).toEqual([false, false, false, true]);
    const plot = spendPlot(points, points.slice(0, 3));
    expect(plot.y(550)).toBeLessThan(plot.zero);
    expect(plot.y(-150)).toBeGreaterThan(plot.zero);
    expect(plot.line(points)).not.toContain("NaN");
  });

  it("открывает обычные расходы вместе с возвратами на дату учёта", () => {
    const day = "2026-01-15";
    expect(journalTransactionFilter(spendJump(day, mode))).toEqual({
      dateFrom: day, dateTo: day, counted: true, types: ["expense"],
    });
  });

  it("сохраняет оборот переводов либо настройку банка вместе с выбранным счётом", () => {
    const day = "2026-01-15";
    for (const variant of [
      { ...mode, includeOwnTransfers: true },
      { ...mode, bank: true, bankWithoutTransfers: true, accountId: "card" },
    ]) {
      const flow = spendFilter({ from: day, to: day }, variant);
      const jump = spendJump(day, variant);
      expect(journalTransactionFilter(jump)).toEqual(flow);
      expect(!!jump.includeOwnTransfers).toBe(variant.includeOwnTransfers);
      expect(!!jump.bankWithoutTransfers).toBe(variant.bankWithoutTransfers);
    }
  });
});
