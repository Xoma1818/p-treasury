import { describe, expect, it } from "vitest";
import type { CompareRow } from "./api";
import { barWidth, equalDays, formatChange, hasNewAmount, isBetter, periodDays, periodJump, rowJump, splitRows } from "./compare";
import { journalTransactionFilter, readJournalFilter, saveJournalFilter } from "./journalFilters";

const row = (name: string, a: number, b: number): CompareRow => ({
  key: name,
  name,
  a,
  b,
  diff: b - a,
  percent: a ? Math.round(((b - a) / a) * 100) : null,
  presence: a && b ? "both" : a ? "onlyA" : "onlyB",
  children: [],
});

describe("сравнение периодов", () => {
  const pair = { aFrom: "2025-11-25", aTo: "2025-12-24", bFrom: "2025-12-25", bTo: "2026-01-24" };
  it.each([
    ["2026-01-01", "2025-12-01", "2026-01-01"],
    ["2026-01-12", "2025-12-12", "2026-01-12"],
    ["2026-03-31", "2026-02-28", "2026-03-28"],
    ["2024-03-31", "2024-02-29", "2024-03-29"],
    ["2026-12-26", "2026-11-26", "2026-12-26"],
    ["2026-12-31", "2026-11-30", "2026-12-30"],
  ])("с первого числа календарного месяца по %s с учётом длины прошлого", (day, aTo, bTo) => {
    const p = equalDays(day);
    expect(p).toEqual({ aFrom: aTo.slice(0, 8) + "01", aTo, bFrom: day.slice(0, 8) + "01", bTo });
    expect(periodDays(p.aFrom, p.aTo)).toBe(periodDays(p.bFrom, p.bTo));
  });

  it("каждая колонка ведёт к своему периоду и точной строке журнала", () => {
    const first = { dateFrom: pair.aFrom, dateTo: pair.aTo, types: ["expense"], counted: true };
    const r = row("transport", 1500, 0);
    expect(rowJump(pair, "expense", "category", r, "a")).toEqual({ ...first, categoryId: r.key });
    expect(rowJump(pair, "expense", "category", r, "a", "parent")).toEqual({ ...first, categoryId: r.key });
    const own = rowJump(pair, "expense", "category", r, "a", r.key);
    expect(own).toEqual({ ...first, compareCategory: r.key });
    expect(journalTransactionFilter(readJournalFilter(saveJournalFilter(own)))).toEqual(own);
    expect(rowJump(pair, "expense", "payee", row("", 10, 0), "a")).toEqual({ ...first, comparePayee: "" });
    expect(rowJump(pair, "income", "account", r, "b")).toEqual({
      dateFrom: pair.bFrom, dateTo: pair.bTo, counted: true, types: ["income"], accountId: r.key,
    });
    expect(periodJump(pair, "a", "balance")).toEqual({ ...first, types: ["expense", "income"] });
  });

  it("делит позиции на «больше», «меньше» и «без изменений» по силе изменения", () => {
    const s = splitRows([row("Кафе", 400, 300), row("Продукты", 1000, 1250), row("Аптека", 0, 150), row("Связь", 50, 50), row("Такси", 200, 0)]);
    expect(s.up.map((r) => r.name)).toEqual(["Продукты", "Аптека"]);
    expect(s.down.map((r) => r.name)).toEqual(["Такси", "Кафе"]);
    expect(s.same.map((r) => r.name)).toEqual(["Связь"]);
  });

  it("пишет изменение в процентах со знаком и прочерк при нулевой базе", () => {
    expect(formatChange(25)).toBe("+25 %");
    expect(formatChange(-25)).toBe("−25 %");
    expect(formatChange(0)).toBe("0 %");
    expect(formatChange(null)).toBe("—");
  });

  it("отличает новую сумму от первого появления получателя с полностью возвращённой покупкой", () => {
    expect(hasNewAmount({ presence: "onlyB", diff: 150 })).toBe(true);
    expect(hasNewAmount({ presence: "onlyB", diff: 0 })).toBe(false);
    expect(hasNewAmount({ presence: "both", diff: 150 })).toBe(false);
    expect(hasNewAmount({ presence: "both", diff: 0 })).toBe(false);
  });

  it("для расходов хорошо, когда меньше, для доходов — когда больше", () => {
    expect(isBetter("expense", -100)).toBe(true);
    expect(isBetter("expense", 100)).toBe(false);
    expect(isBetter("income", 100)).toBe(true);
  });

  it("полоска пропорциональна изменению, малая всё равно видна", () => {
    expect(barWidth(-500, 1000)).toBe(50);
    expect(barWidth(1, 100000)).toBe(1.5);
    expect(barWidth(0, 1000)).toBe(0);
  });
});
