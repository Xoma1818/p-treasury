import assert from "node:assert/strict";
import { test } from "node:test";
import { choose, click, fill, money, setDate, waitContent, waitCount, waitText } from "./app.mjs";
import { capture, byTest, localDate, moneyBudget, press } from "./money-budget.mjs";

test("дневной ориентир отличается от сегодняшнего лимита, дату покупки можно перенести без записи", async t => {
  const { day, ids, invoke, ledger, home } = await moneyBudget(t, { Карта: 100_000 });
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 3, preset: "overview" }) });
  for (const [title, offset, amount, txnType] of [
    ["Связь", 1, 90_000, "expense"], ["Подработка", 2, 200_000, "income"], ["Заработная плата", 3, 500_000, "income"],
  ]) {
    await invoke("create_reminder", { input: {
      title, startAt: day(offset) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
      amount, txnType, accountId: ids.Карта, categoryId: null, note: null,
    } });
  }
  const before = await ledger();
  const browser = await home();
  await waitText(browser, byTest("home-today"), money("100 ₽"));
  await waitText(browser, byTest("home-free-facts"), money("700 ₽"));
  await press(browser, byTest("home-purchase"));
  await fill(browser, "purchaseAmount", "700");
  await click(browser, "Проверить", '//*[@data-testid="purchase-form"]');
  await waitText(browser, byTest("purchase-verdict"), /не хватит/);
  await waitText(browser, byTest("purchase-earliest"), new RegExp(localDate(day(2))));
  await press(browser, byTest("purchase-earliest"));
  await waitText(browser, byTest("purchase-verdict"), /платежи хватит/);
  const date = browser.$('[name="purchaseDate"]');
  assert.equal(await date.getValue(), day(2));
  assert.equal(await date.getAttribute("max"), day(2));
  await capture(browser, "purchase-day");
  await browser.keys("Escape");
  await waitCount(browser, '[role="dialog"]', 0);
  assert.deepEqual(await ledger(), before);
});

test("карты, перевод и возможное списание сравниваются без записи в журнал", async t => {
  const { day, ids, invoke, record, ledger, home } = await moneyBudget(t, { Первая: 200_000, Вторая: 960_000 });
  const categories = await invoke("list_categories", { includeArchived: false });
  const categoryId = categories.find(c => c.kind === "expense").id;
  for (const offset of [-26, -19, -12, -5]) {
    await record({ type: "expense", date: day(offset), amount: 40_000, accountId: ids.Вторая, categoryId,
      toAccountId: null, toAmount: null, payee: "Кино", note: null });
  }
  const reminder = (title, offset, amount, txnType) => invoke("create_reminder", { input: {
    title, startAt: day(offset) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
    amount, txnType, accountId: ids.Первая, categoryId: null, note: null,
  } });
  await reminder("Заработная плата", 7, 5_000_000, "income");
  await reminder("Занятия", 1, 180_000, "expense");
  const browser = await home();
  const before = await ledger();
  assert.deepEqual(before.balances, { Первая: 200_000, Вторая: 800_000 });
  const undo = await invoke("undo_state");
  await press(browser, byTest("home-purchase"));
  const verdict = byTest("purchase-verdict");
  const result = byTest("purchase-result");
  const check = async amount => {
    await fill(browser, "purchaseAmount", amount);
    await click(browser, "Проверить", '//*[@data-testid="purchase-form"]');
  };
  const minima = async (a, b) => {
    await waitContent(browser, result, money("7 500 ₽"));
    const values = await browser.execute(s => Object.fromEntries([...document.querySelectorAll(s)].map(row => [
      row.querySelector("h4").firstChild.textContent.trim(),
      row.querySelector("dl div:nth-child(2) dd span").firstChild.textContent.replace(/\s/g, ""),
    ])), byTest("purchase-account"));
    assert.deepEqual(values, { Первая: a + "₽", Вторая: b + "₽" });
  };
  await choose(browser, "purchaseCard", "Первая");
  await check("700");
  const first = await waitText(browser, verdict, money("не хватит 500 ₽"));
  assert.ok(first.includes(localDate(day(1))) && first.includes("Первая"));
  await minima("−500", "8000");
  await capture(browser,"card");
  await press(browser, byTest("purchase-transfer"));
  await waitText(browser, verdict, /платежи хватит/);
  await minima("0", "7500");
  await click(browser, "Отменить примерку перевода");
  await waitText(browser, verdict, money("не хватит 500 ₽"));
  await press(browser, byTest("purchase-alternative"));
  await waitText(browser, verdict, /платежи хватит/);
  assert.equal(await browser.$(byTest("purchase-card")).getValue(), ids.Вторая);
  await minima("200", "7300");
  await check("7800");
  await waitText(browser, verdict, /платежи хватит/);
  await waitContent(browser, byTest("purchase-series"), /Кино/);
  await press(browser, byTest("purchase-series") + ' input[type="checkbox"]');
  const extra = await waitText(browser, verdict, money("не хватит 200 ₽"));
  assert.ok(extra.includes(localDate(day(2))) && extra.includes("Вторая"));
  await waitContent(browser, result, /С возможными/);
  await capture(browser,"expenses");
  await choose(browser, "purchaseCard", "Первая");
  await waitText(browser, verdict, /не хватит/);
  await setDate(browser, "purchaseDate", day(1));
  await choose(browser, "purchaseCard", "Вторая");
  await click(browser, "Проверить", '//*[@data-testid="purchase-form"]');
  await waitText(browser, verdict, money("не хватит 200 ₽"));
  assert.ok(await browser.$(byTest("purchase-series") + ' input[type="checkbox"]').isSelected());
  await browser.keys("Escape");
  await waitCount(browser, '[role="dialog"]', 0);
  assert.deepEqual(await ledger(), before);
  assert.deepEqual(await invoke("undo_state"), undo);
});
