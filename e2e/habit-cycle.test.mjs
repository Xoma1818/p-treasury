import assert from "node:assert/strict";
import { test } from "node:test";
import { click, openSection, waitContent, waitCount, waitText } from "./app.mjs";
import { capture, byTest, moneyBudget, press } from "./money-budget.mjs";

test("цель по магазину переживает паузу, а повтор сохраняет досрочный результат и все операции", async t => {
  const { day, today, ids, invoke, record, ledger, home } = await moneyBudget(t, { Карта: 500_000 });
  const categoryId = await invoke("create_category", { input: { name: "Чай навынос", kind: "expense", parentId: null } });
  for (const offset of [-28, -10, -1, 0]) {
    await record({ type: "expense", date: day(offset), accountId: ids.Карта, categoryId,
      payee: offset === -10 ? "NORD" : "Nord", amount: offset ? 30_000 : 35_000 });
  }
  await record({ type: "expense", accountId: ids.Карта, categoryId, payee: "Nord 2", amount: 10_000 });
  const before = await ledger();
  assert.equal(before.balances.Карта, 365_000);
  const scope = { kind: "payee", key: "Nord" };
  await invoke("create_habit_goal", { scope, start: today, target: 2, replaceId: null });
  const saved = () => invoke("habit_goal", { categoryId: null });
  const history = () => invoke("habit_goal_history");
  const original = await saved();
  assert.deepEqual([original.previous.total, original.current.total, original.remaining], [90_000, 35_000, 1]);
  const panel = byTest("habit-goal");
  const dialog = '//*[@role="dialog"]';
  const habits = async restart => {
    const browser = await home(restart);
    await openSection(browser, "Отчёты");
    await press(browser, byTest("more-tabs-toggle"));
    await click(browser, "Привычки", '//*[@role="menu"]');
    await waitContent(browser, panel, /Nord/);
    return browser;
  };
  let browser = await habits(false);
  await waitContent(browser, byTest("habit-goal-remaining"), /До лимита — 1 покупка/);
  await click(browser, "Поставить на паузу");
  await browser.$(".habit-pause-reason input").setValue("trip");
  await click(browser, "Поставить на паузу", dialog);
  await waitContent(browser, panel, /Цель на паузе/);
  await capture(browser,"habit");
  const paused = await saved();
  assert.deepEqual([paused.days, paused.current.count, paused.met, paused.pauses[0].reason], [0, 0, null, "trip"]);
  browser = await habits(true);
  await waitContent(browser, panel, /trip/);
  await click(browser, "Продолжить цель");
  await click(browser, "Продолжить цель", dialog);
  await waitContent(browser, panel, /День 1 из 28/);
  assert.deepEqual(await saved(), original);
  await click(browser, "Завершить раньше");
  await click(browser, "Завершить", dialog);
  await waitContent(browser, panel, /Цель завершена досрочно/);
  await click(browser, "Повторить цель");
  await waitText(browser, ".habit-goal-form", /3 покупки/);
  await click(browser, "Отмена", dialog);
  assert.deepEqual(await history(), []);
  assert.equal((await saved()).id, original.id);
  await click(browser, "Повторить цель");
  await waitText(browser, ".habit-goal-form", /3 покупки/);
  await press(browser, byTest("habit-goal-save"));
  await waitCount(browser, '[role="dialog"]', 0);
  await waitContent(browser, panel, /День 1 из 28/);
  const repeated = await saved();
  assert.notEqual(repeated.id, original.id);
  assert.deepEqual([repeated.scope, repeated.target, repeated.current.total], [scope, 2, 35_000]);
  const entries = await history();
  assert.equal(entries.length, 1);
  assert.deepEqual([entries[0].id, entries[0].state, entries[0].met, entries[0].current.total], [original.id, "stopped", null, 35_000]);
  await press(browser, byTest("habit-goal-history") + " > summary");
  await waitText(browser, ".habit-snapshot summary", /Цель завершена досрочно/);
  assert.deepEqual(await ledger(), before);
});
