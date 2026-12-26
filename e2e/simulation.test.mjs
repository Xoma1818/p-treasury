import assert from "node:assert/strict";
import { test } from "node:test";
import { choose, fill, money, openSection, waitCount, waitText } from "./app.mjs";
import { byTest, capture, localDate, moneyBudget, press } from "./money-budget.mjs";

async function reminder(budget, title, offset, amount, txnType = "expense") {
  return budget.invoke("create_reminder", { input: {
    title, startAt: budget.day(offset) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
    amount, txnType, accountId: budget.ids.Основная, categoryId: null, note: null,
  } });
}

async function close(browser) {
  await browser.keys("Escape");
  await waitCount(browser, '[role="dialog"]', 0);
}

test("две покупки мешают аренде, корзина хранится только до закрытия приложения", async t => {
  const b = await moneyBudget(t, { Основная: 100_000 });
  await reminder(b, "Заработная плата", 4, 200_000, "income");
  await reminder(b, "Аренда", 1, 50_000);
  const original = await b.ledger();
  const browser = await b.home();
  await press(browser, byTest("home-purchase"));
  await fill(browser, "purchaseAmount", "300");
  await press(browser, byTest("basket-include"));
  await press(browser, byTest("basket-submit"));
  await waitText(browser, byTest("simulation-result"), /На известные платежи и резервы хватит/);
  await press(browser, byTest("basket-add"));
  const row = byTest("basket-row");
  await waitCount(browser, row, 2);
  const second = row + ':last-of-type';
  await browser.$(second + ' [name="basketAmount"]').addValue("300");
  await press(browser, byTest("basket-submit"));
  const risk = await waitText(browser, byTest("simulation-card-gap"), money("100 ₽"));
  assert.ok(risk.includes("Основная") && risk.includes(localDate(b.day(1))));
  const advice = await waitText(browser, byTest("basket-advice"), money("200 ₽"));
  assert.ok(advice.includes("Покупка 1") && advice.includes(localDate(b.day(1))));
  await capture(browser, "basket");
  await press(browser, second + ' input[type="checkbox"]');
  await press(browser, byTest("basket-submit"));
  await waitText(browser, byTest("simulation-result"), /На известные платежи и резервы хватит/);
  await close(browser);
  await press(browser, byTest("home-purchase"));
  await press(browser, byTest("basket-open"));
  await waitCount(browser, row, 2);
  assert.equal(await browser.$(second + ' input[type="checkbox"]').isSelected(), false);
  await press(browser, second + " button");
  await waitCount(browser, row, 1);
  await close(browser);
  assert.deepEqual(await b.ledger(), original);
  const restarted = await b.home(true);
  await press(restarted, byTest("home-purchase"));
  await press(restarted, byTest("basket-open"));
  await restarted.$(byTest("basket-add")).waitForDisplayed();
  await waitCount(restarted, row, 0);
  assert.deepEqual(await b.ledger(), original);
});

test("корзина учитывается один раз, произвольная задержка и новая зарплата меняют только сценарий", async t => {
  const b = await moneyBudget(t, { Основная: 50_000 });
  await reminder(b, "Заработная плата", 2, 100_000, "income");
  await reminder(b, "Аренда", 3, 40_000);
  const browser = await b.home();
  const original = await b.ledger();
  await press(browser, byTest("home-purchase"));
  await fill(browser, "purchaseAmount", "300");
  await press(browser, byTest("basket-include"));
  await press(browser, byTest("basket-add"));
  const second = byTest("basket-row") + ":last-of-type";
  await browser.$(second + ' [name="basketAmount"]').addValue("400");
  await press(browser, second + ' input[type="checkbox"]');
  await close(browser);
  await openSection(browser, "Взгляд вперёд");
  await press(browser, byTest("tab-daily"));
  await press(browser, byTest("daily-basket"));
  await waitCount(browser, byTest("daily-basket-items") + " li", 1);
  await press(browser, byTest("daily-delay"));
  await fill(browser, "dailyDelayDays", "3");
  await browser.$('[name="dailySalary"]').selectByIndex(1);
  await fill(browser, "dailySalaryAmount", "900");
  await press(browser, byTest("daily-submit"));
  const shortage = await waitText(browser, byTest("daily-delay-summary"), money("200 ₽"));
  assert.ok(shortage.includes(localDate(b.day(3))) && shortage.includes(localDate(b.day(5))));
  const main = await waitText(browser, byTest("daily-main-summary"), /резервы хватит/);
  assert.ok(main.includes(localDate(b.day(1))) && !main.includes(localDate(b.day(3))));
  assert.ok(!main.includes("нехватка") && !shortage.includes("Разовые траты"));
  await waitText(browser, byTest("daily-main-summary"), money("300 ₽"));
  await waitText(browser, byTest("daily-charge-total"), money("300 ₽"));
  await waitText(browser, byTest("simulation-tip"), money("−200 ₽"));
  const legend = await browser.execute(() => Array.from(
    document.querySelectorAll('[data-testid="simulation-tip"] span'), el => getComputedStyle(el).color));
  assert.equal(legend.length, 2);
  assert.equal(legend[0], legend[1]);
  await waitText(browser, byTest("simulation-days") + " tbody tr:nth-child(6) td:nth-child(3)", money("700 ₽"));
  await capture(browser, "daily-basket");
  const graph = await browser.$('[data-testid="simulation-chart"] [role="slider"]');
  await browser.$(byTest("daily-main-summary")).scrollIntoView({ block: "center" });
  await capture(browser, "pulse25-periods");
  await graph.scrollIntoView({ block: "center" });
  await browser.execute(target => target.focus(), graph);
  await browser.keys("Home");
  await waitText(browser, byTest("simulation-tip"), new RegExp(localDate(b.day(0)), "u"));
  await browser.keys("ArrowRight");
  await waitText(browser, byTest("simulation-tip"), new RegExp(localDate(b.day(1)), "u"));
  await browser.keys("End");
  assert.equal(await graph.getAttribute("aria-valuenow"), await graph.getAttribute("aria-valuemax"));
  await browser.keys("Home");
  for (let i = 0; i < 3; i++) await browser.keys("ArrowRight");
  await waitText(browser, byTest("simulation-tip"), money("−200 ₽"));
  await capture(browser, "pulse25-graph");
  await press(browser, byTest("daily-reset"));
  await waitCount(browser, byTest("simulation-chart"), 0);
  await press(browser, byTest("daily-basket"));
  await waitText(browser, byTest("daily-basket-items"), money("300 ₽"));
  assert.deepEqual(await b.ledger(), original);
});

test("пополнение карты из двух источников учитывает будущий платёж и не проводит переводов", async t => {
  const b = await moneyBudget(t, { Основная: 0, Первая: 100_000, Вторая: 60_000 });
  await reminder(b, "Заработная плата", 4, 200_000, "income");
  await reminder(b, "Аренда", 1, 150_000);
  await b.invoke("create_reminder", { input: {
    title: "Связь", startAt: b.day(2) + "T10:00", repeat: "once", amount: 10_000, txnType: "expense",
    accountId: b.ids.Первая,
  } });
  const browser = await b.home();
  const before = await b.ledger();
  await press(browser, byTest("home-accounts-forecast"));
  await press(browser, byTest("find-transfers"));
  const result = byTest("transfer-suggestion");
  await waitText(browser, result, /На платежи и резервы этой карты хватит/);
  await waitCount(browser, result + " li", 2);
  await waitText(browser, result, money("Первая → Основная · 900 ₽"));
  await waitText(browser, result, money("Вторая → Основная · 600 ₽"));
  await capture(browser, "transfer-suggestion");
  await close(browser);
  assert.deepEqual(await b.ledger(), before);
});

test("по дням зарплата приходит один раз через пять дней, сброс возвращает прежний прогноз", async t => {
  const b = await moneyBudget(t, { Основная: 50_000 });
  await reminder(b, "Заработная плата", 2, 100_000, "income");
  await reminder(b, "Аренда", 3, 60_000);
  const browser = await b.home();
  const before = await b.ledger();
  const schedule = await b.invoke("preview_purchase");
  await openSection(browser, "Взгляд вперёд");
  await press(browser, byTest("tab-daily"));
  await press(browser, byTest("daily-delay"));
  await press(browser, byTest("daily-cut"));
  await fill(browser, "dailyExtra", "50");
  await browser.$('[name="dailyPayment"]').selectByIndex(1);
  await fill(browser, "dailyRent", "650");
  await choose(browser, "dailyDeposit", "Дополнительный взнос");
  await fill(browser, "dailySaving", "50");
  await press(browser, byTest("daily-submit"));
  const risk = await waitText(browser, byTest("simulation-card-gap"), money("250 ₽"));
  assert.ok(risk.includes(localDate(b.day(3))));
  const after = offset => byTest("simulation-days") + ` tbody tr:nth-child(${offset + 1}) td:nth-child(3)`;
  await waitText(browser, after(2), money("400 ₽"));
  await waitText(browser, after(3), money("−250 ₽"));
  await waitText(browser, after(7), money("550 ₽"));
  await capture(browser, "daily-scenario");
  await press(browser, byTest("daily-reset"));
  await waitText(browser, after(2), money("1 500 ₽"));
  await waitText(browser, after(7), money("900 ₽"));
  await waitCount(browser, byTest("simulation-card-gap"), 0);
  assert.deepEqual(await b.ledger(), before);
  assert.deepEqual(await b.invoke("preview_purchase"), schedule);
});
