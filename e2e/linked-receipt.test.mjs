import assert from "node:assert/strict";
import { test } from "node:test";
import { click, fill, money, openSection, save, selectValue, waitText } from "./app.mjs";
import { byTest, capture, moneyBudget, press } from "./money-budget.mjs";

test("Из выполненного напоминания открывается весь чек с двумя категориями и одним списанием", async t => {
  const { day, ids, invoke, ledger, home } = await moneyBudget(t, { Карта: 1_000_000 });
  const category = name => invoke("create_category", { input: { kind: "expense", name, parentId: null } });
  const lights = await category("Лампы");
  const tools = await category("Инструменты для дома");
  const title = "Ремонт мастерской";
  await invoke("create_reminder", { input: {
    title, startAt: day(1) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
    amount: 300_000, txnType: "expense", accountId: ids.Карта, categoryId: lights, note: "По квитанции",
  } });
  const browser = await home();
  await openSection(browser, "Календарь");
  await click(browser, "Напоминания");
  const row = `//*[@data-testid="rem-upcoming"]//*[@data-title="${title}"]`;
  await waitText(browser, row, money("3 000 ₽"));
  await click(browser, "Учесть платёж", row);
  await press(browser, byTest("start-receipt"));
  await selectValue(browser, await browser.$('[name="partCategory0"]'), lights);
  await fill(browser, "partAmount0", "1200");
  await selectValue(browser, await browser.$('[name="partCategory1"]'), tools);
  await fill(browser, "partAmount1", "1800");
  await waitText(browser, byTest("receipt-left"), /Распределено полностью/);
  await save(browser, "Записать расход");

  const trigger = `[data-testid="rem-done"] [data-title="${title}"] [data-testid="occ-open-transaction"]`;
  await browser.$(trigger).waitForDisplayed();
  const after = await ledger();
  assert.equal(after.balances.Карта, 700_000);
  assert.equal(after.items.length, 2);
  assert.ok(after.items[0].splitId && after.items[0].splitId === after.items[1].splitId);
  const done = (await invoke("reminders_overview")).done.filter(o => o.title === title);
  assert.equal(done.length, 1);
  assert.ok(after.items.some(item => item.id === done[0].transactionId));

  await press(browser, trigger);
  const detail = byTest("linked-transaction");
  const visible = await waitText(browser, detail, money("3 000 ₽"));
  assert.match(visible, /Сумма чека/);
  assert.equal(await browser.$(detail).getAttribute("data-transaction-id"), done[0].transactionId);
  const parts = await browser.$$(byTest("linked-receipt-part")).map(part => part.getText());
  assert.equal(parts.length, 2);
  assert.ok(parts.some(text => text.includes("Лампы") && money("1 200 ₽").test(text)));
  assert.ok(parts.some(text => text.includes("Инструменты для дома") && money("1 800 ₽").test(text)));
  await capture(browser, "linked-receipt");
  await browser.keys(["Control", "h"]);
  const hidden = await waitText(browser, detail, /•••/);
  assert.equal(hidden.match(/•••/g)?.length, 3);
  assert.doesNotMatch(hidden, /₽|По квитанции/);
  await browser.keys(["Control", "h"]);
  await waitText(browser, detail, money("3 000 ₽"));
  await browser.keys("Escape");
  await browser.waitUntil(() => browser.$(trigger).isFocused(), { timeout: 5000 });
  assert.deepEqual(await ledger(), after);
});
