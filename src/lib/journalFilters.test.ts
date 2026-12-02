import { describe, expect, it } from "vitest";
import { journalTransactionFilter, readJournalFilter, saveJournalFilter, type JournalFilter } from "./journalFilters";

describe("журнал без переводов", () => {
  it("переключает банковские переводы только в сводке и сохраняет тот же журнал в сохранённом виде", () => {
    const scope = { accountId: "card", dateFrom: "2026-01-01", dateTo: "2026-12-02", bankMode: true };
    const view = { ...scope, bankWithoutTransfers: true, includeOwnTransfers: true };
    expect(journalTransactionFilter(view)).toEqual(scope);
    expect(journalTransactionFilter({ ...scope, bankWithoutTransfers: false })).toEqual(scope);
    expect(journalTransactionFilter({ ...view, counted: true, budgetMonth: "2026-11" })).toEqual(scope);
    expect(readJournalFilter(saveJournalFilter(view))).toEqual(view);
  });
  it("меняет только сводку и сохраняет состав строк при переключении на одном счёте", () => {
    const filter: JournalFilter = { accountId: "card", dateFrom: "2026-01-01", counted: true };
    const turnover = { ...filter, includeOwnTransfers: true };
    expect(journalTransactionFilter(turnover)).toEqual(journalTransactionFilter(filter));
    expect(readJournalFilter(saveJournalFilter(turnover))).toEqual(turnover);
    const hidden = readJournalFilter({ ...turnover, types: ["income", "expense", "adjustment"] });
    expect(journalTransactionFilter(hidden)).toEqual({ ...filter, types: ["expense", "income", "adjustment"] });
    expect(saveJournalFilter(hidden).includeOwnTransfers).toBe(true);
  });
  it("открывает старый сохранённый вид и переход с Главной с верными датами учёта", () => {
    const period = { counted: true, dateFrom: "2026-12-01", dateTo: "2026-12-31" };
    const view = readJournalFilter({ ...period, types: ["income", "adjustment", "expense"] });
    expect(view.withoutTransfers).toBe(true);
    expect(journalTransactionFilter(view)).toEqual({ ...period, types: ["expense", "income", "adjustment"] });
    expect(saveJournalFilter({ ...view, search: "маркет" })).toEqual({ ...period, types: ["expense", "income", "adjustment"] });
    expect(journalTransactionFilter({ ...view, withoutTransfers: undefined })).toEqual(period);
  });

  it("оставляет условия отчёта и распределённые расходы при включении и повторном открытии вида", () => {
    const drilldown: JournalFilter = { types: ["expense"], counted: true, categoryId: "groceries", budgetMonth: "2026-12" };
    expect(readJournalFilter(drilldown).withoutTransfers).toBeUndefined();
    const on = readJournalFilter(saveJournalFilter({ ...drilldown, withoutTransfers: true }));
    expect(on.withoutTransfers).toBe(true);
    expect(journalTransactionFilter(on)).toEqual(drilldown);
    expect(journalTransactionFilter({ ...on, withoutTransfers: false })).toEqual(drilldown);
  });

  it("пересекает исходный набор типов, не меняя его для выключения переключателя", () => {
    const mixed: JournalFilter = { types: ["transfer", "income"], paymentIds: ["one", "two"] };
    const on = { ...mixed, withoutTransfers: true };
    expect(journalTransactionFilter(on)).toEqual({ types: ["income"], paymentIds: ["one", "two"] });
    expect(journalTransactionFilter({ ...on, withoutTransfers: false })).toEqual(mixed);
  });

  it("возвращает пустую выборку, если исходный вид подписки содержит только переводы", () => {
    const onlyTransfers: JournalFilter = { types: ["transfer"], subscription: { key: "monthly", currencyCode: "RUB" } };
    expect(journalTransactionFilter({ ...onlyTransfers, withoutTransfers: true }, ["one"])).toEqual({ types: [], paymentIds: [] });
    expect(journalTransactionFilter(onlyTransfers, ["one"])).toEqual({ types: ["transfer"], paymentIds: ["one"] });
  });
});
