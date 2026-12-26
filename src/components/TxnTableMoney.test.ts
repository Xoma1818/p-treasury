import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import type { Txn } from "../lib/api";
import * as fine from "../lib/fine";
import * as queries from "../lib/queries";
import { TxnTable } from "./TxnTable";

afterEach(() => { vi.restoreAllMocks(); });

const row = (id: number, patch: Partial<Txn> = {}) => ({
  id: String(id), date: "2026-12-01", type: "expense", effectiveIncluded: true,
  accountName: "Карта", categoryName: "Еда", minorUnits: 2, currencyCode: "EUR",
  currencySymbol: "€", amount: 1255, ...patch,
} as Txn);

function render(client: QueryClient, items: Txn[]) {
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(TxnTable, { items })));
}

it("читает настройки и валюты один раз для ста сумм журнала", () => {
  const client = new QueryClient();
  client.setQueryData(["settings"], { settings: { hide_amounts: "0" }, prefsRevision: 0 });
  const settings = vi.spyOn(queries, "useSettings");
  const currencies = vi.spyOn(queries, "useCurrencies");
  const prefs = vi.spyOn(fine, "useFine");
  const html = render(client, Array.from({ length: 100 }, (_, i) => row(i)));
  expect(html.match(/−12,55\s€/g)).toHaveLength(100);
  expect(settings).toHaveBeenCalledOnce();
  expect(currencies).toHaveBeenCalledOnce();
  expect(prefs).toHaveBeenCalledOnce();
});

it("закрывает суммы до чтения настроек и по маске, учитывает код и точность чека и долей", () => {
  const client = new QueryClient();
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  const items = [
    row(1, { splitId: "receipt" }), row(2, { splitId: "receipt" }),
    row(3, { countedShare: { amount: 420, budgetAmount: 37250, budgetCurrency: "RUB", missingRate: false } }),
    row(4, { type: "income" }),
  ];
  expect(render(client, items).match(/•••/g)).toHaveLength(5);
  client.setQueryData(["settings"], { settings: { hide_amounts: "0" }, prefsRevision: 0 });
  vi.spyOn(fine, "useFine").mockReturnValue({ ...fine.DEFAULT_FINE, code: true, kopecks: false });
  const html = render(client, items);
  expect(html).toMatch(/−25\sEUR/);
  expect(html).toMatch(/\+13\sEUR/);
  expect(html).toMatch(/373\sRUB/);
  expect(html).toMatch(/4\sEUR/);
  client.setQueryData(["settings"], { settings: { hide_amounts: "1" }, prefsRevision: 0 });
  const masked = render(client, items);
  expect(masked.match(/•••/g)).toHaveLength(5);
  expect(masked).not.toMatch(/EUR|RUB|€|₽/);
});

it("показывает обе стороны перевода между иеной и юанем и скрывает обе суммы по маске", () => {
  const client = new QueryClient();
  const transfer = { type: "transfer", currencySymbol: "¥", toCurrencySymbol: "¥" } as const;
  const items = [
    row(1, { ...transfer, currencyCode: "JPY", minorUnits: 0, amount: 100, toMinorUnits: 2, toAmount: 520 }),
    row(2, { ...transfer, currencyCode: "CNY", minorUnits: 2, amount: 520, toMinorUnits: 0, toAmount: 100 }),
  ];
  client.setQueryData(["settings"], { settings: { hide_amounts: "0" }, prefsRevision: 0 });
  const html = render(client, items);
  expect(html.match(/100\s¥/g)).toHaveLength(2);
  expect(html.match(/5,20\s¥/g)).toHaveLength(2);
  client.setQueryData(["settings"], { settings: { hide_amounts: "1" }, prefsRevision: 0 });
  expect(render(client, items).match(/•••/g)).toHaveLength(4);
});
