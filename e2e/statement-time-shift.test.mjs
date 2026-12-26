import assert from "node:assert/strict";
import { mkdtemp, readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { click, openSettings, waitText } from "./app.mjs";
import { capture, byTest, localDate, moneyBudget, press } from "./money-budget.mjs";

test("Сдвиг времени покупки на секунду требует выбора, точные повторы занимают свои строки первыми", async t => {
  const { home, today, ledger } = await moneyBudget(t, { Карта: 100_000 });
  const browser = await home();
  const dir = await mkdtemp(join(tmpdir(), "kazna-stamps-"));
  const dialog = '//*[@role="dialog"]';
  const header = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике";
  const row = (stamp, amount, name) =>
    `Карта;${localDate(today)} ${stamp};-${amount};RUB;Ок;Продукты;${name};Да`;
  const first = row("10:00:59", 125, "Учебный магазин");
  const shifted = row("10:01:00", 125, "Учебный магазин");
  const second = row("11:00:00", 90, "Учебная пекарня");
  const another = row("11:00:01", 90, "Учебная пекарня");
  const open = async (name, rows, summary) => {
    const path = join(dir, name + ".csv");
    await writeFile(path, [header, ...rows].join("\n"));
    await click(browser, "Импорт выписки или CSV");
    await browser.execute(p => { window.__ptPick = [p]; }, path);
    await click(browser, "Выбрать файл", dialog);
    await waitText(browser, byTest("import-summary"), summary);
  };
  const save = async count => {
    if (count === 0) {
      // WebKit иногда возвращает пустой getText для видимой кнопки в нижней части диалога.
      // Проверяем отрисованную надпись и доступность перед обычным нажатием.
      const finish = await browser.$(byTest("statement-save"));
      await finish.waitForDisplayed({ timeout: 5000 });
      assert.equal((await finish.getProperty("innerText")).trim(), "Завершить разбор");
    }
    await press(browser, byTest("statement-save"));
    await waitText(browser, byTest("import-done"), new RegExp(`Загружено операций: ${count}`));
    await click(browser, "Закрыть", dialog);
  };
  await openSettings(browser, "data");
  await open("Первая", [first, second], /строк 2, без ошибок 2/);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*\+215\s*₽/);
  await waitText(browser, byTest("import-balance-delta"), /−215\s*RUB/);
  assert.equal((await ledger()).balances.Карта, 100_000);
  await capture(browser, "import-impact");
  await save(2);
  const before = await ledger();
  assert.equal(before.balances.Карта, 78_500);

  await open("Только повтор", [shifted], /возможные совпадения 1/);
  await press(browser, byTest("statement-start-review"));
  await waitText(browser, byTest("import-impact-row"), /Если добавить отдельно/);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*\+125\s*₽/);
  await waitText(browser, byTest("import-balance-delta"), /−125\s*RUB/);
  await capture(browser, "import-impact-row");
  await press(browser, 'input[name="statement-choice"][value="skip"]');
  await waitText(browser, byTest("import-impact-row"), /Если пропустить строку/);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*0\s*₽/);
  await waitText(browser, byTest("import-bank-expense-delta"), /Траты\s*0\s*₽/);
  await click(browser, "К итогу", dialog);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*0\s*₽/);
  await waitText(browser, byTest("import-impact"), /Остатки на счетах не изменятся/);
  await save(0);
  assert.deepEqual(await ledger(), before);

  await open("Запомнить", [shifted], /возможные совпадения 1/);
  await press(browser, byTest("statement-start-review"));
  await press(browser, 'input[name="statement-choice"][value="rememberSkip"]');
  await click(browser, "К итогу", dialog);
  await save(0);
  await open("Тот же файл", [shifted], /возможные совпадения 1/);
  await waitText(browser, byTest("statement-totals"), /применён ваш выбор/);
  await capture(browser,"repeat");
  assert.equal(await browser.$(byTest("statement-start-review")).isExisting(), false);
  await save(0);
  assert.deepEqual(await ledger(), before);

  await open("Изменённая", [shifted, another], /возможные совпадения 2/);
  assert.equal(await browser.$(byTest("statement-save")).isExisting(), false);
  await press(browser, byTest("statement-start-review"));
  await waitText(browser, ".statement-review", /Это повтор или новая покупка/);
  assert.equal(await browser.$('.statement-review input:checked').isExisting(), false);
  assert.equal(await browser.$('.statement-review button.primary').isEnabled(), false);
  await click(browser, "Назад", dialog);
  assert.deepEqual(await ledger(), before);
  await press(browser, byTest("statement-start-review"));
  for (const [incoming, old, choice, confirm] of [
    ["10:01:00", "10:00:59", "skip", "К следующей строке"],
    ["11:00:01", "11:00:00", "add", "К итогу"],
  ]) {
    await waitText(browser, "header.statement-review-entry", new RegExp(incoming));
    await waitText(browser, byTest("statement-previous"), new RegExp(old));
    assert.equal(await browser.$('.statement-review input[value^="link:"]').isExisting(), false);
    await press(browser, `input[name="statement-choice"][value="${choice}"]`);
    await click(browser, confirm, dialog);
  }
  await waitText(browser, byTest("statement-totals"), /Пропустить\s*1/);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*\+90\s*₽/);
  await waitText(browser, byTest("import-balance-delta"), /−90\s*RUB/);
  assert.deepEqual(await ledger(), before);
  await save(1);
  const saved = await ledger();
  assert.equal(saved.balances.Карта, 69_500);
  assert.equal(saved.items.length, 3);
  assert.ok(before.items.every(item => saved.items.some(t => t.id === item.id)));
  await open("Повтор", [another, first, second], /уже загружено раньше 3/);
  await waitText(browser, byTest("import-impact"), /Остатки на счетах не изменятся/);
  assert.equal(await browser.$(byTest("statement-start-review")).isExisting(), false);
  await click(browser, "Закрыть", dialog);
  assert.deepEqual(await ledger(), saved);
});

test("Новое описание покупки при совпадении времени и суммы требует решения без дубля", async t => {
  const { home, today, ledger, invoke } = await moneyBudget(t, { Карта: 100_000 });
  const browser = await home();
  const dir = await mkdtemp(join(tmpdir(), "kazna-description-"));
  const dialog = '//*[@role="dialog"]';
  const open = async (label, payee, summary) => {
    const path = join(dir, label + ".csv");
    await writeFile(path, [
      "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике",
      `Карта;${localDate(today)} 10:11:12;-731,42;RUB;Ок;Продукты;${payee};Да`,
    ].join("\n"));
    await click(browser, "Импорт выписки или CSV");
    await browser.execute(p => { window.__ptPick = [p]; }, path);
    await click(browser, "Выбрать файл", dialog);
    await waitText(browser, byTest("import-summary"), summary);
  };
  const review = async () => {
    await open("Уточнение", "Учебная лавка", /возможные совпадения 1/);
    await press(browser, byTest("statement-start-review"));
    await waitText(browser, ".statement-review", /Это повтор или новая операция/);
    assert.equal(await browser.$(".statement-review button.primary").isEnabled(), false);
  };
  await openSettings(browser, "data");
  await open("Покупка", "Учебный магазин", /строк 1, без ошибок 1/);
  await press(browser, byTest("statement-save"));
  await waitText(browser, byTest("import-done"), /Загружено операций: 1/);
  await click(browser, "Закрыть", dialog);
  const before = await ledger();
  assert.equal(before.items.length, 1);
  assert.equal(before.balances.Карта, 26_858);

  await review();
  for (const [selector, name] of [
    ["header.statement-review-entry", /Учебная лавка/],
    [byTest("statement-previous"), /Учебный магазин/],
  ]) {
    await waitText(browser, selector, name);
    await waitText(browser, selector, /10:11:12/);
    await waitText(browser, selector, /731,42/);
  }
  if (process.env.KAZNA_QA_SCREENSHOTS) {
    // В настройках за диалогом виден путь к локальной папке. Снимаем только разбор.
    const box = await browser.$('[role="dialog"]:has(.statement-review):not(:has([role="dialog"]))');
    await box.saveScreenshot(join(process.env.KAZNA_QA_SCREENSHOTS, "pulse25-description.png"));
  }
  await press(browser, 'input[name="statement-choice"][value="skip"]');
  await click(browser, "К итогу", dialog);
  await waitText(browser, byTest("import-impact"), /Остатки на счетах не изменятся/);
  await press(browser, byTest("statement-save"));
  await waitText(browser, byTest("import-done"), /Загружено операций: 0/);
  await click(browser, "Закрыть", dialog);
  assert.deepEqual(await ledger(), before);

  await invoke("set_setting", { key: "hide_amounts", value: "1" });
  await home();
  await openSettings(browser, "data");
  await review();
  const masked = await browser.$(".statement-review").getProperty("textContent");
  assert.equal(masked.match(/Описание скрыто/g)?.length, 2);
  assert.doesNotMatch(masked, /Учебная лавка|Учебный магазин|731,42/);
  await click(browser, "Назад", dialog);
  await click(browser, "Закрыть", dialog);
  assert.deepEqual(await ledger(), before);
});

test("Ручная покупка с округлением и повторная загрузка новых отметок банка", async t => {
  const { home, today, ids, record, invoke, ledger } = await moneyBudget(t, { Карта: 100_000 });
  const categories = await invoke("list_categories", { includeArchived: false });
  const purchase = {
    type: "expense", accountId: ids.Карта, amount: 7_360,
    categoryId: categories.find(c => c.name === "Питание").id,
  };
  const first = await record({ ...purchase, payee: "Кофе" });
  await record({ ...purchase, payee: "Булочная" });
  const before = await ledger();
  const browser = await home();
  const dir = await mkdtemp(join(tmpdir(), "kazna-impact-"));
  const dialog = '//*[@role="dialog"]';
  const open = async (label, expense, income) => {
    const path = join(dir, label + ".csv");
    await writeFile(path, [
      "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике;Округление;Сумма операции с округлением",
      `Карта;${localDate(today)} 10:00:00;-73,60;RUB;Кафе;Кофейня;Ок;${expense};26,40;-100,00`,
      `Карта;${localDate(today)} 11:00:00;25,20;RUB;Доход;Премия;Ок;${income};;`,
    ].join("\n"));
    await click(browser, "Импорт выписки или CSV");
    await browser.execute(p => { window.__ptPick = [p]; }, path);
    await click(browser, "Выбрать файл", dialog);
    await waitText(browser, byTest("import-summary"), /строк 2, без ошибок 2/);
  };
  const commit = async expected => {
    await press(browser, byTest("statement-save"));
    await waitText(browser, byTest("import-done"), expected);
    await click(browser, "Закрыть", dialog);
  };
  await openSettings(browser, "data");
  await open("Загрузка", "Да", "Нет");
  await press(browser, byTest("statement-start-review"));
  const file = join(dir, "Загрузка.csv");
  const original = await readFile(file);
  await writeFile(file, original.toString() + "\n");
  await press(browser, 'input[name="statement-choice"][value="add"]');
  await waitText(browser, ".import-impact-status", /Не удалось рассчитать изменения/);
  await writeFile(file, original);
  await click(browser, "Повторить расчёт", dialog);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*\+73,60\s*₽/);
  await waitText(browser, byTest("import-impact-row"), /−100\s*RUB/);
  await press(browser, 'input[name="statement-choice"][value="skip"]');
  await waitText(browser, byTest("import-impact-row"), /Остатки на счетах не изменятся/);
  await press(browser, `input[name="statement-choice"][value="link:${first}"]`);
  await waitText(browser, byTest("import-impact-row"), /Если связать с выбранной записью/);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*0\s*₽/);
  await waitText(browser, byTest("import-income-delta"), /Доходы\s*0\s*₽/);
  await waitText(browser, byTest("import-bank-expense-delta"), /Траты\s*\+73,60\s*₽/);
  await waitText(browser, byTest("import-impact-row"), /−26,40\s*RUB/);
  await waitText(browser, byTest("import-impact-row"), /\+26,40\s*RUB/);
  await press(browser, byTest("import-impact-file") + " > summary");
  await waitText(browser, byTest("import-file-income-delta"), /Доходы\s*\+25,20\s*₽/);
  await click(browser, "К итогу", dialog);
  await waitText(browser, byTest("import-income-delta"), /Доходы\s*\+25,20\s*₽/);
  assert.deepEqual(await ledger(), before);
  await commit(/Загружено операций: 2, связано с вашими записями: 1/);
  const saved = await ledger();
  assert.equal(saved.balances.Карта, 85_160);
  assert.equal(saved.items.length, 4);

  await open("Обновление", "Нет", "Да");
  await waitText(browser, byTest("statement-save"), /Обновить банковскую аналитику/);
  await waitText(browser, byTest("import-expense-delta"), /Траты\s*0\s*₽/);
  await waitText(browser, byTest("import-income-delta"), /Доходы\s*0\s*₽/);
  await waitText(browser, byTest("import-bank-expense-delta"), /Траты\s*−73,60\s*₽/);
  await waitText(browser, byTest("import-bank-income-delta"), /Доходы\s*\+25,20\s*₽/);
  await waitText(browser, byTest("import-impact"), /Остатки на счетах не изменятся/);
  await commit(/Загружено операций: 0/);
  const after = await ledger();
  assert.deepEqual(after.balances, saved.balances);
  assert.deepEqual(after.items.map(t => t.id).sort(), saved.items.map(t => t.id).sort());
  const bank = await invoke("bank_sums", { filter: {}, includeTransfers: false, daily: false });
  assert.deepEqual([bank.income, bank.expense], [2_520, 0]);
});
