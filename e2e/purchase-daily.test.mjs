import assert from "node:assert/strict";
import { test } from "node:test";
import { choose, click, fill, money, waitCount, waitText } from "./app.mjs";
import { byTest, capture, moneyBudget, press } from "./money-budget.mjs";

test("Дневной план раскрывает операции, а примерка показывает перерасход без дефицита и записей", async t => {
  const { today, day, ids, invoke, record, ledger, home } = await moneyBudget(t, { Карта: 90_000, Резерв: 0 });
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 3, preset: "overview" }) });
  const categories = await invoke("list_categories", { includeArchived: false });
  const categoryId = categories.find(c => c.kind === "expense").id;
  const purchase = await record({ type: "expense", accountId: ids.Карта, categoryId, amount: 6_000, payee: "Учебный завтрак" });
  await invoke("create_refund", { input: { of: purchase, date: today, amount: 1_000, inPurchaseMonth: false } });
  await record({ type: "transfer", accountId: ids.Карта, toAccountId: ids.Резерв, amount: 10_000, toAmount: 10_000 });
  await invoke("create_reminder", { input: {
    title: "Заработная плата", startAt: day(3) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
    amount: 200_000, txnType: "income", accountId: ids.Карта, categoryId: null, note: null,
  } });
  const before = await ledger();
  const browser = await home();
  const detail = byTest("daily-details");
  const close = async () => {
    await browser.keys("Escape");
    await waitCount(browser, '[role="dialog"]', 0);
  };
  for (const [view, amount] of [["amount", "300 ₽"], ["remaining", "250 ₽"], ["spent", "50 ₽"]]) {
    const trigger = byTest("daily-" + view);
    await waitText(browser, trigger, money(amount));
    await press(browser, trigger);
    await waitText(browser, detail, money(amount));
    await close();
    await browser.waitUntil(() => browser.execute(s => document.activeElement?.matches(s), trigger), { timeout: 5000 });
  }
  await press(browser, byTest("home-purchase"));
  await choose(browser, "purchaseCard", "Карта");
  await fill(browser, "purchaseAmount", "300");
  await click(browser, "Проверить", '//*[@data-testid="purchase-form"]');
  await waitText(browser, byTest("purchase-verdict"), /платежи хватит/);
  const impact = byTest("purchase-daily");
  await waitText(browser, impact, /Сверх ориентира сегодня/);
  await waitText(browser, impact + " tbody tr:nth-child(2) td:last-child", money("50 ₽"));
  await waitText(browser, impact + " tbody tr:first-child td:first-of-type", money("250 ₽"));
  await waitCount(browser, impact + " tbody tr", 2);
  await capture(browser, "purchase-daily");
  await choose(browser, "purchaseCard", "Только общая сумма");
  await waitText(browser, byTest("purchase-verdict"), /Счёт покупки не выбран/);
  await waitText(browser, impact + " tbody tr:last-child td:last-child", money("50 ₽"));
  await close();
  await press(browser, byTest("daily-spent"));
  await waitText(browser, detail, money("−10 ₽"));
  await press(browser, detail + " summary");
  await waitText(browser, detail, /Перевод между своими счетами/);
  await capture(browser, "daily-spent");
  const direct = detail + ` button[data-txn-id="${purchase}"][aria-haspopup="dialog"]`;
  await press(browser, direct);
  await waitCount(browser, '[role="dialog"]', 2);
  await browser.$('[role="dialog"][data-side] form.txn-editor').waitForDisplayed();
  await browser.keys("Escape");
  await waitCount(browser, '[role="dialog"]', 1);
  await browser.waitUntil(async () => await browser.$(direct).isFocused());
  await waitText(browser, detail, /Перевод между своими счетами/);
  await press(browser, byTest("daily-row") + `[data-txn-id="${purchase}"] button`);
  await waitText(browser, "main h1", /Операции/);
  await waitCount(browser, byTest("txn-row"), 1);
  assert.equal(await browser.$(byTest("txn-row")).getAttribute("data-txn-id"), purchase);
  await press(browser, byTest("back-to-day"));
  await waitText(browser, detail, money("−10 ₽"));
  await browser.waitUntil(() => browser.execute(id =>
    document.activeElement?.closest("[data-txn-id]")?.dataset.txnId === id, purchase), { timeout: 5000 });
  await close();
  assert.deepEqual(await ledger(), before);
});
