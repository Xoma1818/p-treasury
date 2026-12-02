import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { click, clickControl, fill, money, openSection, save, start, stop, waitText } from "./app.mjs";

const id = name => `[data-testid="${name}"]`;

async function checkWithoutTransfers(browser, dir) {
  const invoke = async (cmd, args = {}) => {
    const reply = await browser.executeAsync((name, input, done) => {
      window.__TAURI_INTERNALS__.invoke(name, input).then(value => done({ value }), e => done({ error: String(e) }));
    }, cmd, args);
    assert.equal(reply.error, undefined, cmd + ": " + reply.error);
    return reply.value;
  };
  const press = async name => clickControl(browser, await browser.$(id(name)), name);
  const shown = (name, pattern) => waitText(browser, id(name), pattern);
  const count = n => shown("txn-count", new RegExp(`Показано ${n} из ${n}\\b`));
  const amount = (name, value) => shown(name, new RegExp(`(?<![\\d.,])${money(value + " ₽").source}`));
  const flows = async (income, expense, net) => {
    await amount("txn-flow-income", income);
    await amount("txn-flow-expense", expense);
    await amount("txn-flow-net", net);
  };
  const journalSwitch = "txn-without-own-transfers";
  const homeSwitch = "home-without-own-transfers";
  const journalMode = includeOwn => browser.$(id(journalSwitch) + `[aria-checked="${!includeOwn}"]`).waitForExist();
  const homeMode = includeOwn => browser.$(id(homeSwitch) + `[aria-checked="${!includeOwn}"]`).waitForExist();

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
  await create({ type: "income", accountId: a, amount: 120000, categoryId: category("income"), payee: "Перевод от человека" });
  await create({ type: "expense", accountId: b, amount: 70000, categoryId: category("expense"), payee: "Перевод человеку" });
  const purchase = await create({ type: "expense", accountId: b, amount: 62000, categoryId: category("expense"), payee: "Учебный обед" });
  await invoke("create_refund", { input: { of: purchase, date: today, amount: 2000, inPurchaseMonth: false } });
  const spread = await create({ type: "expense", accountId: a, date: previous, amount: 90000, categoryId: category("expense"), payee: "Три месяца" });
  await invoke("set_transaction_spread", { id: spread, months: 3 });
  const ledger = async () => ({
    balances: (await accounts()).map(c => [c.id, c.balance]).sort(),
    ids: (await invoke("list_transactions", { filter: {} })).items.map(row => row.id).sort(),
  });
  const before = await ledger();
  assert.deepEqual(before.balances, [[a, 2230000], [b, 2870000]].sort());
  assert.equal(before.ids.length, 8);

  await browser.refresh();
  await homeMode(false);
  const recent = await shown("home-recent", /Три месяца/);
  assert.match(recent, /Первая карта → Вторая карта/);
  await amount("total-balance", "51 000");
  await press(homeSwitch);
  await homeMode(true);
  await amount("explain-income", "3 200");
  await amount("explain-expense", "1 600");
  await amount("explain-saldo", "1 600");
  await amount("home-flow-income", "43 200");
  await amount("home-flow-expense", "41 600");
  assert.match(await shown("home-recent", /Три месяца/), /Первая карта → Вторая карта/);
  await browser.refresh();
  await homeMode(true);
  await press("home-period-operations");
  await journalMode(true);
  await count(8);
  await flows("43 200", "41 600", "1 600");
  const displayed = () => browser.$$('[data-testid="txn-row"]').map(row => row.getText());
  const rowsWithTransfers = await displayed();
  assert.equal(rowsWithTransfers.filter(row => row.includes(" → ")).length, 2);
  await press(journalSwitch);
  await journalMode(false);
  await flows("3 200", "1 600", "1 600");
  assert.deepEqual(await displayed(), rowsWithTransfers);
  await amount("txn-period-share", "300");
  await browser.keys(["Control", "h"]);
  const masked = await shown("txn-flow-summary", /•••/);
  assert.doesNotMatch(masked, /₽|\d/);
  await browser.keys(["Control", "h"]);
  await flows("3 200", "1 600", "1 600");

  await openSection(browser, "Счета");
  await browser.$(id("account-row") + '[data-name="Первая карта"]').$("button=Операции").click();
  await browser.$("button=Этот месяц").click();
  await journalMode(false);
  await count(4);
  await flows("3 200", "0", "3 200");
  await press(journalSwitch);
  await journalMode(true);
  await count(4);
  await shown("chip-account", /Первая карта/);
  await flows("8 200", "35 000", "−26 800");
  const outgoing = await browser.$('//*[@data-testid="txn-row" and contains(., "Первая карта → Вторая карта")]//*[@data-testid="txn-select"]');
  await outgoing.click();
  await shown("sel-sum", /Выбрано 1: расходы \+ исходящие переводы 35\s*000 ₽, доходы \+ входящие переводы 0 ₽/);
  await press(journalSwitch);
  await shown("sel-sum", /Выбрано 1: расходы 0 ₽, доходы 0 ₽/);
  await press(journalSwitch);
  await shown("sel-sum", /Выбрано 1: расходы \+ исходящие переводы 35\s*000 ₽/);
  await click(browser, "Снять выделение");
  await click(browser, "Сохранить вид");
  await fill(browser, "viewName", "Карта с оборотами");
  await click(browser, "Сохранить", '//*[@data-testid="views-transactions"]');
  await shown("views-transactions", /Карта с оборотами/);
  await fill(browser, "search", "Такой записи нет");
  await count(0);
  await flows("0", "0", "0");
  await fill(browser, "search", "");
  await press(journalSwitch);
  await count(4);
  await flows("3 200", "0", "3 200");
  await click(browser, "Карта с оборотами", '//*[@data-testid="views-transactions"]');
  await journalMode(true);
  await count(4);
  await flows("8 200", "35 000", "−26 800");
  const filters = browser.$(id("filters-toggle"));
  if (await filters.getAttribute("aria-expanded") !== "true") await filters.click();
  await browser.$('[name="filterType"]').selectByAttribute("value", "withoutTransfers");
  await count(2);
  await flows("3 200", "0", "3 200");

  await openSection(browser, "Отчёты");
  await browser.$(id("report-expense") + " button").click();
  await journalMode(false);
  await count(4);
  await press(journalSwitch);
  await journalMode(true);
  await flows("0", "1 600", "−1 600");
  await count(4);
  await amount("txn-period-share", "300");
  await press(journalSwitch);
  await journalMode(false);
  await count(4);
  await amount("txn-period-share", "300");
  await press("back-to-report");
  await amount("report-expense", "1 600");

  await openSection(browser, "Главная");
  await homeMode(true);
  await press(homeSwitch);
  await homeMode(false);
  await shown("home-recent", /Первая карта → Вторая карта/);
  await amount("total-balance", "51 000");
  assert.deepEqual(await ledger(), before);

  // Правим уже импортированные банковские строки. Одна из сторон в иенах (целые единицы).
  const yen = await invoke("create_account", { input: { name: "Кошелёк в иенах", type: "cash", currencyCode: "JPY",
    openingBalance: 10000, openingDate: "2020-01-01", includeInTotal: true } });
  const path = join(dir, "synthetic-transfers.csv");
  const day = today.split("-").reverse().join(".");
  writeFileSync(path, [
    "Дата операции;Номер карты;Статус;Сумма операции;Валюта операции;Сумма платежа;Валюта платежа;Категория;Описание",
    day + " 12:00:00;*0001;OK;1200.55;RUB;1200.55;RUB;Переводы;Учебное зачисление",
    day + " 13:00:00;*0001;OK;-300;RUB;-300;RUB;Переводы;Учебное списание",
  ].join("\n"), "utf8");
  const preview = await invoke("import_preview", { path, accountId: a });
  assert.deepEqual([preview.valid, preview.errors, preview.duplicates], [2, 0, 0]);
  await invoke("import_csv", { path, accountId: a, fileDigest: preview.fileDigest, skipErrors: false });
  const imported = await ledger();
  const newIds = imported.ids.filter(id => !before.ids.includes(id));
  assert.equal(newIds.length, 2);
  const get = id => invoke("get_transaction", { id });
  const entries = await Promise.all(newIds.map(get));
  const incomingId = entries.find(t => t.type === "income").id;
  const outgoingId = entries.find(t => t.type === "expense").id;
  const value = name => browser.$('[role="dialog"] [name="' + name + '"]').getValue();
  const choose = (name, value) => browser.$('[role="dialog"] [name="' + name + '"]').selectByAttribute("value", value);
  const editTransfer = async label => {
    await fill(browser, "search", label);
    await count(1);
    await waitText(browser, id("txn-row"), new RegExp(label));
    await browser.$(id("txn-row") + " td.date").click();
    await browser.$('//*[@role="dialog"]//*[@role="tab" and normalize-space()="Перевод"]').click();
  };
  await browser.refresh();
  await openSection(browser, "Операции");
  await editTransfer("Учебное зачисление");
  assert.equal(await value("account"), "");
  assert.equal(await value("toAccount"), a);
  assert.equal(await value("toAmount"), "1200,55");
  await choose("account", yen);
  assert.equal(await value("amount"), "");
  await click(browser, "Сохранить", '//*[@role="dialog"]');
  await waitText(browser, '[role="dialog"] [role="alert"]', /Введите сумму списания/);
  assert.equal((await get(incomingId)).type, "income");
  await fill(browser, "amount", "2500");
  await save(browser);
  const incoming = await get(incomingId);
  assert.deepEqual([incoming.type, incoming.accountId, incoming.amount, incoming.toAccountId, incoming.toAmount],
    ["transfer", yen, 2500, a, 120055]);
  await editTransfer("Учебное списание");
  assert.equal(await value("account"), a);
  assert.equal(await value("toAccount"), "");
  await choose("toAccount", b);
  await save(browser);
  const outgoingTxn = await get(outgoingId);
  assert.deepEqual([outgoingTxn.type, outgoingTxn.accountId, outgoingTxn.amount, outgoingTxn.toAccountId, outgoingTxn.toAmount],
    ["transfer", a, 30000, b, 30000]);
  const corrected = await ledger();
  assert.deepEqual(corrected.ids, imported.ids);
  assert.deepEqual(corrected.balances, [[a, 2230000 + 120055 - 30000], [b, 2870000 + 30000], [yen, 7500]].sort());

  const selectTab = label => browser.$('//*[@role="dialog"]//*[@role="tab" and normalize-space()="' + label + '"]').click();
  for (const [label, direction, tab, kind, expectedAmount] of [
    ["Учебное зачисление", /Кошелёк в иенах → Первая карта/, "Доход", "income", "1200,55"],
    ["Учебное списание", /Первая карта → Вторая карта/, "Расход", "expense", "300"],
  ]) {
    await fill(browser, "search", label);
    await count(1);
    await shown("txn-row", direction);
    await browser.$(id("txn-row") + " td.date").click();
    await selectTab(tab);
    assert.equal(await value("account"), a);
    assert.equal(await value("amount"), expectedAmount);
    await selectTab("Перевод");
    assert.deepEqual([await value("account"), await value("toAccount")], kind === "income" ? [yen, a] : [a, b]);
    await selectTab(tab);
    await choose("category", category(kind));
    await save(browser);
  }
  assert.deepEqual(await ledger(), imported);
  assert.deepEqual([(await get(incomingId)).type, (await get(outgoingId)).type], ["income", "expense"]);
}

test("Свои переводы в итогах: записи видны, переводы людям учтены, обороты одной карты и сохранённый вид", async t => {
  const dir = mkdtempSync(join(tmpdir(), "kazna-without-transfers-"));
  const { browser } = await start(dir, { homeDefaults: true,
    env: { XDG_DATA_HOME: join(dir, "xdg-data"), WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview") } });
  t.after(() => stop(browser));
  await checkWithoutTransfers(browser, dir);
});
