import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import type { BankOrigin, BankPreview } from "../lib/bankPreview";
import { today } from "../lib/dates";
import { useUi } from "../lib/store";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { BankScreenDialog } from "./BankScreenDialog";
import { blankCard, readCard } from "./BankCardCheck";

it("отличает пропуск от нулевых итогов и проверяет точность каждой пары", () => {
  expect(readCard(blankCard, 2)).toBeNull();
  expect(readCard({ ...blankCard, cost: "0" }, 2)).toMatch(/обе суммы/);
  expect(readCard({ ...blankCard, cost: "0", received: "0" }, 2)).toEqual({ expense: 0, income: 0, whole: true });
  expect(readCard({ cost: "1,23", received: "0", whole: true }, 2)).toMatch(/дробной части/);
  expect(readCard({ cost: "1,23", received: "0", whole: false }, 2)).toEqual({ expense: 123, income: 0, whole: false });
});

const origin: BankOrigin = {
  section: "transactions", generation: currentBudgetGeneration()!, scrollTop: 712, source: "refund-r",
  journal: { accountId: "wallet", dateFrom: "2026-03-01", bankMode: false, includeOwnTransfers: true },
  input: {
    from: "2026-01-15", to: "2026-01-27", accounts: ["card", "wallet"], currency: "RUB",
    expense: 73_124, income: 0, whole: false, withoutTransfers: true,
  },
  cost: "731,24", received: "0", selected: ["r"],
};

afterEach(() => {
  useUi.setState(useUi.getInitialState(), true);
  vi.unstubAllGlobals();
});

it("открывает весь чек и более позднее зачисление, сохраняя исходные условия журнала и сверки", () => {
  const ids = ["p", "part", "r"];
  useUi.getState().openBankOperations(origin, ids);
  expect(useUi.getState().txnFilter).toEqual({ paymentIds: ids, bankMode: true, bankWithoutTransfers: true });
  useUi.getState().returnToBank(origin.generation);
  expect(useUi.getState().txnFilter).toEqual(origin.journal);
  expect(useUi.getState().bankOrigin).toEqual({ ...origin, returning: true });
});

it("переход с Главной восстанавливает сверку только в том же бюджете и до новой навигации", () => {
  const home: BankOrigin = { ...origin, section: "home", journal: undefined };
  const open = () => useUi.getState().openBankOperations(home, ["p", "r"]);
  open();
  useUi.getState().returnToBank(origin.generation);
  expect(useUi.getState().section).toBe("home");
  expect(useUi.getState().txnFilter).toBeNull();
  open();
  useUi.getState().returnToBank(origin.generation + 1);
  expect(useUi.getState().bankOrigin).toBeNull();
  expect(useUi.getState().section).toBe("transactions");
  open();
  useUi.getState().go("transactions");
  expect(useUi.getState().bankOrigin).toBeNull();
  open();
  useUi.getState().showTransactions({ accountId: "third" });
  expect(useUi.getState().bankOrigin).toBeNull();
});

function render(hide?: boolean) {
  vi.stubGlobal("document", { activeElement: null });
  vi.stubGlobal("HTMLElement", class {});
  // Отрисовываем уже загруженный ответ, без фонового запроса в Tauri.
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  if (hide !== undefined) client.setQueryData(["settings"], {
    settings: { base_currency: "RUB", hide_amounts: hide ? "1" : "0" },
  });
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  client.setQueryData(["accounts", true, today()], ["card", "wallet", "third"].map(id => ({
    id, name: id, currencyCode: "RUB",
  })));
  const data: BankPreview = {
    result: { expense: 83_145, income: 0, sourceRows: 2, unknown: 0, missing: [], expenseGap: 10_021, incomeGap: 0, hints: [] },
    withTransfers: { expense: 88_145, income: 0, afterExpense: 78_124, missing: [] },
    withoutTransfers: { expense: 83_145, income: 0, afterExpense: 73_124, missing: [] },
    revision: "v1", afterGap: 0,
    refunds: [{
      id: "r", ids: ["p", "r"], date: "2026-02-01", amount: 10_021, currency: "RUB", accountId: "card",
      payee: "Учебный магазин", bankFlag: false, reason: "Банк исключил возврат", blocked: null,
      purchaseId: "p", purchaseAccountId: "wallet", purchase: 83_145, remaining: 83_145, after: 73_124,
      purchaseDate: "2026-01-15", purchaseCurrency: "RUB", purchasePayee: "Учебный магазин",
    }],
  };
  client.setQueryData(["bankScreen", origin.generation, origin.input, 0, origin.selected], data);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(BankScreenDialog, { scope: {}, withoutTransfers: false, restored: origin, onClose: () => {} })));
}

it("после возврата видны обе даты, исходная причина, счёт и суммы в обоих режимах", () => {
  const html = render(false);
  for (const text of ["С переводами", "Без переводов", "881,45", "831,45", "781,24", "731,24",
    "Банк исключил возврат", "Учебный магазин", "01.02.2026", "15.01.2026", "Подтвердить вычет"]) {
    expect(html).toContain(text);
  }
  expect(html.match(/aria-pressed="true"/g)).toHaveLength(2);
});

it("не показывает введённые суммы и результат предпросмотра под защитой", () => {
  for (const hidden of [true, undefined]) {
    const html = render(hidden);
    expect(html.match(/value="•••"/g)).toHaveLength(4);
    expect(html).not.toMatch(/731,24|100,21|831,45|881,45|781,24|Учебный магазин|Подтвердить вычет/);
  }
});
