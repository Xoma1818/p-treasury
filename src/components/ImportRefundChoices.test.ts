import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { ImportRefundChoice } from "../lib/api";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { ImportRefundChoices } from "./ImportRefundChoices";

const choice: ImportRefundChoice = {
  importId: "batch", creditId: "credit", payee: "Учебный магазин", account: "Основная карта", date: "2026-11-03",
  amount: 12345, currencyCode: "RUB",
  purchases: [
    { id: "first", date: "2026-11-01", amount: 45678, remaining: 34567, sourceStamp: "2026-11-01T10:21:30" },
    { id: "second", date: "2026-11-02", amount: 56789, remaining: 56789, sourceStamp: null },
  ],
};

function render(choices: ImportRefundChoice[], hide?: boolean, importId?: string) {
  const client = new QueryClient();
  client.setQueryData(["importRefundChoices", currentBudgetGeneration()], choices);
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  if (hide !== undefined) client.setQueryData(["settings"], { settings: { hide_amounts: hide ? "1" : "0" } });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(ImportRefundChoices, { importId, onBusyChange: () => {} })));
}

it("в выбранной загрузке видны только её вопросы", () => {
  const other = { ...choice, importId: "other", creditId: "other", payee: "Другой магазин" };
  const filtered = render([choice, other], false, "other");
  expect(filtered).toContain("Другой магазин");
  expect(filtered).not.toContain("Учебный магазин");
  expect(filtered).not.toContain("Следующее зачисление");
  expect(render([choice], false, "other")).not.toContain("refund-choice");
});

it("показывает зачисление, время и остаток покупки без заранее выбранного ответа", () => {
  const html = render([choice], false);
  expect(html).toContain("Учебный магазин");
  expect(html).toContain("Основная карта");
  expect(html).toContain("03.11.2026");
  expect(html).toContain("10:21:30");
  for (const amount of ["123,45", "456,78", "345,67", "567,89"]) expect(html).toContain(amount);
  expect(html.match(/type="radio"/g)).toHaveLength(2);
  expect(html).not.toContain("checked=");
  expect(html).toMatch(/data-testid="refund-confirm"[^>]*disabled/);
  expect(html).toContain("Оставить доходом");
});

it("скрывает все суммы, в том числе доступный остаток и время до загрузки настроек", () => {
  for (const hide of [true, undefined]) {
    const html = render([choice], hide);
    expect(html.match(/•••/g)).toHaveLength(4);
    expect(html).not.toMatch(/123,45|456,78|345,67|567,89/);
  }
});

it("при пустой очереди вопроса нет, при нескольких зачислениях можно перейти к следующему", () => {
  expect(render([])).not.toContain("refund-choice");
  const html = render([choice, { ...choice, creditId: "later" }], false);
  expect(html).toContain("Следующее зачисление");
  expect(html.match(/data-testid="refund-choice"/g)).toHaveLength(1);
});
