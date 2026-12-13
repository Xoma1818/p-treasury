import assert from "node:assert/strict";
import { test } from "node:test";
import { click, fill, money, openSection, waitContent, waitCount, waitText } from "./app.mjs";
import { byTest, localDate, moneyBudget, press } from "./money-budget.mjs";

test("изменение остатка с Главной и итогов месяца сохраняет период, счета, причину, фокус и заметку", async t => {
  const { ids, invoke, record, ledger, today, home } = await moneyBudget(t, { Основная: 425_000, Запасная: 0 });
  const categoryId = await invoke("create_category", { input: { name: "Учебная покупка", kind: "expense", parentId: null } });
  const expense = { type: "expense", accountId: ids.Основная, categoryId };
  const purchase = await record({ ...expense, amount: 125_000, payee: "Книги" });
  const transfer = await record({ type: "transfer", accountId: ids.Основная, toAccountId: ids.Запасная,
    amount: 100_000, toAmount: 100_000 });
  for (const id of [purchase, transfer]) await invoke("set_bank_operation_included", { id, accountId: null, included: true });
  const before = await ledger();
  assert.deepEqual(before.balances, { Основная: 200_000, Запасная: 100_000 });
  const browser = await home();
  const hit = name => press(browser, byTest(name));
  const closeChange = async () => {
    await browser.keys("Escape");
    await waitCount(browser, byTest("balance-change"), 0);
  };
  const totals = async (net, actual) => {
    const exact = amount => new RegExp("^" + money(amount + " ₽").source + "$");
    await waitContent(browser, byTest("change-net"), exact(net));
    await waitContent(browser, byTest("change-actual"), exact(actual));
  };
  const scope = () => browser.execute(() => [
    document.querySelector('[name="changeFrom"]').value, document.querySelector('[name="changeTo"]').value,
    Array.from(document.querySelectorAll('.change-scope [aria-pressed="true"]'), b => b.textContent).sort(),
  ]);
  const drill = async (reason, expected) => {
    const source = `[data-change-source="${reason}"]`;
    const prior = await scope();
    await press(browser, source);
    await waitCount(browser, byTest("txn-row"), 1);
    const row = await waitText(browser, byTest("txn-row"), expected);
    await hit("back-to-balance");
    await waitCount(browser, source, 1);
    await browser.waitUntil(() => browser.execute(s => document.activeElement?.matches(s), source), { timeout: 5000 });
    assert.deepEqual(await scope(), prior);
    return row;
  };
  await hit("home-balance-change");
  await totals("−1 250", "−1 250");
  const period = await invoke("month_of", { date: today });
  assert.equal((await scope())[0], period.start);
  assert.deepEqual((await scope())[2], ["Запасная · RUB", "Основная · RUB"]);
  await click(browser, "Запасная · RUB");
  await totals("−1 250", "−2 250");
  await click(browser, "Основная · RUB");
  await waitText(browser, byTest("balance-change"), /Выберите хотя бы один счёт/);
  await waitCount(browser, byTest("change-actual"), 0);
  await click(browser, "Основная · RUB");
  await totals("−1 250", "−2 250");
  await hit("change-group");
  await drill("transferOut", money("1 000 ₽"));
  await totals("−1 250", "−2 250");
  await closeChange();

  await hit("home-bank-mode");
  await waitCount(browser, byTest("home-bank-account"), 1);
  await browser.$(byTest("home-bank-account")).selectByAttribute("value", ids.Основная);
  for (const [without, expected] of [[false, "−2 250"], [true, "−1 250"]]) {
    const toggle = byTest("home-bank-without-transfers");
    if (await browser.$(toggle).getAttribute("aria-checked") !== String(without)) await press(browser, toggle);
    await waitCount(browser, toggle + `[aria-checked="${without}"]`, 1);
    await hit("home-balance-change");
    await totals("−1 250", "−2 250");
    const comparison = byTest("change-comparison") + " button";
    await waitContent(browser, comparison, without ? /Как в банке · без переводов/ : /Как в банке · с переводами/);
    await waitContent(browser, comparison, money(expected + " ₽"));
    await closeChange();
  }
  assert.deepEqual(await ledger(), before);

  // В прошлый месяц попадает вторая половина покупки из позапрошлого месяца.
  const [year, month] = period.start.split("-").map(Number);
  const original = new Date(Date.UTC(year, month - 2, 0)).toISOString().slice(0, 10);
  const id = await record({ ...expense, amount: 30_000, date: original, payee: "Проездной" });
  await invoke("set_transaction_spread", { id, months: 2 });
  const withSpread = await ledger();
  await home();
  await openSection(browser, "Бюджет");
  await press(browser, '.budget-toolbar [aria-label="Предыдущий месяц"]');
  await waitCount(browser, ".budget-toolbar .month-switch button.link", 1);
  await hit("month-review-open");
  await fill(browser, "reviewNote", "Черновик");
  await hit("review-balance-change");
  await totals("−150", "0");
  await press(browser, '//button[@data-testid="change-group" and contains(., "Расходы на несколько месяцев")]');
  const row = await drill("spread", /Проездной/);
  assert.ok(row.includes(localDate(original)));
  assert.match(row, money("300 ₽"));
  await totals("−150", "0");
  await closeChange();
  assert.equal(await browser.$('[name="reviewNote"]').getValue(), "Черновик");
  await browser.keys("Escape");
  await waitCount(browser, '[role="dialog"]', 0);
  assert.deepEqual(await ledger(), withSpread);
});
