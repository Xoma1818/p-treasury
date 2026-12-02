import { expect, it } from "vitest";
import { transferAmounts } from "./transferAmounts";

it("зачисление RUB сохраняет копейки, списание JPY требует отдельного числа в иенах", () => {
  const incoming = { amount: "1200,55", minor: 2, otherMinor: 0, creditFirst: true, crossCurrency: true };
  expect(transferAmounts({ ...incoming, otherAmount: "" })).toEqual({ primary: 120055, credit: 120055, debit: null });
  expect(transferAmounts({ ...incoming, otherAmount: "2500,10" }).debit).toBeNull();
  expect(transferAmounts({ ...incoming, otherAmount: "2500" })).toEqual({ primary: 120055, credit: 120055, debit: 2500 });
});

it("для расхода известна сумма списания, в одной валюте обе стороны равны", () => {
  const outgoing = { amount: "2500", minor: 0, otherMinor: 2, creditFirst: false, crossCurrency: true };
  expect(transferAmounts({ ...outgoing, otherAmount: "" })).toEqual({ primary: 2500, debit: 2500, credit: null });
  expect(transferAmounts({ ...outgoing, otherAmount: "1200,55" })).toEqual({ primary: 2500, debit: 2500, credit: 120055 });
  for (const creditFirst of [true, false]) {
    expect(transferAmounts({ amount: "300", otherAmount: "400", minor: 2, otherMinor: 2, creditFirst, crossCurrency: false }))
      .toEqual({ primary: 30000, debit: 30000, credit: 30000 });
  }
});
