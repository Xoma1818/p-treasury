import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { WIN, onboard, start, stop } from "./app.mjs";

test("WebView2 читает операцию через штатный IPC до и после ошибки", { skip: !WIN }, async t => {
  const dir = mkdtempSync(join(tmpdir(), "kazna-ipc-"));
  const { browser } = await start(dir, { homeDefaults: true, verboseDriver: false, env: {
    WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), PTREASURY_VAULT_DIR: join(dir, "vault"),
  } });
  t.after(() => stop(browser));
  await onboard(browser, [{ name: "Учебная карта", balance: "1000" }]);
  const result = await browser.executeAsync(done => {
    const api = window.__TAURI_INTERNALS__;
    const accounts = () => api.invoke("list_accounts", { includeArchived: false });
    (async () => {
      const { today } = await api.invoke("app_info");
      const [card] = await accounts();
      const categories = await api.invoke("list_categories", { includeArchived: false });
      const categoryId = categories.find(c => c.kind === "expense").id;
      const id = await api.invoke("create_transaction", { input: {
        type: "expense", accountId: card.id, categoryId, date: today, amount: 12550, payee: "Учебная покупка",
      }, eventId: null });
      async function ledger() {
        const page = await api.invoke("list_transactions", { filter: { limit: 100 } });
        const period = await api.invoke("period_summary", { from: today, to: today });
        return [page.total, (await accounts())[0].balance, period.income, period.expense];
      }
      const before = await ledger();
      // При отказе CSP ответы через postMessage тоже верны. Проверяем сам транспорт.
      const url = api.convertFileSrc("get_transaction", "ipc");
      let requests = 0;
      function count(entries) {
        requests += entries.filter(e => e.initiatorType === "fetch" && e.name === url).length;
      }
      const observer = new PerformanceObserver(list => count(list.getEntries()));
      observer.observe({ type: "resource" });
      const callbacks = api.callbacks instanceof Map ? api.callbacks : null;
      const amounts = [];
      let retained = callbacks ? 0 : null;
      try {
        for (const key of [id, "нет-такой-операции", id]) {
          // Учитываем только регистрации этого вызова, без фоновых запросов Главной.
          const existing = new Set(callbacks?.keys());
          const reply = api.invoke("get_transaction", { id: key });
          const own = callbacks && [...callbacks.keys()].filter(k => !existing.has(k));
          amounts.push(await reply.then(row => row.amount, () => "отказ"));
          if (own) retained += own.filter(k => callbacks.has(k)).length;
        }
        const after = await ledger();
        count(observer.takeRecords());
        return { before, after, amounts, requests, retained };
      } finally {
        observer.disconnect();
      }
    })().then(done, error => done({ failure: String(error) }));
  });
  assert.equal(result.failure, undefined, result.failure);
  assert.deepEqual(result.before, [1, 87450, 0, 12550]);
  assert.deepEqual(result.after, result.before);
  assert.deepEqual(result.amounts, [12550, "отказ", 12550]);
  assert.equal(result.requests, 3, "Ожидались три запроса fetch к локальному каналу Tauri");
  if (result.retained === null) t.diagnostic("У этой версии Tauri нет счётчика обратных вызовов");
  else assert.equal(result.retained, 0, "После ответа остались обратные вызовы команды");
});
