import assert from "node:assert/strict";
import { test } from "node:test";
import { click, fill, money, waitContent, waitCount, waitText } from "./app.mjs";
import { byTest, localDate, moneyBudget, press } from "./money-budget.mjs";

test("примерка перевода устраняет дефицит или переносит риск, не меняя счета и журнал", async t => {
  const openings = { Основная: 200_000, Запасная: 800_000 };
  const { day, ids, invoke, ledger, home } = await moneyBudget(t, openings);
  const payment = (accountId, title, offset, amount, txnType = "expense") => invoke("create_reminder", { input: {
    title, startAt: day(offset) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
    amount, txnType, accountId, categoryId: null, note: null,
  } });
  await payment(ids.Основная, "Заработная плата", 7, 5_000_000, "income");
  await payment(ids.Основная, "Курсы", 1, 350_000);
  const result = byTest("trial-result");
  const submit = byTest("trial-submit");
  for (const risk of [false, true]) {
    if (risk) await payment(ids.Запасная, "Аренда", 3, 700_000);
    const browser = await home();
    const warning = await waitText(browser, byTest("account-risk"), money("1 500 ₽"));
    assert.ok(warning.includes("Основная") && warning.includes(localDate(day(1))));
    const settings = await invoke("get_settings");
    const before = await ledger();
    assert.deepEqual(before, { balances: openings, items: [] });
    await press(browser, byTest("home-accounts-forecast"));
    await waitContent(browser, byTest("account-forecast"), new RegExp(localDate(day(6)).replaceAll(".", "\\.")));
    const source = await browser.$(byTest("trial-from"));
    assert.equal(await browser.$(byTest("trial-to")).getValue(), ids.Основная);
    assert.equal(await browser.$('[name="trial-amount"]').getValue(), "1500");
    const trial = async (target, from, message) => {
      await press(browser, submit);
      await waitContent(browser, result, message);
      const amounts = await browser.execute(s => Array.from(document.querySelectorAll(s + " dd"),
        el => el.textContent.replace(/\s/g, "")), result);
      assert.deepEqual(amounts, [...target, ...from].map(n => n + "₽"));
    };
    if (risk) {
      assert.equal(await source.getValue(), "");
      assert.equal(await browser.$(submit).isEnabled(), false);
      await source.selectByAttribute("value", ids.Запасная);
      await waitText(browser, byTest("trial-source-warning"), money("1 000 ₽"));
      await trial(["3500", "0", "0"], ["6500", "−500", "−500"], /риск на счёте «Запасная»/);
    } else {
      assert.equal(await source.getValue(), ids.Запасная);
      await fill(browser, "trial-amount", "0");
      assert.equal(await browser.$(submit).isEnabled(), false);
      await fill(browser, "trial-amount", "1499,99");
      await trial(["3499,99", "−0,01", "−0,01"], ["6500,01", "6500,01", "6500,01"], /риск на счёте «Основная»/);
      await fill(browser, "trial-amount", "1500");
      await waitCount(browser, result, 0);
      const enough = () => trial(["3500", "0", "0"], ["6500", "6500", "6500"], /На обоих счетах хватает/);
      await enough();
      await click(browser, "Отменить примерку");
      await waitCount(browser, result, 0);
      await enough();
    }
    await browser.keys("Escape");
    await waitCount(browser, '[role="dialog"]', 0);
    assert.deepEqual(await ledger(), before);
    assert.deepEqual(await invoke("get_settings"), settings);
  }
});
