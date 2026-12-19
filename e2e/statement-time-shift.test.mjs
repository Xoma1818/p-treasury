import assert from "node:assert/strict";
import { mkdtemp, writeFile } from "node:fs/promises";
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
