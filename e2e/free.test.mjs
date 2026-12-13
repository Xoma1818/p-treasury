// 0.27 «Свободно до дохода и резервы»: строка «Свободно до …» на плитке
// баланса и её разбор, резерв внутри счёта в целях и на экране «Счета».
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { start, stop, openSection, onboard, click, fill, choose, save, waitText, waitCount, money, showAllHomeCards } from "./app.mjs";

let browser;
const invoke = async (command, args = {}) => {
  const result = await browser.executeAsync((cmd, input, done) => {
    window.__TAURI_INTERNALS__.invoke(cmd, input).then((value) => done({ value }), (error) => done({ error: String(error) }));
  }, command, args);
  assert.equal(result.error, undefined, `${command}: ${result.error}`);
  return result.value;
};
const day = (n) => {
  const d = new Date();
  d.setDate(d.getDate() + n);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};

let card, salary;
before(async () => {
  ({ browser } = await start());
  // Первая строка мастера по умолчанию — наличные, независимо от названия.
  await onboard(browser, [{ name: "Карта", type: "Карта", balance: "80000" }]);
  card = (await invoke("list_accounts", { includeArchived: false })).find((a) => a.name === "Карта").id;
  const reminder = (title, date, amount, txnType) =>
    invoke("create_reminder", {
      input: { title, startAt: `${date}T10:00`, repeat: "once", dayOfMonth: null, endDate: null, amount, txnType, accountId: card, categoryId: null, note: null },
    });
  salary = await reminder("Заработная плата", day(10), 10_000_000, "income");
  await reminder("Аренда", day(3), 3_000_000, "expense");
});
after(async () => {
  await stop(browser);
});

test("резерв внутри счёта: отложить и увидеть на «Счетах»", async () => {
  await openSection(browser, "Главная");
  await showAllHomeCards(browser);
  await click(browser, "+ Цель");
  await fill(browser, "goalName", "Отпуск");
  await fill(browser, "goalTarget", "50000");
  await choose(browser, "goalAccount", "Карта (₽)");
  await (await browser.$('[data-testid="goal-reserve-toggle"] input')).click();
  await save(browser);
  const goal = '[data-testid="goal"][data-name="Отпуск"]';
  await waitText(browser, `${goal} [data-testid="goal-reserve"]`, /Резерв на счёте «Карта»/);
  await (await browser.$(`${goal} [data-testid="goal-deposit"]`)).click();
  await fill(browser, "amount", "20000");
  await save(browser);
  await waitText(browser, goal, /40 %[\s\S]*20 000 ₽[\s\S]*из 50 000 ₽/);

  await openSection(browser, "Счета");
  await waitText(browser, '[data-testid="account-reserved"]', money("в резервах 20 000 ₽, свободно 60 000 ₽"));
});

test("«Свободно до зарплаты» учитывает платежи и резервы по дням", async () => {
  await openSection(browser, "Главная");
  // 80 000 − аренда 30 000 − резерв 20 000 = 30 000 на 10 дней.
  await waitText(browser, '[data-testid="explain-balance"]', money("80 000 ₽"));
  const label = await waitText(browser, '[data-testid="home-free"]', money("30 000 ₽"));
  assert.match(label, /Как посчитано/);
  assert.ok(label.includes(`Свободно до зарплаты ${day(10).split("-").reverse().join(".")}`));
  assert.doesNotMatch(label, money("3 000 ₽"));
  const facts = await waitText(browser, '[data-testid="home-free-facts"]', money("3 000 ₽"));
  for (const value of ["80 000 ₽", "−30 000 ₽", "−20 000 ₽"]) assert.match(facts, money(value));
  await (await browser.$('[data-testid="home-free"]')).click();
  await waitCount(browser, '[data-testid="explain-row"][data-kind="payment"]', 1);
  await waitText(browser, '[data-testid="explain-row"][data-kind="payment"]', /Аренда/);
  await waitText(browser, '[data-testid="explain-row"][data-kind="reserve"]', /Резерв «Отпуск»/);
  await waitText(browser, '[data-testid="explain-total"]', money("30 000 ₽"));
  await waitText(browser, '[data-testid="explain-period"]', /10 дн\./);
  await waitText(browser, '[data-testid="explain-per-day"]', money("3 000 ₽"));
  await browser.keys(["Control", "h"]);
  await waitText(browser, '[data-testid="explain-total"]', /•••/);
  assert.doesNotMatch(await browser.$('[data-testid="explain"]').getText(), /₽/);
  await browser.keys("Escape");
  await waitText(browser, '[data-testid="home-free"]', /•••/);
  assert.doesNotMatch(await browser.$('[data-testid="home-free-facts"]').getText(), /₽/);
  const hiddenLabel = await browser.$('[data-testid="home-free"]').getComputedLabel();
  assert.match(hiddenLabel, /Как посчитано/);
  assert.doesNotMatch(hiddenLabel, /30[\s\u00a0]*000|₽/);
  await browser.keys(["Control", "h"]);
  await waitText(browser, '[data-testid="home-free"]', money("30 000 ₽"));
});

test("покупка меняет только прогноз, без записи в журнал, цели или сценарии", async () => {
  const snapshot = async () => ({
    accounts: await invoke("list_accounts", { includeArchived: true }),
    transactions: await invoke("list_transactions", { filter: {} }),
    reserves: await invoke("account_reserves"),
    undo: await invoke("undo_state"),
    scenarios: await invoke("list_scenarios"),
    free: await invoke("preview_purchase", { amount: null, baseCurrency: null }),
  });
  const before = await snapshot();
  await click(browser, "Хватит на покупку?");
  const paymentCard = browser.$('[data-testid="purchase-card"]');
  await paymentCard.waitForDisplayed();
  assert.equal(await paymentCard.getValue(), card);
  const form = '//*[@data-testid="purchase-form"]';
  const result = '[data-testid="purchase-result"]';
  await fill(browser, "purchaseAmount", "0");
  await click(browser, "Проверить", form);
  await waitText(browser, '[data-testid="purchase-form"] [role="alert"]', /больше нуля/);
  await waitCount(browser, result, 0);
  await fill(browser, "purchaseAmount", "10000");
  await browser.keys("Enter");
  const positive = await waitText(browser, result, /На покупку и запланированные платежи хватит/);
  for (const value of ["30 000 ₽", "20 000 ₽", "3 000 ₽", "2 000 ₽"]) assert.match(positive, money(value));
  await fill(browser, "purchaseAmount", "35000");
  await waitCount(browser, result, 0);
  await click(browser, "Проверить", form);
  const shortage = await waitText(browser, '[data-testid="purchase-verdict"]', /не хватит/);
  assert.match(shortage, money("5 000 ₽"));
  assert.ok(shortage.includes(day(3).split("-").reverse().join(".")));
  await waitText(browser, result, money("−5 000 ₽"));
  await browser.keys(["Control", "h"]);
  await waitCount(browser, result, 0);
  assert.equal(await browser.$('[name="purchaseAmount"]').getValue(), "•••");
  assert.doesNotMatch(await browser.$('[data-testid="purchase-form"]').getText(), /35[\s\u00a0]*000|₽/);
  await browser.keys(["Control", "h"]);
  await waitText(browser, result, /не хватит/);
  await browser.keys("Escape");
  await waitCount(browser, '[data-testid="purchase-form"]', 0);
  await waitText(browser, '[data-testid="home-free"]', money("30 000 ₽"));
  assert.deepEqual(await snapshot(), before);
});

test("после привязки уже оплаченного интернета Главная учитывает расход один раз", async () => {
  const title = "Интернет";
  const category = (await invoke("list_categories", { includeArchived: false })).find((c) => c.name === "Коммунальные платежи").id;
  await click(browser, "Хватит на покупку?");
  await fill(browser, "purchaseAmount", "30000");
  await click(browser, "Проверить", '//*[@data-testid="purchase-form"]');
  await waitText(browser, '[data-testid="purchase-verdict"]', /платежи хватит/);
  const paid = await invoke("create_transaction", { eventId: null, input: {
    type: "expense", date: day(0), accountId: card, categoryId: category, payee: title, amount: 79_000,
    toAccountId: null, toAmount: null, note: null,
  } });
  // Событие после записи в другом окне быстрого ввода. Проверка покупки
  // остаётся открытой, прежний результат неприменим, введённая цена сохранена.
  await invoke("plugin:event|emit", { event: "data-changed", payload: null });
  await waitText(browser, '[data-testid="purchase-changed"]', /Проверьте покупку ещё раз/);
  await waitCount(browser, '[data-testid="purchase-result"]', 0);
  assert.equal(await browser.$('[name="purchaseAmount"]').getValue(), "30000");
  await click(browser, "Проверить", '//*[@data-testid="purchase-form"]');
  await waitText(browser, '[data-testid="purchase-verdict"]', money("не хватит 790 ₽"));
  await browser.keys("Escape");
  await waitCount(browser, '[data-testid="purchase-form"]', 0);
  const reminder = await invoke("create_reminder", { input: {
    title, startAt: `${day(1)}T10:00`, repeat: "once", amount: 79_000, txnType: "expense", accountId: card,
    categoryId: category, endDate: null, dayOfMonth: null, note: null,
  } });
  await browser.refresh();
  await openSection(browser, "Главная");
  await waitText(browser, '[data-testid="explain-balance"]', money("79 210 ₽"));
  await openSection(browser, "Календарь");
  await click(browser, "Напоминания");
  await click(browser, "Учесть платёж", '//*[@data-testid="occurrence" and @data-title="Интернет"]');
  await waitText(browser, '[data-testid="occ-match-candidate"]', money("790 ₽"));
  await save(browser, "Связать с платежом");
  await waitText(browser, '[data-testid="rem-done"]', /Интернет/);
  assert.equal((await invoke("reminders_overview")).done.find((o) => o.key.refId === reminder).transactionId, paid);
  await openSection(browser, "Главная");
  await waitText(browser, '[data-testid="explain-balance"]', money("79 210 ₽"));
  await waitText(browser, '[data-testid="home-free"]', money("29 210 ₽"));
  await browser.$('[data-testid="home-free"]').click();
  await waitCount(browser, '[data-testid="explain-row"][data-kind="payment"]', 1);
  await waitText(browser, '[data-testid="explain-row"][data-kind="payment"]', /Аренда/);
  await browser.keys("Escape");
});

test("случайный доход не меняет дату зарплаты и не заменяет её при расчёте до конца месяца", async () => {
  await invoke("create_reminder", { input: {
    title: "Подарок", startAt: `${day(2)}T10:00`, repeat: "once", amount: 10_000, txnType: "income", accountId: card,
    categoryId: null, endDate: null, dayOfMonth: null, note: null,
  } });
  await browser.refresh();
  await openSection(browser, "Главная");
  const planned = await waitText(browser, '[data-testid="home-free"]', money("29 310 ₽"));
  assert.ok(planned.includes(`до зарплаты ${day(10).split("-").reverse().join(".")}`));
  await browser.$('[data-testid="home-free"]').click();
  await waitText(browser, '[data-testid="explain-row"][data-kind="inflow"]', /Подарок/);
  await browser.keys("Escape");
  await invoke("delete_reminder", { id: salary });
  await invoke("set_setting", { key: "month_start_day", value: "15" });
  const period = await invoke("month_of", { date: day(0) });
  await browser.refresh();
  await openSection(browser, "Главная");
  const label = await waitText(browser, '[data-testid="home-free"]', /до конца бюджетного месяца/);
  assert.ok(label.includes(`по ${period.end.split("-").reverse().join(".")}`));
  assert.doesNotMatch(label, /до дохода|до зарплаты/);
});
