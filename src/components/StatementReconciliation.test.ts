import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import type { Account, StatementRow } from "../lib/api";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { StatementReconciliation, statementApproval, statementDates } from "./StatementReconciliation";

const account = {
  id: "card", name: "Учебная карта", type: "debit", currencyCode: "RUB", currencySymbol: "₽", minorUnits: 2,
} as Account;
const draft = { account, date: "2025-01-19", text: "0" };
const quote: StatementRow = {
  accountId: account.id, date: draft.date, balance: 0, actualBalance: 0, difference: 0,
  openingDate: "2025-01-01", openingBalance: 12345, suggestedOpening: null, reason: null,
  credited: 0, debited: 12000, transfersOut: 345, transfersIn: 0, refunds: 0, adjustments: 0,
  roundings: 345, afterDate: 1, revision: "v1",
};

it("для повторной выписки выбирает последнюю дату каждого источника, пропуская ошибки", () => {
  expect(statementDates([
    { accountId: "a", date: "2025-01-11", error: null },
    { accountId: "b", date: "2025-01-20", error: null },
    { accountId: "b", date: "2025-01-12", error: null },
    { accountId: "a", date: "2025-01-14", error: null },
    { accountId: "c", date: "2025-01-21", error: "ошибка счёта" },
    { accountId: null, date: "2025-01-22", error: null },
  ])).toEqual([{ accountId: "a", date: "2025-01-14" }, { accountId: "b", date: "2025-01-20" }]);
});

it("подтверждает явный ноль и не подменяет нулём отсутствие ввода или ошибку", () => {
  expect(statementApproval(draft, quote)).toEqual({
    accountId: "card", date: draft.date, actualBalance: 0, revision: "v1", action: "confirm",
  });
  for (const text of ["", " ", "12,345", "1/0"]) expect(statementApproval({ ...draft, text }, quote)).toBeNull();
  expect(statementApproval({ ...draft, saved: true }, quote)).toBeNull();
  expect(statementApproval({ ...draft, date: "2025-01-20" }, quote)).toBeNull();
  expect(statementApproval(draft, { ...quote, accountId: "other" })).toBeNull();
  expect(statementApproval(draft, { ...quote, transfersOut: Number.MAX_SAFE_INTEGER + 1 })).toBeNull();
});

it("изменяет старт только после подтверждения полной истории и именно текущего предложения ядра", () => {
  const suggested = { ...quote, balance: -255, difference: 255, suggestedOpening: 255 };
  expect(statementApproval(draft, suggested)).toBeNull();
  expect(statementApproval({ ...draft, fullHistory: true }, suggested)).toBeNull();
  expect(statementApproval({ ...draft, openingRevision: "v1" }, suggested)).toBeNull();
  const consent = { ...draft, fullHistory: true, openingRevision: "v1" };
  expect(statementApproval(consent, suggested)).toMatchObject({ action: "setOpening", fullHistory: true, revision: "v1" });
  expect(statementApproval(consent, { ...suggested, revision: "v2" })).toBeNull();
  expect(statementApproval(consent, { ...suggested, suggestedOpening: null })).toBeNull();
  expect(statementApproval({ ...consent, text: "1" }, suggested)).toBeNull();
});

afterEach(() => vi.unstubAllGlobals());

function render(hide?: boolean) {
  vi.stubGlobal("document", { activeElement: null });
  vi.stubGlobal("HTMLElement", class {});
  const client = new QueryClient();
  const sources = [
    { account, date: draft.date },
    { account: { ...account, id: "portfolio", name: "Накопления", type: "investment" as const }, date: "2025-01-15" },
  ];
  const rows = sources.map(({ account, date }) => ({ accountId: account.id, date, actualBalance: null }));
  client.setQueryData(["statementPreview", currentBudgetGeneration(), { importId: null, rows }],
    rows.map(input => ({ ...quote, ...input, balance: 67891, difference: null })));
  if (hide !== undefined) client.setQueryData(["settings"], { settings: { hide_amounts: hide ? "1" : "0" } });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(StatementReconciliation, { sources, importId: null, onClose: () => {} })));
}

it("у каждого счёта своя дата и пустое поле, пока не введён остаток банка", () => {
  const html = render(false);
  expect(html).toContain('value="2025-01-15"');
  expect(html).toContain('value="2025-01-19"');
  expect(html.match(/Нужен остаток/g)).toHaveLength(2);
  expect(html).toContain("без переоценки");
  expect(html).toContain("678,91");
  expect(html).toContain("123,45");
  expect(html).toContain("из них округления");
  expect(html).toMatch(/data-testid="statement-complete"[^>]*disabled/);
});

it("режим приватности скрывает поля, остаток, округления и все части расчёта", () => {
  for (const hide of [true, undefined]) {
    const html = render(hide);
    expect(html.match(/value="•••"/g)).toHaveLength(2);
    expect(html).not.toMatch(/123,45|678,91|3,45/);
    expect(html).toMatch(/data-testid="statement-complete"[^>]*disabled/);
  }
});
