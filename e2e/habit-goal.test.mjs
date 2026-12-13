import assert from "node:assert/strict";
import { test } from "node:test";
import { click, money, openSection, waitContent, waitCount, waitText } from "./app.mjs";
import { byTest, moneyBudget, press } from "./money-budget.mjs";

test("цель на 28 дней переживает перезапуск, неполная история и раннее завершение не дают успеха", async t => {
  const { day, ids, invoke, record, ledger, home } = await moneyBudget(t, { Карта: 500_000 });
  const categoryId = await invoke("create_category", { input: { name: "Кофе с собой", kind: "expense", parentId: null } });
  // Первого дня истории нет. Вчерашний чек ещё относится к базе сравнения, сегодняшний — уже к цели.
  for (const offset of [-27, -25, -22, -18, -13, -10, -6, -1, 0]) {
    await record({ type: "expense", date: day(offset), accountId: ids.Карта, categoryId,
      payee: "Кофейня", amount: offset ? 30_000 : 35_000 });
  }
  const before = await ledger();
  const saved = () => invoke("habit_goal", { categoryId: null });
  const panel = byTest("habit-goal");
  const input = 'input[aria-label="Целевое число покупок"]';
  const dialog = '//*[@role="dialog"]';
  let browser = await home();
  const habits = async () => {
    await openSection(browser, "Отчёты");
    await press(browser, byTest("more-tabs-toggle"));
    await click(browser, "Привычки", '//*[@role="menu"]');
    await waitCount(browser, byTest("report-habits"), 1);
  };
  await habits();
  await press(browser, byTest("habit-goal-open"));
  await waitText(browser, ".habit-goal-form", /8 покупок/);
  await browser.$(input).setValue("8");
  await waitText(browser, ".habit-goal-form", /от 0 до 7/);
  assert.equal(await browser.$(byTest("habit-goal-save")).isEnabled(), false);
  await click(browser, "Отмена", dialog);
  await waitCount(browser, input, 0);
  assert.equal(await saved(), null);

  await press(browser, byTest("habit-goal-open"));
  await waitCount(browser, input, 1);
  assert.equal(await browser.$(input).getValue(), "6");
  await press(browser, byTest("habit-goal-save"));
  await waitCount(browser, input, 0);
  await waitContent(browser, panel, /День 1 из 28/);
  await waitContent(browser, panel, /История может быть неполной/);
  await waitContent(browser, panel, money("600 ₽"));
  const goal = await saved();
  assert.deepEqual([goal.state, goal.target, goal.prevFrom, goal.prevTo, goal.from, goal.to, goal.met],
    ["active", 6, day(-28), day(-1), day(0), day(27), null]);
  assert.deepEqual([goal.previous.count, goal.previous.total, goal.current.count, goal.current.total, goal.expectedSaving],
    [8, 240_000, 1, 35_000, 60_000]);
  for (const [period, count] of [["previous", 8], ["current", 1]]) {
    await press(browser, `[data-report-source="habit-goal-${period}"]`);
    await waitCount(browser, byTest("txn-row"), count);
    await press(browser, byTest("back-to-report"));
    await waitContent(browser, panel, /День 1 из 28/);
  }
  await click(browser, "Завершить раньше");
  await click(browser, "Назад", dialog);
  assert.deepEqual(await saved(), goal);

  browser = await home(true);
  await habits();
  await waitContent(browser, panel, /День 1 из 28/);
  assert.deepEqual(await saved(), goal);
  await click(browser, "Завершить раньше");
  await click(browser, "Завершить", dialog);
  await waitContent(browser, panel, /Цель завершена досрочно/);
  await waitContent(browser, panel, /результат не засчитываем/);
  const stopped = await saved();
  assert.deepEqual([stopped.id, stopped.state, stopped.met, stopped.expenseChange], [goal.id, "stopped", null, null]);
  await click(browser, "Убрать цель");
  await click(browser, "Убрать цель", dialog);
  await waitCount(browser, byTest("habit-goal-open"), 1);
  assert.equal(await saved(), null);
  assert.deepEqual(await ledger(), before);
});
