import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { click, fill, money, openSection, start, stop, waitText } from "./app.mjs";

const id = name => `[data-testid="${name}"]`;

async function checkWithoutTransfers(browser) {
  const invoke = async (cmd, args = {}) => {
    const reply = await browser.executeAsync((name, input, done) => {
      window.__TAURI_INTERNALS__.invoke(name, input).then(value => done({ value }), e => done({ error: String(e) }));
    }, cmd, args);
    assert.equal(reply.error, undefined, cmd + ": " + reply.error);
    return reply.value;
  };
  const press = name => browser.$(id(name)).click();
  const shown = (name, pattern) => waitText(browser, id(name), pattern);
  const count = n => shown("txn-count", new RegExp(`Показано ${n} из ${n}\\b`));
  const amount = (name, value) => shown(name, new RegExp(`(?<![\\d.,])${money(value + " ₽").source}`));
  const flows = async (income, expense, net) => {
    await amount("txn-flow-income", income);
    await amount("txn-flow-expense", expense);
    await amount("txn-flow-net", net);
  };
  const journalMode = active => browser.$(id("txn-without-transfers") + `[aria-checked="${active}"]`).waitForExist();
  const homeMode = active => browser.$(id("home-without-transfers") + `[aria-checked="${active}"]`).waitForExist();

  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  const names = ["Первая карта", "Вторая карта"];
  await invoke("finish_onboarding", { setup: { baseCurrency: "RUB", defaultCategories: true,
    accounts: names.map((name, i) => ({ name, type: "debit", currencyCode: "RUB", openingBalance: i ? 0 : 5000000,
      openingDate: "2020-01-01", includeInTotal: true, creditLimit: null })) } });
  const accounts = () => invoke("list_accounts", { includeArchived: false });
  const cards = await accounts();
  const [a, b] = names.map(name => cards.find(c => c.name === name).id);
  const { today } = await invoke("app_info");
  const { month } = await invoke("month_of", { date: today });
  const [y, m] = month.split("-").map(Number);
  const previous = new Date(Date.UTC(y, m - 2, 10)).toISOString().slice(0, 10);
  const categories = await invoke("list_categories", { includeArchived: false });
  const category = kind => categories.find(c => c.kind === kind && !c.parentId).id;
  const create = input => invoke("create_transaction", { input: { date: today, ...input }, eventId: null });
  await create({ type: "transfer", accountId: a, toAccountId: b, amount: 3500000, toAmount: 3500000 });
  await create({ type: "transfer", accountId: b, toAccountId: a, amount: 500000, toAmount: 500000 });
  await create({ type: "income", accountId: a, amount: 200000, categoryId: category("income"), payee: "Учебный доход" });
  const purchase = await create({ type: "expense", accountId: b, amount: 62000, categoryId: category("expense"), payee: "Учебный обед" });
  await invoke("create_refund", { input: { of: purchase, date: today, amount: 2000, inPurchaseMonth: false } });
  const spread = await create({ type: "expense", accountId: a, date: previous, amount: 90000, categoryId: category("expense"), payee: "Три месяца" });
  await invoke("set_transaction_spread", { id: spread, months: 3 });
  const ledger = async () => ({
    balances: (await accounts()).map(c => [c.id, c.balance]).sort(),
    ids: (await invoke("list_transactions", { filter: {} })).items.map(row => row.id).sort(),
  });
  const before = await ledger();
  assert.deepEqual(before.balances, [[a, 2110000], [b, 2940000]].sort());
  assert.equal(before.ids.length, 6);

  await browser.refresh();
  await homeMode(false);
  await shown("home-recent", /Перевод/);
  await amount("total-balance", "50 500");
  await press("home-without-transfers");
  await homeMode(true);
  await amount("explain-income", "2 000");
  await amount("explain-expense", "900");
  await amount("explain-saldo", "1 100");
  assert.doesNotMatch(await shown("home-recent", /Три месяца/), /Перевод/);
  await browser.refresh();
  await homeMode(true);
  await press("home-period-operations");
  await journalMode(true);
  await count(4);
  await flows("2 000", "900", "1 100");
  await amount("txn-period-share", "300");
  await browser.keys(["Control", "h"]);
  const masked = await shown("txn-flow-summary", /•••/);
  assert.doesNotMatch(masked, /₽|\d/);
  await browser.keys(["Control", "h"]);
  await flows("2 000", "900", "1 100");

  await openSection(browser, "Счета");
  await browser.$(id("account-row") + '[data-name="Первая карта"]').$("button=Операции").click();
  await browser.$("button=Этот месяц").click();
  await journalMode(false);
  await count(3);
  await press("txn-without-transfers");
  await journalMode(true);
  await count(1);
  await shown("chip-account", /Первая карта/);
  await flows("2 000", "0", "2 000");
  await click(browser, "Сохранить вид");
  await fill(browser, "viewName", "Карта без переводов");
  await click(browser, "Сохранить", '//*[@data-testid="views-transactions"]');
  await shown("views-transactions", /Карта без переводов/);
  await fill(browser, "search", "Такой записи нет");
  await count(0);
  await flows("0", "0", "0");
  await fill(browser, "search", "");
  await press("txn-without-transfers");
  await count(3);
  await click(browser, "Карта без переводов", '//*[@data-testid="views-transactions"]');
  await journalMode(true);
  await count(1);
  await flows("2 000", "0", "2 000");

  await openSection(browser, "Отчёты");
  await browser.$(id("report-expense") + " button").click();
  await journalMode(false);
  await count(3);
  await press("txn-without-transfers");
  await journalMode(true);
  await flows("0", "900", "−900");
  await count(3);
  await amount("txn-period-share", "300");
  await press("txn-without-transfers");
  await journalMode(false);
  await count(3);
  await amount("txn-period-share", "300");
  await press("back-to-report");
  await amount("report-expense", "900");

  await openSection(browser, "Главная");
  await homeMode(true);
  await press("home-without-transfers");
  await homeMode(false);
  await shown("home-recent", /Перевод/);
  await amount("total-balance", "50 500");
  assert.deepEqual(await ledger(), before);
}

test("Без переводов на Главной и в журнале: возврат, доля за период, один счёт и сохранённый вид", async t => {
  const dir = mkdtempSync(join(tmpdir(), "kazna-without-transfers-"));
  const { browser } = await start(dir, { homeDefaults: true,
    env: { XDG_DATA_HOME: join(dir, "xdg-data"), WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview") } });
  t.after(() => stop(browser));
  await checkWithoutTransfers(browser);
});
