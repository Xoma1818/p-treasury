import assert from "node:assert/strict";
import { test } from "node:test";
import { money, onboard, openSection, start, stop, waitText } from "./app.mjs";

test("Перевод, покупка и возврат: исключение в журнале и категории сохраняет остатки карт", async t => {
  const { browser } = await start(undefined, { homeDefaults: true });
  t.after(() => stop(browser));
  const invoke = async (cmd, args = {}) => {
    const reply = await browser.executeAsync((name, input, done) => {
      window.__TAURI_INTERNALS__.invoke(name, input).then(value => done({ value }), e => done({ error: String(e) }));
    }, cmd, args);
    assert.equal(reply.error, undefined, cmd + ": " + reply.error);
    return reply.value;
  };
  await onboard(browser, [{ name: "Первая карта", balance: "50000" }, { name: "Вторая карта", balance: "0" }]);
  const accounts = () => invoke("list_accounts", { includeArchived: false });
  const cards = await accounts();
  const firstCard = cards.find(a => a.name === "Первая карта").id;
  const secondCard = cards.find(a => a.name === "Вторая карта").id;
  const date = (await invoke("app_info")).today;
  const { month } = await invoke("month_of", { date });
  const categories = (await invoke("list_categories", { includeArchived: false })).filter(c => c.kind === "expense" && !c.parentId);
  const [food, transport] = categories;
  const create = input => invoke("create_transaction", { input: { date, accountId: secondCard, ...input }, eventId: null });
  await create({ type: "transfer", accountId: firstCard, toAccountId: secondCard, amount: 3500000, toAmount: 3500000 });
  const purchase = await create({ type: "expense", amount: 62000, categoryId: food.id, payee: "Учебный обед" });
  await create({ type: "expense", amount: 17000, categoryId: transport.id, payee: "Учебный билет" });
  await invoke("create_refund", { input: { of: purchase, date, amount: 2000, inPurchaseMonth: false } });

  async function checkTotals(expense) {
    const [journal, summary, budget, balances] = await Promise.all([
      invoke("sum_filtered", { filter: {} }), invoke("period_summary", { from: date, to: date }),
      invoke("get_budget", { month }), accounts(),
    ]);
    assert.deepEqual([journal.count, journal.income, journal.expense, summary.expense, budget.actualExpense], [4, 0, expense, expense, expense]);
    assert.equal(balances.find(a => a.id === firstCard).balance, 1500000);
    assert.equal(balances.find(a => a.id === secondCard).balance, 3423000);
  }
  const apply = async () => {
    await browser.$('[data-testid="spending-rule-apply"]').click();
    await browser.$('[role="dialog"]').waitForExist({ reverse: true });
  };
  const purchaseRule = () => browser.$('//*[@data-testid="txn-row" and contains(., "Учебный обед")]//button[@aria-label="Учёт траты"]');
  const sum = '[data-testid="sel-sum"]';
  const openJournal = async () => {
    await openSection(browser, "Операции");
    await browser.$("button=Всё время").click();
  };
  await checkTotals(77000);
  await browser.refresh();
  await openJournal();
  await purchaseRule().click();
  await apply();
  await waitText(browser, sum, money("расходы 170 ₽"));
  await checkTotals(17000);
  await openSection(browser, "Главная");
  await waitText(browser, '[data-testid="explain-expense"]', money("170 ₽"));
  await openSection(browser, "Отчёты");
  await waitText(browser, '[data-testid="report-expense"]', money("170 ₽"));
  await openJournal();
  await purchaseRule().click();
  await apply();
  await waitText(browser, sum, money("расходы 770 ₽"));

  await openSection(browser, "Категории");
  const categoryRule = () => browser.$(`[data-testid="category-item"][data-name="${food.name}"]`).$("button=Учёт расходов");
  await categoryRule().click();
  await apply();
  await browser.refresh();
  await checkTotals(17000);
  await openJournal();
  const filters = browser.$('[data-testid="filters-toggle"]');
  if (await filters.getAttribute("aria-expanded") !== "true") await filters.click();
  await browser.$('[name="filterType"]').selectByAttribute("value", "withoutTransfers");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 3 из 3/);
  await waitText(browser, '[data-testid="txn-flow-expense"]', money("170 ₽"));
  await openSection(browser, "Категории");
  await categoryRule().click();
  await apply();
  await checkTotals(77000);
});
