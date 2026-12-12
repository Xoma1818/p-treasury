import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { BankTransferSettings, readTransferSettings } from "./BankTransferSettings";

it("сохраняет независимые настройки поступлений и трат и включает отсутствующие по умолчанию", () => {
  const all = { toOwnBank: true, toMarketplace: true, toPeople: true, fromOwnBank: true, fromPeople: true };
  expect(readTransferSettings()).toEqual(all);
  expect(readTransferSettings("{")).toEqual(all);
  expect(readTransferSettings('{"toPeople":false}')).toEqual({ ...all, toPeople: false });
  for (let mask = 0; mask < 32; mask++) {
    const saved = Object.fromEntries(Object.keys(all).map((key, index) => [key, Boolean(mask & (1 << index))]));
    expect(readTransferSettings(JSON.stringify(saved))).toEqual(saved);
  }
});

it("показывает общий выбор и при временном режиме «Без переводов» на обоих экранах", () => {
  const client = new QueryClient();
  const button = (screen: "txn" | "home", withoutTransfers: boolean) => renderToStaticMarkup(
    createElement(QueryClientProvider, { client }, createElement(BankTransferSettings, { screen, withoutTransfers })),
  );
  expect(button("txn", false)).toContain("disabled");
  client.setQueryData(["settings"], { settings: { bank_transfer_settings: '{"fromPeople":false,"toOwnBank":false}' }, prefsRevision: 0 });
  for (const screen of ["txn", "home"] as const) {
    for (const without of [true, false]) {
      const markup = button(screen, without);
      expect(markup).toContain('aria-haspopup="dialog"');
      expect(markup).toContain("3/5");
      expect(markup).not.toContain("disabled");
    }
  }
});
