import assert from "node:assert/strict";
import { mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { click, fill, money, openSection, setDate, waitCount, waitText } from "./app.mjs";
import { byTest, capture, localDate, moneyBudget, press } from "./money-budget.mjs";

test("панель и похожие операции сохраняют введённый остаток незакрытой сверки", async t => {
  const { ids, invoke, day, home, ledger, record } = await moneyBudget(t, { Карта: 200_000 });
  const accountId = ids.Карта;
  const categoryId = (await invoke("list_categories", { includeArchived: false })).find(c => c.kind === "expense").id;
  const purchase = { type: "expense", accountId, categoryId, payee: "Учебное кафе" };
  const first = await record({ ...purchase, date: day(-2), amount: 25_000 });
  await record({ ...purchase, date: day(-1), amount: 17_000 });
  await invoke("create_debt", { input: {
    direction: "borrowed", counterparty: "Учебный долг", principal: 120_000, currencyCode: "RUB",
    rateBp: 0, repaymentType: "annuity", termMonths: 3, issueDate: day(-5), firstPaymentDate: day(4),
    maturityDate: null, accountId, note: null,
  } });
  const before = await ledger();
  const debt = before.items.find(txn => txn.debtId);
  assert.ok(debt, "У займа есть операция на выбранном счёте");
  const browser = await home();
  await openSection(browser, "Счета");
  await press(browser, byTest("accounts-reconcile"));
  await fill(browser, "statementBalance", "2715,42");
  await waitText(browser, ".statement-math summary", /Разобрать расхождение/);
  await press(browser, ".statement-math summary");
  await click(browser, "Посмотреть операции", '//*[@role="dialog"]');
  const open = async id => {
    const source = `.statement-movements button[data-txn-id="${id}"]`;
    await press(browser, source);
    await waitCount(browser, '[role="dialog"]', 2);
    return async () => {
      await browser.keys("Escape");
      await waitCount(browser, '[role="dialog"]', 1);
      await browser.waitUntil(async () => await browser.$(source).isFocused());
      assert.equal(await browser.$('[name="statementBalance"]').getValue(), "2715,42");
    };
  };
  const similar = byTest("similar-txns");
  const closeFirst = await open(first);
  await browser.$(similar + " li button").waitForExist();
  assert.equal(await browser.$(similar + " h3 button").isExisting(), false);
  await browser.keys(["Control", "1"]);
  await press(browser, similar + " li button");
  await browser.waitUntil(async () => await browser.$('.txn-editor [name="date"]').getValue() === day(-1));
  await browser.$(similar + " li button").waitForExist();
  assert.equal(await browser.$(similar + " h3 button").isExisting(), false);
  await closeFirst();
  const closeDebt = await open(debt.id);
  await browser.$(byTest("txn-debt-hint")).waitForExist();
  assert.equal(await browser.$(byTest("txn-open-debt")).isExisting(), false);
  await closeDebt();
  assert.deepEqual(await ledger(), before);
});

test("Два возврата из выписки, переход к чеку, отмена предпросмотра и общее подтверждение", async t => {
  const { ids, invoke, day, home, ledger } = await moneyBudget(t, { Карта: 200_000, Резерв: 50_000 });
  const path = join(await mkdtemp(join(tmpdir(), "kazna-refunds-")), "покупки.csv");
  const accountId = ids.Карта;
  const from = day(-6), to = day(-3);
  await writeFile(path, [
    "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике",
    "Карта;" + localDate(from) + ";-500,51;RUB;Продукты;Магазин А;Да",
    "Карта;" + localDate(day(-5)) + ";-400,84;RUB;Продукты;Магазин Б;Да",
    "Карта;" + localDate(to) + ";-50,40;RUB;Переводы;Ирина А.;Да",
    "Карта;" + localDate(day(-1)) + ";100,21;RUB;Продукты;Магазин А;Нет",
    "Карта;" + localDate(day(0)) + ";40,19;RUB;Продукты;Магазин Б;Нет",
  ].join("\n"));
  const file = await invoke("import_preview", { path, accountId });
  assert.deepEqual([file.valid, file.errors, file.duplicates], [5, 0, 0]);
  await invoke("import_csv", { path, accountId, fileDigest: file.fileDigest, skipErrors: false });
  const before = await ledger();
  assert.equal(before.items.filter(r => r.refundOf).length, 2);
  assert.deepEqual(before.balances, { Карта: 118_865, Резерв: 50_000 });
  const browser = await home();
  const tap = testId => press(browser, byTest(testId));
  const refunds = byTest("bank-refund");
  const preview = byTest("bank-refund-preview");
  const select = index => press(browser, '(//*[@data-testid="bank-refund"]//input)[' + index + ']');
  const scope = async () => {
    await waitText(browser, byTest("bank-screen"), /Счета\s*·\s*1/);
    assert.equal(await browser.$('[name="controlFrom"]').getValue(), from);
    assert.equal(await browser.$('[name="controlTo"]').getValue(), to);
    assert.equal(await browser.$('[name="controlNoExpense"]').getValue(), "760,95");
    assert.equal(await browser.$('[name="controlNoWhole"]').isSelected(), false);
  };
  await openSection(browser, "Операции");
  await click(browser, "Всё время", '//*[@data-testid="period"]');
  await tap("txn-bank-screen");
  await setDate(browser, "controlFrom", from);
  await setDate(browser, "controlTo", to);
  await click(browser, "Резерв · RUB", '//*[@data-testid="bank-screen"]');
  await press(browser, '[name="controlNoWhole"]');
  await fill(browser, "controlNoExpense", "760,95");
  await fill(browser, "controlNoIncome", "0");
  await tap("bank-screen-check");
  await waitText(browser, byTest("card-with"), /Нет данных банка/);
  await waitText(browser, byTest("bank-modes"), money("951,75 ₽"));
  await waitText(browser, byTest("bank-modes"), money("901,35 ₽"));
  await waitCount(browser, refunds, 2);
  await waitText(browser, refunds, /Банк исключил возврат/);
  await press(browser, '(//*[@data-testid="bank-refund"]//button[@data-txn-id])[2]');
  await waitText(browser, byTest("refund-purchase"), /Магазин Б/);
  await browser.keys("Escape");
  await browser.$(byTest("refund-form")).waitForExist({ reverse: true });
  await scope();
  await select(1);
  await waitText(browser, preview, money("861,16 ₽"));
  await press(browser, refunds + " [data-bank-source]");
  await waitText(browser, byTest("txn-count"), /Показано 2 из 2/);
  await waitText(browser, ".txn-table", /Магазин Б/);
  await waitCount(browser, byTest("txn-refund-tag"), 1);
  assert.equal(await browser.$(byTest("txn-bank-without-transfers")).getAttribute("aria-checked"), "true");
  await tap("back-to-bank");
  await waitText(browser, preview, money("861,16 ₽"));
  await scope();
  assert.ok(await browser.$(refunds + " [data-bank-source]").isFocused());
  await select(2);
  await waitText(browser, preview, money("760,95 ₽"));
  await waitText(browser, preview, money("811,35 ₽"));
  await fill(browser, "controlExpense", "811");
  await fill(browser, "controlIncome", "0");
  await browser.$(byTest("controlCard")).scrollIntoView({ block: "center" });
  await capture(browser, "pulse25-card-inputs");
  await tap("bank-screen-check");
  await waitText(browser, byTest("card-with"), /Есть расхождение/);
  await select(1);
  await select(2);
  await waitText(browser, preview, money("760,95 ₽"));
  await capture(browser, "pulse24-bank-refunds");
  await tap("bank-refund-cancel");
  await browser.$(preview).waitForExist({ reverse: true });
  assert.deepEqual(await ledger(), before);
  await select(1);
  await waitText(browser, preview, money("861,16 ₽"));
  await select(2);
  await waitText(browser, preview, money("760,95 ₽"));
  await tap("bank-refund-confirm");
  await waitText(browser, byTest("bank-screen"), /Учтено возвратов\s*·\s*2/);
  await waitText(browser, byTest("bank-screen-result"), /Оба итога совпали точно/);
  await waitText(browser, byTest("card-with"), /совпали без дробной части/);
  await browser.$(byTest("card-with")).scrollIntoView({ block: "center" });
  await capture(browser, "pulse25-both-modes");
  await waitCount(browser, refunds, 0);
  assert.deepEqual((await ledger()).balances, before.balances);
  await browser.keys("Escape");
  await browser.$(byTest("bank-screen")).waitForExist({ reverse: true });
  await waitText(browser, byTest("txn-count"), /Показано 5 из 5/);
  assert.equal(await browser.$('[name="dateFrom"]').getValue(), "");
  assert.equal(await browser.$('[name="dateTo"]').getValue(), "");
  const repeated = await invoke("import_preview", { path, accountId });
  assert.equal(repeated.duplicates, 5);
  assert.equal(await invoke("undo"), "Возвраты в банковской сверке");
  assert.deepEqual(await ledger(), before);
});
