import { describe, expect, it } from "vitest";
import { accountsToRestore } from "./importRecovery";

const card = { id: "card", name: "Карта", currencyCode: "RUB", lines: [3] };
const broker = { id: "broker", name: "Инвесткопилка", currencyCode: "RUB", lines: [3] };
const plan = { accountsToRestore: [card, broker], roundingTargets: { 3: broker.id } };
const link = { action: "link", transactionId: "purchase" } as const;

describe("Восстановление счетов при загрузке выписки", () => {
  it("при привязке покупки оставляет в плане только закрытый счёт округления", () => {
    expect(accountsToRestore(plan, { 3: link })).toEqual([broker]);
    expect(accountsToRestore({ accountsToRestore: [card] }, { 3: link })).toEqual([]);
  });

  it("пересчитывает план при смене решения, сохраняя исходный список", () => {
    expect(accountsToRestore(plan, { 3: { action: "skip" } })).toEqual([]);
    expect(accountsToRestore(plan, { 3: { action: "rememberSkip" } })).toEqual([]);
    expect(accountsToRestore(plan, { 3: { action: "add" } })).toEqual([card, broker]);
    expect(accountsToRestore(plan, {})).toEqual([card, broker]);
  });

  it("учитывает остальные строки для того же счёта", () => {
    const mixed = { ...plan, accountsToRestore: [{ ...card, lines: [3, 5] }, broker] };
    expect(accountsToRestore(mixed, { 3: link, 5: { action: "add" } })).toEqual(mixed.accountsToRestore);
    expect(accountsToRestore(mixed, { 3: link, 5: { action: "skip" } })).toEqual([broker]);
  });
});
