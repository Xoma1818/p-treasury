import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { addHomeCard, click, clickControl, money, openSection, saveHomeEditor, start, stop, waitText } from "./app.mjs";

const id = name => `[data-testid="${name}"]`;

test("цветные категории на Главной, в журнале и отчётах сохраняют суммы и приватность", async t => {
  const dir = mkdtempSync(join(tmpdir(), "kazna-category-icons-"));
  const { browser } = await start(dir, { homeDefaults: true, env: {
    XDG_DATA_HOME: join(dir, "xdg"), WEBVIEW2_USER_DATA_FOLDER: join(dir, "profile"), PTREASURY_VAULT_DIR: join(dir, "vault"),
  } });
  t.after(() => stop(browser));
  const invoke = (cmd, args = {}) => browser.executeAsync((name, input, done) =>
    window.__TAURI_INTERNALS__.invoke(name, input).then(value => done({ value }), e => done({ error: String(e) })),
  cmd, args).then(result => {
    assert.equal(result.error, undefined, cmd + ": " + result.error);
    return result.value;
  });
  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  const names = ["Основная карта", "Карта покупок"];
  await invoke("finish_onboarding", { setup: { baseCurrency: "RUB", defaultCategories: true,
    accounts: names.map((name, i) => ({ name, type: "debit", currencyCode: "RUB",
      openingBalance: i ? 0 : 10000000, openingDate: "2020-01-01", includeInTotal: true, creditLimit: null })) } });
  const getAccounts = () => invoke("list_accounts", { includeArchived: false });
  const accounts = await getAccounts();
  const [a, b] = names.map(name => accounts.find(c => c.name === name).id);
  const { today } = await invoke("app_info");
  const add = input => invoke("create_transaction", { input: { date: today, ...input }, eventId: null });
  const spends = [
    ["Рестораны", 120000, a], ["Аптеки", 65000, b], ["АЗС", 50000, a],
    ["Ремонт и мебель", 30000, b], ["Благотворительность", 15000, a],
  ];
  for (const [name, amount, accountId] of spends) {
    const categoryId = await invoke("create_category", { input: { name, kind: "expense", parentId: null } });
    await add({ type: "expense", accountId, categoryId, amount, payee: name });
  }
  await add({ type: "transfer", accountId: a, toAccountId: b, amount: 1000000, toAmount: 1000000 });
  const ledger = async () => ({
    cards: (await getAccounts()).map(c => [c.id, c.balance]).sort(),
    rows: (await invoke("list_transactions", { filter: {} })).items.map(row => row.id).sort(),
    expense: (await invoke("period_summary", { from: today, to: today })).expense,
  });
  const before = await ledger();
  assert.deepEqual(before.cards, [[a, 8815000], [b, 905000]].sort());
  assert.equal(before.expense, 280000);
  assert.equal(before.rows.length, 6);

  await browser.refresh();
  await browser.$(id("home-customize")).waitForDisplayed();
  await browser.$(id("home-customize")).click();
  await addHomeCard(browser, "trend");
  await saveHomeEditor(browser);
  const donut = id("home-donut");
  const badge = `${donut} ${id("category-badge")}`;
  const pharmacy = `${badge}:has([data-icon="pill"])`;
  await waitText(browser, pharmacy, money("650 ₽"));
  assert.match(await browser.$(pharmacy).getText(), /Аптеки/);
  await browser.keys(["Control", "h"]);
  await waitText(browser, pharmacy, /•••/);
  assert.doesNotMatch(await browser.$(pharmacy).getText(), /\d|₽/);
  await browser.keys(["Control", "h"]);
  await waitText(browser, pharmacy, money("650 ₽"));

  await openSection(browser, "Операции");
  await waitText(browser, id("txn-count"), /6 из 6/);
  const transfer = '//tr[@data-testid="txn-row" and .//div[normalize-space()="Перевод"]]';
  await browser.$(transfer).waitForExist();
  assert.equal(await browser.$(transfer + '//*[@data-testid="cat-mark"]').isExisting(), false);
  await browser.$('.txn-table [data-testid="cat-mark"][data-icon="pill"]').waitForExist();
  await openSection(browser, "Отчёты");
  await click(browser, "Структура");
  const row = id("cat-row") + '[data-category="Аптеки"]';
  await browser.$(row + ' [data-icon="pill"]').waitForExist();
  await waitText(browser, row, money("650 ₽"));
  await clickControl(browser, await browser.$(row + " .cat-link"), "Аптеки");
  await waitText(browser, id("txn-count"), /1 из 1/);
  assert.deepEqual(await ledger(), before);
});
