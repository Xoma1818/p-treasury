import { describe, expect, it } from "vitest";
import type { MatchSide, UnclearTransfer } from "../lib/api";
import { validStatementChoice } from "./StatementRowReview";
import { nextTransfer, simpleScope, transferDraft } from "./StatementReview";

describe("Разбор выписки", () => {
  it("снимает недоступную привязку без автоматического выбора добавления", () => {
    const side = { id: "receipt" } as MatchSide;
    const link = { action: "link", transactionId: side.id } as const;
    expect(validStatementChoice(link, [side], new Set(), true)).toEqual(link);
    expect(validStatementChoice(link, [{ ...side, linkBlockedReason: "Чек из нескольких частей" }], new Set(), true)).toBeUndefined();
    expect(validStatementChoice(link, [], new Set(), true)).toBeUndefined();
    expect(validStatementChoice(link, [side], new Set([side.id]), true)).toBeUndefined();
    expect(validStatementChoice(link, [side], new Set(), false)).toBeUndefined();
    expect(validStatementChoice({ action: "skip" }, [], new Set(), false)).toEqual({ action: "skip" });
  });

  it("оставляет подсказку без ответа и сбрасывает выбор при изменении строки", () => {
    const row = { revision: "a", decision: null, rule: { own: true, askOnly: true } } as UnclearTransfer;
    const initial = transferDraft(row);
    expect(initial.own).toBeNull();
    expect(initial.remember).toBe(false);
    const edit = { ...initial, own: true, remember: true, showSimilar: true, selection: [{ id: "2", revision: "b" }] };
    expect(transferDraft(row, edit)).toBe(edit);
    expect(transferDraft({ ...row, revision: "c", decision: false }, edit))
      .toEqual({ revision: "c", own: false, remember: false, showSimilar: false, selection: [] });
  });

  it("сравнивает на том же счёте и датах, не теряет условия поиска", () => {
    const filter = { accountId: "a", dateFrom: "2025-01-01", dateTo: "2025-03-31" };
    expect(simpleScope({ ...filter, bankMode: true, types: [], quick: [] })).toBe(true);
    expect(simpleScope({ ...filter, counted: true, sort: "amount:desc", limit: 50 })).toBe(true);
    expect(simpleScope({ ...filter, categoryId: "b" })).toBe(false);
    expect(simpleScope({ ...filter, search: "кафе" })).toBe(false);
    expect(simpleScope({ ...filter, paymentIds: [] })).toBe(false);
    expect(simpleScope({ ...filter, comparePayee: "" })).toBe(false);
    expect(simpleScope({ ...filter, bankMode: true, bankCategory: "" })).toBe(false);
    expect(simpleScope({ ...filter, types: ["income"] })).toBe(false);
  });

  it("выбирает одну следующую строку в том же списке, допускает отложенный ответ", () => {
    const rows = [null, true, null, false].map((decision, i) =>
      ({ id: String(i), decision }) as UnclearTransfer);
    expect(nextTransfer(rows, "0", false)).toBe(rows[2]);
    expect(nextTransfer(rows, "2", false)).toBe(rows[0]);
    expect(nextTransfer(rows, "1", true)).toBe(rows[3]);
    expect(nextTransfer(rows.slice(0, 2), "0", false)).toBeUndefined();
    expect(rows.map(r => r.decision)).toEqual([null, true, null, false]);
  });
});
