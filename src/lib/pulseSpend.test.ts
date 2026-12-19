import { describe, expect, it } from "vitest";
import type { BankSums, Sums } from "./api";
import { journalTransactionFilter, readJournalFilter, saveJournalFilter } from "./journalFilters";
import { categoryJump, heatDayLabel, reportExpenseFilter, reportSpendRanges, sameExpense, spendCategories, spendColumn, spendDates, spendFilter, spendJump, spendLabel, spendPlot, spendRanges, spendSelection, transferSlice } from "./pulseSpend";

const march = { month: "2026-03", start: "2026-03-01", end: "2026-03-31" };
const february = { month: "2026-02", start: "2026-02-01", end: "2026-02-28" };
const mode = { bank: false, bankWithoutTransfers: false, includeOwnTransfers: false };

describe("Пульс · единая выборка трат", () => {
  const range = { from: "2026-03-08", to: "2026-03-14" };
  const bank = { ...mode, bank: true, accountId: "card", bankWithoutTransfers: true };
  const sums: Sums = { count: 3, baseCurrency: "RUB", expense: 400, income: 0, total: -400, missingRates: [] };
  const statement: BankSums = {
    ...sums, sourceRows: 3, manualRows: 0, countedRows: 2, expenseByCategory: { "Моя еда": 300, "": 100 },
  };
  it("выбирает обе границы в любом направлении и сохраняет способ подсчёта", () => {
    const points = spendDates(range, sums);
    const selection = spendSelection(points, 5, 1)!;
    expect(selection).toEqual({ from: "2026-03-09", to: "2026-03-13" });
    expect(spendSelection(points, 1, 5)).toEqual(selection);
    expect(spendSelection(points, 3, 3)).toEqual({ from: "2026-03-11", to: "2026-03-11" });
    expect(spendSelection(points, -1, 3)).toBeNull();
    expect(spendSelection(points, 1, points.length)).toBeNull();
    expect(spendSelection([], 0, 0)).toBeNull();
    const dates = { dateFrom: selection.from, dateTo: selection.to };
    expect(spendJump(selection.from, bank, selection.to)).toEqual({
      ...dates, accountId: "card", bankMode: true, bankWithoutTransfers: true,
    });
    expect(spendJump(selection.from, { ...mode, accountId: "cash", includeOwnTransfers: true }, selection.to))
      .toEqual({ ...dates, accountId: "cash", counted: true, includeOwnTransfers: true });
    expect(reportExpenseFilter(selection, { accountId: "cash", tagId: "trip" }))
      .toEqual({ ...dates, accountId: "cash", tagId: "trip", counted: true, types: ["expense"] });
  });
  it("в длинной выписке включает весь крайний месяц до фактической границы", () => {
    const long = { from: "2025-12-25", to: "2026-02-13" };
    const points = spendDates(long, sums);
    expect(spendSelection(points, 2, 0)).toEqual(long);
    expect(spendSelection(points, 1, 1)).toEqual({ from: "2026-01-01", to: "2026-01-31" });
    expect(spendSelection(points, 2, 1)).toEqual({ from: "2026-01-01", to: long.to });
  });
  it("попадает в ту же колонку при дробном масштабе окна и ограничивает выбор графиком", () => {
    const column = (x: number) => spendColumn(x, 21.25, 350, 7);
    expect([0, 21.25, 71, 71.25, 371.25, 400].map(column)).toEqual([0, 0, 0, 1, 6, 6]);
    expect(spendColumn(50, 0, 0, 7)).toBe(-1);
    expect(spendColumn(50, 0, 70, 0)).toBe(-1);
  });
  it("оставляет пустую категорию отдельным ключом и передаёт в журнал категорию выписки", () => {
    const report = spendCategories(statement)!;
    expect(report.items.map(i => [i.categoryId, i.name, i.amount, i.percent])).toEqual([
      ["Моя еда", "Моя еда", 300, 75], ["", "Без категории", 100, 25],
    ]);
    for (const { categoryId } of report.items) {
      const jump = categoryJump(range, bank, categoryId);
      const restored = readJournalFilter(saveJournalFilter(jump));
      expect(restored.bankWithoutTransfers).toBe(true);
      expect(journalTransactionFilter(restored)).toEqual({ ...spendFilter(range, bank), bankCategory: categoryId });
      expect(journalTransactionFilter({ ...restored, bankMode: false }).bankCategory).toBeUndefined();
    }
    expect(spendCategories({ ...statement, expenseByCategory: undefined })).toBeNull();
    expect(spendCategories({ ...statement, missingRates: ["USD"] })).toBeNull();
  });
  it("собственные переводы не смешиваются с одноимённой категорией, а доли считаются от общего итога", () => {
    const turnover = { ...mode, includeOwnTransfers: true, accountId: "card" };
    const regular = { baseCurrency: "RUB", total: 240, missingRates: [], items: [
      { categoryId: "custom", name: "Переводы", amount: 240, percent: 100, children: [] },
    ] };
    const report = spendCategories(sums, regular, { ...sums, expense: 160 })!;
    expect(report.items.map(i => [i.categoryId, i.amount, i.percent])).toEqual([
      ["custom", 240, 60], [transferSlice, 160, 40],
    ]);
    const transfer = categoryJump(range, turnover, transferSlice);
    expect(transfer.includeOwnTransfers).toBe(true);
    expect(journalTransactionFilter(transfer)).toEqual({ ...spendFilter(range, turnover), types: ["transfer"] });
    expect(journalTransactionFilter(categoryJump(range, turnover, "custom"))).toEqual({
      ...spendFilter(range, turnover), categoryId: "custom", types: ["expense"],
    });
    expect(spendCategories(sums, regular)).toBeNull();
    expect(spendCategories(sums, regular, { ...sums, baseCurrency: "USD", expense: 160 })).toBeNull();
  });
  it("сохраняет границы банковского интервала и не создаёт тысячи кнопок за все годы", () => {
    const row = { expense: 250, total: -250, missingRate: false };
    const other = { expense: 150, total: -150, missingRate: false };
    const data = { ...sums, daily: { "2016-01-02": row, "2026-12-01": other } };
    const all = { from: "", to: "" };
    const points = spendDates(all, data);
    expect(points.length).toBeLessThanOrEqual(31);
    expect(points[0].date).toBe("2016-01-02");
    const end = points[points.length - 1];
    expect(end.to).toBe("2026-12-01");
    expect(points.reduce((sum, p) => sum + p.value, 0)).toBe(sums.expense);
    expect(spendJump(end.date, bank, end.to)).toEqual({
      dateFrom: end.date, dateTo: end.to, accountId: "card", bankMode: true, bankWithoutTransfers: true,
    });
    expect(spendLabel(all)).toBe("Всё время");
    expect(spendFilter(all, bank).dateFrom).toBeUndefined();
    expect(spendDates({ from: "2026-10-25", to: "2026-12-06" }, data).map(p => [p.date, p.to, p.value])).toEqual([
      ["2026-10-25", "2026-10-31", 0], ["2026-11-01", "2026-11-30", 0], ["2026-12-01", "2026-12-06", 150],
    ]);
  });
});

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
