import assert from "node:assert/strict";
import { mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { click, clickMoreChoice, fill, money, openSection, selectValue, setDate, waitText } from "./app.mjs";
import { assertReadable } from "./contrast.mjs";
import { byTest, capture, localDate, moneyBudget, press } from "./money-budget.mjs";

test("Ориентир до зарплаты, недельная сводка, подтверждение взноса и сверка сумм по выписке", async t => {
  const { today, day, ids, invoke, ledger, record, home } = await moneyBudget(t, { Карта: 10_000_000, Запас: 0 });
  const accountId = ids.Карта;
  await invoke("archive_account", { id: ids.Запас, archived: true });
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 3, preset: "overview" }) });
  const category = (kind, name) => invoke("create_category", { input: { kind, name, parentId: null } });
  const shop = await category("expense", "Кофе с собой");
  const wages = await category("income", "Основной договор");
  // Любая последняя полная неделя содержит семь покупок ровно по сто рублей.
  for (let offset = -28; offset < 0; offset++) {
    await record({ type: "expense", date: day(offset), accountId, categoryId: shop, amount: 10_000, payee: "Кофейня" });
  }
  const planned = (txnType, title, offset, amount, categoryId = null) => invoke("create_reminder", { input: {
    title, startAt: day(offset) + "T10:00", repeat: "once", dayOfMonth: null, endDate: null,
    amount, txnType, accountId, categoryId, note: null,
  } });
  await planned("expense", "Интернет", 2, 60_000);
  await planned("income", "Аванс", 4, 5_000_000);
  await planned("income", "По договору", 6, 8_000_000, wages);
  const goalId = await invoke("create_goal", { input: {
    name: "Путешествие", target: 500_000, currencyCode: "RUB", accountId: null, deadline: null, reserve: false,
  }, shareBp: null, funding: null });
  const otherId = await invoke("create_goal", { input: {
    name: "Путешествие", target: 500_000, currencyCode: "RUB", accountId: null, deadline: day(65), reserve: false,
  }, shareBp: null, funding: null });
  const saved = async () => (await invoke("list_goals")).find(g => g.id === goalId).saved;

  const path = join(await mkdtemp(join(tmpdir(), "kazna-guidance-")), "synthetic.csv");
  await writeFile(path, [
    "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике",
    "Карта;" + localDate(today) + " 10:00:00;-125,90;RUB;Ок;Продукты;Учебный магазин;Да",
  ].join("\n"));
  const preview = await invoke("import_preview", { path, accountId });
  assert.deepEqual([preview.valid, preview.errors, preview.duplicates], [1, 0, 0]);
  await invoke("import_csv", { path, accountId, fileDigest: preview.fileDigest, skipErrors: false });
  const before = await ledger();
  assert.equal(before.items.length, 29);
  assert.equal(before.balances.Карта, 9_707_410);
  const browser = await home();
  const tap = testId => press(browser, byTest(testId));
  const text = (testId, pattern) => waitText(browser, byTest(testId), pattern);
  const dialog = '//*[@role="dialog"]';
  const close = async () => {
    await press(browser, '[role="dialog"] button[aria-label="Закрыть"]');
    await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  };
  // (100 000 − 2 800 − 600) / 4 = 24 150. Сегодня уже потрачено 125,90.
  await text("home-free-facts", /4\s+дня\s+до/);
  await text("home-daily-plan", money("24 150 ₽"));
  await text("home-daily-plan", money("24 024,10 ₽"));
  await capture(browser, "guidance-home");
  await tap("salary-settings");
  await press(browser, dialog + '//label[span[normalize-space()="Основной договор"]]//input');
  await tap("salary-apply");
  await text("home-free-facts", /6\s+дней\s+до/);
  assert.deepEqual(JSON.parse((await invoke("get_settings")).salary_categories), [wages]);
  await tap("salary-settings");
  await click(browser, "Вернуть автовыбор", dialog);
  await tap("salary-apply");
  await text("home-free-facts", /4\s+дня\s+до/);
  assert.deepEqual(JSON.parse((await invoke("get_settings")).salary_categories), []);

  await tap("outlook-open");
  await text("pace-projection", /В среднем за день\s*100\s*₽/);
  await text("pace-projection", /общей суммы хватит/);
  await assertReadable(browser, "Активная вкладка", byTest("guide-pace"));
  await capture(browser, "guidance-outlook");
  await tap("pace-open-receipts");
  const firstReceipt = byTest("pace-receipts") + ' input[type="checkbox"]';
  await browser.$(firstReceipt).waitForDisplayed();
  await press(browser, firstReceipt);
  // По-прежнему делим на 28 дней, 2 700 / 28 = 96,43.
  await text("pace-comparison", /В среднем за день\s*96,43\s*₽/);
  await text("pace-comparison", /убрали\s*100\s*₽/);
  await text("pace-projection", /В среднем за день\s*100\s*₽/);
  await capture(browser, "guidance-comparison");
  await tap("pace-reset");
  await text("pace-comparison", /Отметьте разовые покупки/);
  assert.equal(await browser.$(firstReceipt).isSelected(), false);
  await press(browser, firstReceipt);
  await text("pace-comparison", /96,43\s*₽/);
  await close();
  await tap("outlook-open");
  await text("pace-projection", /В среднем за день\s*100\s*₽/);
  assert.equal(await browser.$(byTest("pace-comparison")).isExisting(), false);
  assert.deepEqual(await ledger(), before);
  await close();
  await clickMoreChoice(browser, await browser.$(byTest("nav-guidance")));
  await text("guidance", /Актуальность счетов[\s\S]*Карта[\s\S]*последняя операция/);
  await text("guidance", /Платежи на семь дней[\s\S]*Интернет/);
  await tap("guide-week");
  await text("digest-week", /Траты по дате списания\s*700\s*₽/);
  await browser.$(byTest("digest-goal")).waitForDisplayed();
  const labels = await browser.$$(byTest("digest-goal") + " option").map(option => option.getText());
  assert.equal(labels.filter(t => t.includes("Путешествие")).length, 2);
  assert.ok(labels.some(t => t.includes("без срока")) && labels.some(t => t.includes(localDate(day(65)))));
  await selectValue(browser, await browser.$(byTest("digest-goal")), goalId);
  assert.equal(await browser.$('[name="weeklyGoalAmount"]').getValue(), "100");
  await click(browser, "Проверить взнос", dialog);
  await text("digest-confirm", /Подтвердить взнос/);
  assert.equal(await saved(), 0);
  await click(browser, "Отмена", dialog);
  assert.equal(await saved(), 0);
  await fill(browser, "weeklyGoalAmount", "80");
  await click(browser, "Проверить взнос", dialog);
  await text("guidance", /Отметить\s*80\s*₽/);
  await capture(browser, "guidance-goal");
  await tap("digest-confirm");
  await text("guidance", /Взнос отмечен в цели/);
  await close();
  assert.equal(await saved(), 8_000);
  assert.deepEqual(await ledger(), before);

  assert.equal((await invoke("list_goals")).find(g => g.id === otherId).saved, 0);
  await openSection(browser, "Операции");
  await click(browser, "Всё время", '//*[@data-testid="period"]');
  await tap("txn-bank-screen");
  await text("bank-screen", /Счета\s*·\s*2/);
  await text("bank-screen", /Запас · RUB · архив/);
  for (const name of ["controlFrom", "controlTo"]) {
    assert.equal(await browser.$('[name="' + name + '"]').getValue(), "");
  }
  await setDate(browser, "controlFrom", today);
  await setDate(browser, "controlTo", today);
  await fill(browser, "controlExpense", "125");
  await tap("bank-screen-check");
  await text("bank-screen", /Введите обе суммы/);
  await fill(browser, "controlIncome", "0");
  await tap("bank-screen-check");
  await text("bank-screen-result", /Оба итога совпали без дробной части/);
  await press(browser, '[name="controlWhole"]');
  assert.equal(await browser.$(byTest("bank-screen-result")).isExisting(), false);
  await tap("bank-screen-check");
  await text("bank-screen-result", money("0,90 ₽"));
  await fill(browser, "controlExpense", "");
  await fill(browser, "controlExpense", "125,90");
  await tap("bank-screen-check");
  await text("bank-screen-result", /Оба итога совпали точно/);
  await assertReadable(browser, "Счёт в сверке", 'fieldset button[aria-pressed="true"]');
  await capture(browser, "guidance-bank");
  await setDate(browser, "controlFrom", "");
  assert.equal(await browser.$('[name="controlExpense"]').getValue(), "");
  assert.equal(await browser.$(byTest("bank-screen-result")).isExisting(), false);
  await close();
  assert.equal(await saved(), 8_000);
  assert.deepEqual(await ledger(), before);
});
