import { afterEach, describe, expect, it } from "vitest";
import { changeSelection, type BalanceOrigin } from "./balanceChange";
import { useUi } from "./store";
import { journalTransactionFilter } from "./journalFilters";

const source: BalanceOrigin = {
  section: "budget", from: "2026-03-19", to: "2026-04-18", accountIds: ["a", "b"],
  expanded: ["refund"], source: "refund", generation: 1, reviewMonth: "2026-03", reviewNote: "Поездка",
};

describe("Как изменился остаток", () => {
  afterEach(() => useUi.setState(useUi.getInitialState(), true));

  it("выбор счетов не затрагивает исходную раскладку и допускает пустой выбор", () => {
    const ids = changeSelection(source.accountIds, "b");
    expect(changeSelection(ids, "a")).toEqual([]);
    expect(changeSelection(ids, "c")).toEqual(["a", "c"]);
    expect(source.accountIds).toEqual(["a", "b"]);
  });

  it("возвращает месяц, выборку, заметку и раскрытую причину из журнала", () => {
    useUi.getState().showTransactions({ paymentIds: ["purchase", "refund"] }, undefined, source);
    expect(journalTransactionFilter(useUi.getState().txnFilter!)).toEqual({ paymentIds: ["purchase", "refund"] });
    useUi.setState({ txnFilter: null });
    useUi.getState().returnToBalance();
    expect(useUi.getState().section).toBe("budget");
    expect(useUi.getState().balanceOrigin).toEqual(source);
  });

  it("сброс через навигацию и новая выборка не возвращают к прежней сверке", () => {
    useUi.getState().showTransactions({ paymentIds: ["a"] }, undefined, source);
    useUi.getState().go("transactions");
    expect(useUi.getState().balanceOrigin).toBeNull();
    useUi.getState().showTransactions({ paymentIds: ["a"] }, undefined, source);
    useUi.getState().showTransactions({ accountId: "c" });
    useUi.getState().returnToBalance();
    expect(useUi.getState().section).toBe("transactions");
    expect(useUi.getState().balanceOrigin).toBeNull();
  });
});
