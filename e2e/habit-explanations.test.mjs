import assert from "node:assert/strict";
import { test } from "node:test";
import { click, money, openSection, waitContent, waitCount } from "./app.mjs";
import { byTest, capture, moneyBudget, press } from "./money-budget.mjs";

test("Привычки раскрывают точные операции обоих периодов, прогноз и повтор без записи при отмене", async t => {
  const { today, day, ids, invoke, record, ledger, home } = await moneyBudget(t, { Карта: 500_000 });
  const category = (name, parentId = null) => invoke("create_category", { input: { name, kind: "expense", parentId } });
  const food = await category("Учебные покупки");
  const cafe = await category("Учебное кафе", food);
  const series = await category("Учебная подписка");
  const previous = day(-Number(today.slice(-2))).slice(0, 7) + "-01";
  const buy = (date, amount, categoryId = cafe) => record({
    date, type: "expense", accountId: ids.Карта, amount, categoryId, payee: categoryId === series ? "Учебная музыка" : "Буфет",
  });
  const old = [await buy(previous, 10_000), await buy(previous, 10_000)];
  const current = [await buy(today, 20_000), await buy(today, 20_000), await buy(today, 20_000)];
  current.push(await invoke("create_refund", { input: { of: current[0], date: today, amount: 1_000, inPurchaseMonth: true } }));
  const repeats = [];
  for (const offset of [-22, -15, -8, -1]) repeats.push(await buy(day(offset), 1_000, series));
  const before = await ledger();
  const browser = await home();
  await openSection(browser, "Отчёты");
  await press(browser, byTest("more-tabs-toggle"));
  await click(browser, "Привычки", '//*[@role="menu"]');
  await waitContent(browser, byTest("habit-change"), money("390 ₽"));
  await waitContent(browser, byTest("habit-change"), /Больше покупок/);
  await waitContent(browser, byTest("habit-change"), /Выше средний чек/);
  await waitContent(browser, byTest("habit-change"), /Больше возвратов/);
  await waitCount(browser, byTest("habit-repeat-missing"), 1);
  await capture(browser, "habit-explanations");
  for (const [source, expected] of [["habit-previous", old], ["habit-current", current], ["habit-series-" + repeats.at(-1), repeats]]) {
    const trigger = '[data-report-source="' + source + '"]';
    await press(browser, trigger);
    await waitCount(browser, byTest("txn-row"), expected.length);
    const actual = await browser.execute(() => Array.from(document.querySelectorAll('[data-testid="txn-row"]'), row => row.dataset.txnId));
    assert.deepEqual(actual.sort(), [...expected].sort());
    await press(browser, byTest("back-to-report"));
    await browser.waitUntil(() => browser.execute(s => document.activeElement?.matches(s), trigger), { timeout: 5000 });
  }
  await click(browser, "Проверить прогноз", '//*[@data-testid="habit-pace"]');
  await waitCount(browser, byTest("pace-projection"), 1);
  await browser.keys("Escape");
  await waitCount(browser, '[role="dialog"]', 0);
  await click(browser, "Запланировать повтор", '//*[@data-testid="habit-repeat-missing"]');
  await waitCount(browser, byTest("repeat-plan-form"), 1);
  assert.equal(await browser.$(byTest("repeat-plan-form") + ' [name="repeat"]').getValue(), "weekly");
  await browser.keys("Escape");
  await waitCount(browser, '[role="dialog"]', 0);
  await waitCount(browser, byTest("habit-repeat-missing"), 1);
  assert.deepEqual(await ledger(), before);
});
