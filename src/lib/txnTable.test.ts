import { describe, expect, it } from "vitest";
import type { Txn } from "./api";
import { canRepeatToday, clickSort, DEFAULT_TABLE, groupRows, isDefaultTable, moveCol, orderedRows, parseTable, repeatToday, sortParam, toggleCol, withAccountingDays } from "./txnTable";

const t = (id: string, p: Partial<Txn>): Txn =>
  ({ id, type: "expense", date: "2026-11-01", accountId: "a1", accountName: "Карта", currencySymbol: "₽", currencyCode: "RUB", minorUnits: 2, amount: 100, categoryId: "c1", categoryName: "Еда", effectiveIncluded: true, ...p }) as Txn;

describe("Г8: таблица операций", () => {
  it("быстрый повтор готовит новую операцию на сегодня в валюте исходного счёта", () => {
    const source = t("a", { amount: 920, currencyCode: "JPY", minorUnits: 0, payee: "Кафе", tags: ["обед"] });
    expect(repeatToday(source, "2026-12-20")).toEqual({
      mode: "new", type: "expense", date: "2026-12-20",
      prefill: { accountId: "a1", categoryId: "c1", amount: 920, amountCurrency: "JPY", payee: "Кафе", tags: ["обед"] },
    });
    expect(source.date).toBe("2026-11-01");
  });

  it("кнопка повтора и меню одинаково исключают возвраты, части чеков, сверку и односторонний перевод", () => {
    for (const data of [{ refund: true }, { splitId: "s" }, { type: "adjustment" as const }, { unpairedOwnTransfer: true },
      { type: "transfer" as const, debtId: "loan" }, { type: "expense" as const, debtId: "loan" }]) {
      const source = t("a", data);
      expect(canRepeatToday(source)).toBe(false);
      expect(repeatToday(source, "2026-12-20")).toBeNull();
    }
  });

  it("добавляет даты учёта без второй записи и сохраняет порядок журнала", () => {
    const groups = groupRows([t("jan", { date: "2026-01-03" })], "day");
    const dates = ["2026-01-03", "2026-02-01"];
    const rows = withAccountingDays(groups, dates, DEFAULT_TABLE.sort);
    expect(rows.map(g => [g.key, g.rows.length])).toEqual([["2026-02-01", 0], ["2026-01-03", 1]]);
    expect(withAccountingDays(groups, dates, { by: "date", desc: false }).map(g => g.key)).toEqual(dates);
    expect(groups).toHaveLength(1);
  });
  it("разбирает сохранённое и возвращает обязательные столбцы", () => {
    expect(parseTable(null)).toEqual(DEFAULT_TABLE);
    expect(parseTable("{битое")).toEqual(DEFAULT_TABLE);
    const v = parseTable(JSON.stringify({ cols: ["payee", "date", "x", "date"], group: "day", sort: { by: "amount", desc: false } }));
    expect(v.cols).toEqual(["what", "payee", "date", "amount"]);
    expect(v.group).toBe("day");
    expect(v.sort).toEqual({ by: "amount", desc: false });
    expect(parseTable({ group: "weird", sort: { by: "rowid" } })).toEqual(DEFAULT_TABLE);
  });

  it("столбцы: новый перед суммой, обязательные не прячутся, сдвиг в пределах", () => {
    const a = toggleCol(DEFAULT_TABLE, "payee");
    expect(a.cols).toEqual(["date", "what", "account", "payee", "amount"]);
    expect(toggleCol(a, "payee").cols).toEqual(DEFAULT_TABLE.cols);
    expect(toggleCol(DEFAULT_TABLE, "amount")).toBe(DEFAULT_TABLE);
    expect(moveCol(DEFAULT_TABLE, "date", 1).cols).toEqual(["what", "date", "account", "amount"]);
    expect(moveCol(DEFAULT_TABLE, "date", -1)).toBe(DEFAULT_TABLE);
    expect(isDefaultTable(DEFAULT_TABLE)).toBe(true);
    expect(isDefaultTable(a)).toBe(false);
  });

  it("сортировка по заголовку и параметр для ядра", () => {
    expect(sortParam(DEFAULT_TABLE)).toBeUndefined();
    const byDateAsc = clickSort(DEFAULT_TABLE, "date");
    expect(sortParam(byDateAsc)).toBe("date:asc");
    expect(sortParam(clickSort(DEFAULT_TABLE, "amount"))).toBe("amount:desc");
    expect(sortParam(clickSort(DEFAULT_TABLE, "payee"))).toBe("payee:asc");
  });

  it("группы по первому появлению, итог только в одной валюте, чек — одной строкой", () => {
    const items = [
      t("1", { date: "2026-11-03", amount: 100 }),
      t("2", { date: "2026-11-02", type: "income", categoryId: "c2", categoryName: "Зарплата", amount: 500 }),
      t("3", { date: "2026-11-03", accountId: "a2", accountName: "USD", currencySymbol: "$", currencyCode: "USD", amount: 7 }),
      t("4", { date: "2026-11-01", splitId: "s", amount: 30 }),
      t("5", { date: "2026-11-01", splitId: "s", categoryId: "c3", amount: 20 }),
      t("6", { date: "2026-11-01", type: "transfer", categoryId: undefined, categoryName: undefined, amount: 999 }),
    ];
    const days = groupRows(items, "day");
    expect(days.map((g) => g.rows.length)).toEqual([2, 1, 2]);
    expect(days[0].total).toBeNull();
    expect(days[2].total?.amount).toBe(-50);
    const cats = groupRows(items, "category");
    expect(cats.map((g) => g.label)).toEqual(["Еда", "Зарплата", "Чеки на несколько категорий", "Переводы"]);
    expect(cats[1].total?.amount).toBe(500);
    expect(groupRows(items, "account").map((g) => g.label)).toEqual(["Карта", "USD"]);
    expect(orderedRows(items, "category").map((r) => r.key)).toEqual(["1", "3", "2", "split:s", "6"]);
    expect(groupRows(items, "none")).toHaveLength(1);
    // Один символ «¥» у юаня и иены: итог не складывается.
    const yen = [t("y1", { currencySymbol: "¥", currencyCode: "CNY", amount: 10000 }), t("y2", { currencySymbol: "¥", currencyCode: "JPY", minorUnits: 0, amount: 100 })];
    expect(groupRows(yen, "category")[0].total).toBeNull();
  });

  it("в группе видны исключённые строки, но в итог попадают только учитываемые позиции и возвраты", () => {
    const rows = [
      t("excluded-usd", { effectiveIncluded: false, currencyCode: "USD", currencySymbol: "$", amount: 455 }),
      t("part-1", { splitId: "receipt", amount: 250 }),
      t("part-2", { splitId: "receipt", amount: 120, effectiveIncluded: false }),
      t("refund", { type: "income", refund: true, amount: 40 }),
      t("excluded-refund", { type: "income", refund: true, amount: 35, effectiveIncluded: false }),
      t("transfer", { type: "transfer", amount: 100000 }),
      t("own-in", { type: "income", unpairedOwnTransfer: true, amount: 45000 }),
      t("own-out", { unpairedOwnTransfer: true, amount: 16000 }),
    ];
    const [group] = groupRows(rows, "day");
    expect(group.rows).toHaveLength(7);
    expect(group.total).toEqual({ amount: -210, currencyCode: "RUB", symbol: "₽", minorUnits: 2 });
    expect(groupRows([rows[0]], "day")[0].total).toBeNull();
    const transfers = groupRows(rows, "category").find(g => g.key === "transfer");
    expect(transfers?.rows.map(r => r.key)).toEqual(["transfer", "own-in", "own-out"]);
    expect(transfers?.total).toBeNull();
  });
});
