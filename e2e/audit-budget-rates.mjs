// Отдельный отрицательный сценарий PL-3. Ответ учебного сервера приходит после смены файла.
import assert from "node:assert/strict";
import { mkdtemp } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { start, stop } from "./app.mjs";

test("Ответ о курсах для бюджета А не меняет бюджет Б", async t => {
  const dir = await mkdtemp(join(tmpdir(), "kazna-rates-audit-"));
  let pending;
  const server = createServer((req, res) => {
    if (req.url.includes("18/10/2026") || decodeURIComponent(req.url).includes("18/10/2026")) {
      pending = res;
    } else res.writeHead(503).end();
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => {
    server.closeAllConnections();
    server.close();
  });
  const { browser } = await start(dir, { env: {
    WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), PTREASURY_VAULT_DIR: join(dir, "vault"),
    PTREASURY_UPDATE_URL: "http://127.0.0.1:9", NO_PROXY: "127.0.0.1,localhost",
    PTREASURY_CBR_URL: `http://127.0.0.1:${server.address().port}/scripts/XML_daily.asp`,
  } });
  t.after(() => stop(browser));
  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  const invoke = (cmd, input = {}) => browser.executeAsync((name, args, done) => {
    window.__TAURI_INTERNALS__.invoke(name, args).then(done, error => done({ error: String(error) }));
  }, cmd, input);
  const setup = { baseCurrency: "RUB", defaultCategories: true, accounts: [
    { name: "Карта", openingBalance: 10000, type: "debit", currencyCode: "RUB",
      openingDate: "2026-01-01", includeInTotal: true, creditLimit: null },
  ] };
  assert.equal(await invoke("finish_onboarding", { setup }), null);
  await browser.execute(() => {
    window.auditPending = window.__TAURI_INTERNALS__.invoke("load_cbr_rates", { date: "2026-10-18" })
      .then(() => "принят", () => "отклонён");
  });
  await browser.waitUntil(() => Boolean(pending), { timeout: 5000 });
  const second = await invoke("create_file", { name: "Второй учебный" });
  assert.equal(typeof second, "string");
  assert.equal(await invoke("set_setting", { key: "rates_auto", value: "0" }), null);
  const before = await invoke("list_rates");
  assert.ok(Array.isArray(before));
  pending.writeHead(200, { "Content-Type": "application/xml; charset=windows-1251" }).end(
    '<ValCurs Date="18.10.2026"><Valute><CharCode>USD</CharCode><Nominal>1</Nominal><Value>92,1500</Value></Valute></ValCurs>');
  const status = await browser.executeAsync(done => window.auditPending.then(done));
  const after = await invoke("list_rates");
  assert.ok(Array.isArray(after));
  t.diagnostic(`Ответ ${status}. Курсов в Б до ответа ${before.length}, после ${after.length}`);
  assert.deepEqual(after, before);
});
