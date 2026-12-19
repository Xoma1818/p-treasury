import { test } from "node:test";
import assert from "node:assert/strict";
import { money, openSection, waitCount, waitText } from "./app.mjs";
import { byTest, capture, localDate, moneyBudget, press } from "./money-budget.mjs";

test("скрытый долг остаётся в расчёте, а карточка показывает два следующих платежа", async t => {
  const { today, day, ids, invoke, ledger, record, home } = await moneyBudget(t, { Карта: 8_000_000 });
  const accountId = ids.Карта;
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 3, preset: "overview" }) });
  await invoke("create_debt", { input: {
    direction: "borrowed", counterparty: "Учебный долг", principal: 120_000, currencyCode: "RUB",
    rateBp: 0, repaymentType: "annuity", termMonths: 3, issueDate: day(-5), firstPaymentDate: day(4),
    maturityDate: null, accountId: null, note: null,
  } });
  const reminder = (title, offset, amount, txnType = "expense") => invoke("create_reminder", { input: {
    title, startAt: day(offset) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
    amount, txnType, accountId, categoryId: null, note: null,
  } });
  await reminder("Заработная плата", 10, 5_000_000, "income");
  await reminder("Вознаграждение", 3, 100_000, "income");
  await reminder("Интернет", 5, 60_000);
  await reminder("Курсы", 7, 300_000);
  for (const name of ["Поездка", "Ремонт"]) {
    const id = await invoke("create_goal", { input: {
      name, target: 1_000_000, currencyCode: "RUB", accountId, deadline: null, reserve: true,
    }, shareBp: null, funding: null });
    await invoke("goal_deposit", { id, date: today, amount: 200_000 });
  }
  const before = await ledger();
  const browser = await home();
  await waitText(browser, '.pulse-bill[data-kind="debt"]', /Учебный долг/);
  await waitText(browser, byTest("home-free"), money("73 000 ₽"));
  await invoke("set_setting", { key: "ui_modules", value: JSON.stringify(["debts"]) });
  await home();
  await waitText(browser, ".pulse-bills", /Интернет[\s\S]*Курсы/);
  await waitCount(browser, ".pulse-bill", 2);
  assert.equal(await browser.$('.pulse-bill[data-kind="debt"]').isExisting(), false);
  await waitText(browser, byTest("home-free"), money("73 000 ₽"));
  await press(browser, byTest("home-free"));
  for (const [kind, sum] of [["liquid", "80 000"], ["inflow", "+1 000"], ["payments", "−4 000"], ["reserve", "−4 000"]]) {
    await waitText(browser, byTest("explain-group") + '[data-kind="' + kind + '"]', money(sum + " ₽"));
  }
  await waitCount(browser, '[data-testid="explain-row"][data-kind="payment"]', 3);
  await waitCount(browser, '[data-testid="explain-row"][data-kind="reserve"]', 2);
  await waitText(browser, byTest("explain-total"), money("73 000 ₽"));
  await waitText(browser, byTest("explain-per-day"), money("7 300 ₽"));
  await capture(browser, "free-details");
  await browser.keys("Escape");
  assert.deepEqual(await ledger(), before);

  const categories = await invoke("list_categories", { includeArchived: false });
  const categoryId = categories.find(c => c.name === "Такси").id;
  await record({ type: "expense", accountId, categoryId, date: day(1), amount: 10_000, payee: "Такси" });
  await home();
  await waitText(browser, ".pulse-total", money("80 000 ₽"));
  await waitText(browser, byTest("home-account"), money("80 000 ₽"));
  assert.ok((await browser.$(".pulse-balance-date").getText()).includes(localDate(today)));
  await openSection(browser, "Счета");
  await waitText(browser, ".wallet-start", money("80 000 ₽"));
  assert.ok((await browser.$(".wallet-start").getText()).includes(localDate(today)));
  await waitText(browser, ".accounts-table caption", /с будущей датой/);
  await waitText(browser, ".accounts-table td.num", money("79 900 ₽"));
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 2, order: ["accounts", "tiles"] }) });
  await home();
  await waitText(browser, ".home-account-list", money("80 000 ₽"));
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 3, preset: "overview" }) });

  await record({ type: "expense", accountId, categoryId, date: today, amount: 12_345, payee: "Такси" });
  await home();
  await press(browser, '[data-testid="home-days"] button[aria-label="Тепловая карта"]');
  const cell = browser.$('[data-testid="heat-cell"][aria-current="date"]');
  await cell.waitForDisplayed();
  const checkHint = async text => {
    await browser.waitUntil(async () => text.test(await cell.getAttribute("title")));
    assert.equal(await cell.getAttribute("aria-label"), await cell.getAttribute("title"));
  };
  await checkHint(money("123,45 ₽"));
  await press(browser, byTest("hide-amounts"));
  await checkHint(/•••/);
  assert.doesNotMatch(await cell.getAttribute("title"), /123|₽/);
  await press(browser, byTest("hide-amounts"));
  await checkHint(money("123,45 ₽"));
});
