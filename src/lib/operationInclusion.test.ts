import { describe, expect, it } from "vitest";
import type { BankLeg } from "./api";
import { operationInclusion } from "./operationInclusion";

const txn = { accountId: "a", toAccountId: null, inclusionOverride: null, toInclusionOverride: null, effectiveIncluded: true };
const leg: BankLeg = {
  accountId: "a", signedAmount: -100, category: "Еда", date: "2026-02-08", isTransfer: false, excludedByTransferSettings: false,
  inAnalytics: false, inclusionOverride: null, effectiveIncluded: false, isManual: false, refundPurchaseDate: null, refundPurchaseIncluded: null,
};

describe("Отметка учёта в журнале", () => {
  it("использует правила текущего режима до ручного выбора", () => {
    const operation = { ...txn, bankLegs: [leg] };
    expect(operationInclusion([operation], false)).toEqual({ pressed: true, hasOverride: false, available: true });
    expect(operationInclusion([operation], true)).toEqual({ pressed: false, hasOverride: false, available: true });
  });

  it("исключение вида перевода из сводки не меняет отметку самой операции", () => {
    const transfer = { ...txn, bankLegs: [{ ...leg, isTransfer: true, effectiveIncluded: true, excludedByTransferSettings: true }] };
    expect(operationInclusion([transfer], true)).toEqual({ pressed: true, hasOverride: false, available: true });
  });

  it("показывает правило стороны выбранного счёта и смешанный перенос на всех счетах", () => {
    const transfer = { ...txn, toAccountId: "b", toInclusionOverride: false, bankLegs: [
      { ...leg, effectiveIncluded: true, isTransfer: true }, { ...leg, accountId: "b", inclusionOverride: false, isTransfer: true },
    ] };
    for (const bank of [false, true]) {
      expect(operationInclusion([transfer], bank).pressed).toBe("mixed");
      expect(operationInclusion([transfer], bank, "a")).toEqual({ pressed: true, hasOverride: false, available: true });
      expect(operationInclusion([transfer], bank, "b")).toEqual({ pressed: false, hasOverride: true, available: true });
    }
  });

  it("отражает разные правила частей чека и сохраняет ручное разрешение для возврата исключённой покупки", () => {
    expect(operationInclusion([txn, { ...txn, effectiveIncluded: false }], false).pressed).toBe("mixed");
    expect(operationInclusion([{ ...txn, effectiveIncluded: false, inclusionOverride: true }], false))
      .toEqual({ pressed: true, hasOverride: true, available: true });
  });
});
