import { describe, expect, it } from "vitest";
import type { AccountForecast, Projection } from "./accountForecast";
import { basketCharges, readBasket, storeBasket, type BasketRow } from "./simulation";

const before: Projection = {
  start: 0, closing: 0, minimum: 0, minimumDate: "2026-11-01", pendingGap: 0, needed: 0,
  transferNeeded: 0, available: 0, shortfall: null, reserveRisk: null,
};
const plan: AccountForecast = {
  today: "2026-11-01", until: "2026-11-05", baseCurrency: "RUB", free: 0,
  missingRates: [], unassigned: [], trial: null,
  accounts: [
    { id: "card", name: "Карта", currencyCode: "RUB", symbol: "₽", minorUnits: 2, open: true, canPay: true, reserved: 0, before },
    { id: "other", name: "Кошелёк", currencyCode: "USD", symbol: "$", minorUnits: 2, open: true, canPay: false, reserved: 0, before },
  ],
};
const row: BasketRow = { id: 1, accountId: "card", enabled: true, text: "90,05", date: plan.today };

describe("Корзина", () => {
  it("оставляет выключенную позицию для редактирования, в расчёт берёт только включённые", () => {
    const rows = [row, { ...row, enabled: false, id: 2, text: "", accountId: "other" }];
    storeBasket(1, "RUB", rows);
    expect(readBasket(1, "RUB")).toEqual(rows);
    expect(basketCharges(rows, plan, 2)).toEqual([{ date: plan.today, accountId: "card", amount: 9005 }]);
    expect(readBasket(2, "RUB")).toEqual([]);
    expect(readBasket(1, "USD")).toEqual([]);
    expect(readBasket(null, "RUB")).toEqual([]);
    storeBasket(null, "RUB", []);
    expect(readBasket(1, "RUB")).toEqual([]);
  });

  it("запрещает неподходящую карту, цену и день зарплаты даже у одной позиции", () => {
    for (const patch of [{ accountId: "unknown" }, { accountId: "other" }, { text: "0" },
      { text: "-1" }, { text: "1,002" }, { date: plan.until }, { date: "2026-10-31" }]) {
      expect(basketCharges([row, { ...row, ...patch, id: 2 }], plan, 2)).toBeNull();
    }
    expect(basketCharges([{ ...row, date: "2026-11-04" }], plan, 2)?.[0].amount).toBe(9005);
  });
});
