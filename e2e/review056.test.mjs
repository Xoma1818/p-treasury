import assert from "node:assert/strict";
import { test } from "node:test";
import { choose, click, fill, money, openSection, save, setDate, waitContent, waitCount, waitText } from "./app.mjs";
import { capture, byTest, localDate, moneyBudget, press } from "./money-budget.mjs";

const exact = amount => new RegExp("^" + money(amount + " ₽").source + "$");
const dialog = '//*[@role="dialog"]';
const row = id => byTest("txn-row") + `[data-txn-id="${id}"]`;

test("Закрытый месяц: отмена и подтверждение правки сверенной операции, сравнение по выбранной карте", async t => {
  const { today, day, ids, record, invoke, ledger, home } = await moneyBudget(t, { Карта: 500_000, Резерв: 100_000 });
  const date = day(-Number(today.slice(-2))); // Последний день прошлого месяца.
  const review = () => invoke("month_review", { month: date.slice(0, 7), accountIds: null });
  const categoryId = await invoke("create_category", { input: { name: "Учебные расходы", kind: "expense", parentId: null } });
  const expense = { type: "expense", date, categoryId };
  const id = await record({ ...expense, accountId: ids.Карта, payee: "Книжная лавка", amount: 120_000 });
  const other = await record({ ...expense, accountId: ids.Резерв, payee: "Кафе", amount: 10_000 });
  await invoke("set_bank_operation_included", { id, accountId: null, included: true });
  const before = await ledger();
  assert.deepEqual(before.balances, { Карта: 380_000, Резерв: 90_000 });
  assert.equal(before.items.length, 2);
  assert.equal((await review()).expense, 130_000);

  const browser = await home();
  const card = '//*[@data-testid="account-row" and @data-name="Карта"]';
  await openSection(browser, "Счета");
  await click(browser, "Сверить", card);
  await setDate(browser, "date", date);
  await fill(browser, "actualBalance", "3800");
  await waitText(browser, byTest("reconcile-difference"), /Остатки совпадают/);
  await save(browser, "Завершить сверку");
  await waitText(browser, byTest("account-reconciled"), money("Сверено на " + localDate(date)));

  const openMonth = async () => {
    await openSection(browser, "Бюджет");
    await press(browser, '.budget-toolbar [aria-label="Предыдущий месяц"]');
    await waitCount(browser, ".budget-toolbar .month-switch button.link", 1);
    await press(browser, byTest("month-review-open"));
  };
  const snapshot = byTest("month-snapshot");
  await openMonth();
  await waitContent(browser, byTest("review-expense"), exact("1 300"));
  await press(browser, snapshot + " summary");
  await click(browser, "Резерв · RUB", dialog);
  await waitContent(browser, byTest("month-report-expense") + " td.num", exact("1 200"));
  await press(browser, byTest("review-close"));
  await waitContent(browser, snapshot, /Вклад операций в итоги не изменился/);
  const closed = await review();
  assert.deepEqual(closed.comparison.before.accountIds, [ids.Карта]);
  assert.deepEqual(await ledger(), before);
  await click(browser, "Закрыть", dialog);

  await openSection(browser, "Операции");
  await click(browser, "Прошлый");
  await waitCount(browser, byTest("txn-row"), 2);
  await press(browser, row(id) + " td.date");
  await fill(browser, "amount", "1500");
  const ask = async () => {
    await click(browser, "Сохранить", dialog);
    await waitCount(browser, byTest("confirm-reconciled"), 1);
    const warning = await waitText(browser, '[role="dialog"][aria-label="Изменить данные после сверки?"]',
      /Записей в сверенном периоде — 1/);
    assert.ok(warning.includes(localDate(date)));
  };
  await ask();
  await capture(browser,"confirmation");
  await click(browser, "Отменить правку");
  await waitContent(browser, '[role="dialog"] [role="alert"]', /Правка отменена/);
  assert.equal(await browser.$('[role="dialog"] [name="amount"]').getValue(), "1500");
  assert.deepEqual(await ledger(), before);
  assert.deepEqual(await review(), closed);
  assert.equal((await invoke("list_reconciliations"))[0].stale, false);

  await ask();
  await press(browser, byTest("confirm-reconciled"));
  await waitCount(browser, '[role="dialog"]', 0);
  const after = await ledger();
  assert.deepEqual(after.balances, { Карта: 350_000, Резерв: 90_000 });
  assert.deepEqual(after.items.map(x => x.id).sort(), [id, other].sort());
  assert.equal(after.items.find(x => x.id === id).amount, 150_000);
  await openSection(browser, "Счета");
  await waitText(browser, byTest("account-reconciled"), money("Повторить сверку на " + localDate(date)));
  await openMonth();
  await waitContent(browser, byTest("review-expense"), exact("1 600"));
  await waitContent(browser, byTest("month-source"), /Изменилась сумма операции/);
  await waitCount(browser, byTest("month-source"), 1);
  for (const mode of ["report", "bank"]) {
    const cells = byTest("month-" + mode + "-expense") + " td";
    await waitContent(browser, cells + ":nth-child(2)", exact("1 200"));
    await waitContent(browser, cells + ":nth-child(3)", exact("1 500"));
    await waitContent(browser, cells + ":nth-child(4)", exact("+300"));
  }
  await capture(browser,"month");
  assert.deepEqual((await review()).comparison.before, closed.comparison.before);
  await click(browser, "Открыть операцию", dialog);
  await waitCount(browser, byTest("txn-row"), 1);
  await waitText(browser, row(id), /Книжная лавка/);
  assert.deepEqual(await ledger(), after);
});

test("Подписка: пауза, возврат, отмена и проверка только нового списания в тот же день", async t => {
  const { today, day, ids, invoke, record, ledger, home } = await moneyBudget(t, { Карта: 500_000 });
  const categoryId = await invoke("create_category", { input: { name: "Киноклуб", kind: "expense", parentId: null } });
  const payee = "Киносеанс";
  const dates = [-60, -30, 0].map(day);
  for (const date of dates) {
    await record({ type: "expense", date, accountId: ids.Карта, categoryId, payee, amount: 40_000 });
  }
  const month = today.slice(0, 7);
  const expense = async () => (await invoke("month_review", { month, accountIds: null })).expense;
  const initialExpense = dates.filter(d => d.startsWith(month)).length * 40_000;
  const before = await ledger();
  assert.equal(before.balances.Карта, 380_000);
  assert.equal(before.items.length, 3);
  assert.equal(await expense(), initialExpense);
  const browser = await home();
  const subscriptions = async () => {
    await openSection(browser, "Отчёты");
    await click(browser, "Подписки");
    await waitCount(browser, byTest("subs"), 1);
  };
  const year = amount => waitContent(browser, byTest("subs-year"), exact(amount));
  const watch = byTest("subs") + " .sub-watch";
  await subscriptions();
  await year("4 800");
  await click(browser, "Пауза");
  await waitText(browser, watch, /На паузе/);
  await year("0");
  await click(browser, "Снять отметку");
  await year("4 800");
  await click(browser, "Отменил у сервиса");
  await waitText(browser, watch, /Отменена/);
  await year("0");
  await waitCount(browser, watch + " [data-report-source]", 0);
  assert.deepEqual(await ledger(), before);
  assert.equal(await expense(), initialExpense);

  await openSection(browser, "Главная");
  await click(browser, "+ Расход");
  await fill(browser, "amount", "450");
  await choose(browser, "category", "Киноклуб");
  await fill(browser, "payee", payee);
  await save(browser);
  const after = await ledger();
  assert.equal(after.balances.Карта, 335_000);
  assert.equal(after.items.length, 4);
  assert.equal(await expense(), initialExpense + 45_000);
  const added = after.items.find(item => !before.items.some(old => old.id === item.id));
  assert.equal(added.amount, 45_000);
  await subscriptions();
  await waitText(browser, watch, /Проверить новые списания у получателя \(1\)/);
  await capture(browser,"subscription");
  await press(browser, watch + " [data-report-source]");
  await waitCount(browser, byTest("txn-row"), 1);
  await waitText(browser, row(added.id), money("450 ₽"));
  await press(browser, byTest("back-to-report"));
  await click(browser, "Проверил до сегодня");
  await waitCount(browser, watch + " [data-report-source]", 0);
  await home();
  await subscriptions();
  await waitText(browser, watch, /Отменена/);
  await waitCount(browser, watch + " [data-report-source]", 0);
  await year("0");
  assert.deepEqual(await ledger(), after);
  assert.equal(await expense(), initialExpense + 45_000);
});
