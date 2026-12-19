import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { BankImportDecision, ImportChanges, ImportImpactRequest } from "../lib/api";
import { ImportImpactPanel } from "./ImportImpact";

const link: ImportChanges = {
  baseCurrency: "RUB", expense: 0, income: 0, missingRates: [],
  bank: { expense: 7360, income: 0, missingRates: [], withoutTransfers: true },
  accounts: [
    { id: "card", name: "Карта", currencyCode: "RUB", minorUnits: 2, before: 85280, after: 82640, delta: -2640 },
    { id: "broker", name: "Копилка", currencyCode: "RUB", minorUnits: 2, before: 0, after: 2640, delta: 2640 },
  ],
};

function render(choice: BankImportDecision | null, row: ImportChanges | null, totals: ImportChanges, hidden = false) {
  const client = new QueryClient();
  client.setQueryData(["settings"], { settings: { hide_amounts: hidden ? "1" : "0" } });
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  const request: ImportImpactRequest = {
    path: "учебная.csv", fileDigest: "test", accountId: null, csvMapping: null, transferOverrides: {},
    restoreArchivedAccounts: false, bankDecisions: choice ? { 2: choice } : {}, reviewLine: row ? 2 : null,
  };
  return renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(ImportImpactPanel, { unresolved: 0, result: { request, data: { row, totals } } })));
}

it("отделяет округление при связи от итога всего файла и скрывает суммы в обоих расчётах", () => {
  const choice = { action: "link", transactionId: "manual" } as const;
  const totals = { ...link, income: 2520 };
  const html = render(choice, link, totals);
  const [single, file] = html.split("Итог по всему файлу");
  expect(single).toContain("Если связать с выбранной записью");
  expect(single).not.toMatch(/Если добавить отдельно|25,20/);
  expect(single).toMatch(/Журнал Kazna.*Траты.*>0\s*₽/);
  expect(single).toMatch(/Как в банке · без переводов.*\+73,60\s*₽/);
  expect(single).toMatch(/−26,40\s*RUB.*\+26,40\s*RUB/);
  expect(file).toMatch(/с этим решением.*\+25,20\s*₽/);
  const hidden = render(choice, link, totals, true);
  expect(hidden).toContain("•••");
  expect(hidden).not.toMatch(/73,60|26,40|25,20|852,80|826,40|₽|RUB/);
});

it("показывает изменения банковских отметок при нулевом движении по счетам", () => {
  const totals = { ...link, accounts: [], bank: { expense: -7360, income: 12500, missingRates: ["USD"], withoutTransfers: false } };
  const html = render(null, null, totals);
  expect(html).toMatch(/Как в банке.*−73,60\s*₽.*\+125\s*₽/);
  expect(html).toContain("Нет курса для USD");
  expect(html).toContain("Остатки на счетах не изменятся");
  expect(render(null, null, { ...totals, bank: null })).not.toContain("Как в банке");
});
