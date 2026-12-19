import assert from "node:assert/strict";
import { mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { click, clickControl, openSection, start, stop, waitContent, waitText } from "./app.mjs";
import { holdCommands } from "./hold-commands.mjs";

const dialog = '//*[@role="dialog"]';
const byTest = name => `[data-testid="${name}"]`;

test("Архивный счёт возвращается только вместе с подтверждённой выпиской", async t => {
  const dir = await mkdtemp(join(tmpdir(), "kazna-statement-"));
  const { browser } = await start(dir, { homeDefaults: true, env: {
    WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"),
    PTREASURY_VAULT_DIR: join(dir, "vault"),
  } });
  t.after(() => stop(browser));
  const field = name => browser.$(byTest(name));
  const invoke = async (name, input = {}) => {
    const response = await browser.executeAsync((cmd, args, done) => {
      window.__TAURI_INTERNALS__.invoke(cmd, args).then(
        value => done({ value }), error => done({ error: String(error) }),
      );
    }, name, input);
    assert.equal(response.error, undefined, name);
    return response.value;
  };
  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  const { today } = await invoke("app_info");
  const accountName = "Учебная карта";
  await invoke("finish_onboarding", { setup: {
    baseCurrency: "RUB", defaultCategories: true,
    accounts: [{ name: accountName, type: "debit", currencyCode: "RUB", openingBalance: 100000,
      openingDate: today, creditLimit: null, includeInTotal: true }],
  } });
  const accounts = () => invoke("list_accounts", { includeArchived: true });
  const [{ id: accountId }] = await accounts();
  await invoke("archive_account", { id: accountId, archived: true });
  const check = async (archived, balance, count, income, expense) => {
    const list = await accounts();
    assert.deepEqual(list.map(a => [a.id, a.archived, a.balance]), [[accountId, archived, balance]]);
    const ledger = await invoke("list_transactions", { filter: { accountId, limit: 10 } });
    assert.equal(ledger.total, count);
    const summary = await invoke("period_summary", { from: today, to: today });
    assert.deepEqual([summary.income, summary.expense], [income, expense]);
    return ledger.items.map(row => row.id).sort();
  };
  const header = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике";
  const row = (amount, category, title, name = accountName) => [
    name, today.split("-").reverse().join(".") + " 10:00:00", amount, "RUB", "Ок", category, title, "Да",
  ].join(";");
  const statement = join(dir, "Учебная выписка.csv");
  const mixed = join(dir, "Выписка с ошибкой.csv");
  const empty = join(dir, "Пустая выписка.csv");
  await writeFile(statement, [header, row("-125", "Продукты", "Учебная покупка"), row("200", "Доход", "Учебный доход")].join("\n"));
  await writeFile(mixed, [header, row("-30", "Продукты", "Вторая покупка"), row("0", "Продукты", "Нулевая сумма")].join("\n"));
  await writeFile(empty, header + "\n");
  await browser.refresh();
  await openSection(browser, "Операции");
  // В WebDriver подставляем только результат системного выбора. Предпросмотр и запись идут через окно.
  const pick = async path => {
    if (!(await browser.$('[role="dialog"]').isExisting())) {
      if (await field("txn-import").isExisting()) await field("txn-import").click();
      else { await field("head-more").click(); await click(browser, "Загрузить выписку"); }
    }
    await browser.execute(p => { window.__ptPick = [p]; }, path);
    await click(browser, "Выбрать файл", dialog);
  };
  const close = () => click(browser, "Закрыть", dialog);
  await check(true, 100000, 0, 0, 0);
  await pick(statement);
  await waitText(browser, byTest("import-restore-plan"), /Учебная карта/);
  await waitText(browser, byTest("import-summary"), /строк 2, без ошибок 2/);
  await check(true, 100000, 0, 0, 0);
  if (process.env.KAZNA_QA_SCREENSHOTS) {
    await browser.saveScreenshot(join(process.env.KAZNA_QA_SCREENSHOTS, "statement-recovery.png"));
  }
  await clickControl(browser, await field("statement-keep-archived"), "Оставить счета закрытыми");
  await waitText(browser, byTest("import-summary"), /строк 2, без ошибок 0, с ошибками 2/);
  await waitText(browser, byTest("import-problems"), /архив/i);
  assert.equal(await field("statement-save").isExisting(), false);
  await close();
  await check(true, 100000, 0, 0, 0);

  await pick(statement);
  await waitText(browser, byTest("import-restore-plan"), /Учебная карта/);
  await clickControl(browser, await field("statement-save"), "Загрузить выписку");
  await waitText(browser, byTest("import-done"), /Загружено операций: 2/);
  const ids = await check(false, 107500, 2, 20000, 12500);
  await close();
  await pick(statement);
  await waitText(browser, byTest("import-summary"), /уже загружено раньше 2/);
  assert.equal(await field("import-restore-plan").isExisting(), false);
  if (await field("statement-save").isExisting()) {
    await clickControl(browser, await field("statement-save"), "Повторная загрузка");
    await waitText(browser, byTest("import-done"), /Загружено операций: 0/);
  }
  assert.deepEqual(await check(false, 107500, 2, 20000, 12500), ids);
  await close();

  await pick(mixed);
  await waitText(browser, byTest("import-summary"), /строк 2, без ошибок 1, с ошибками 1/);
  await waitContent(browser, byTest("statement-save"), /Загрузить 1.*пропустить 1 с ошибками/i);
  await clickControl(browser, await field("statement-save"), "Загрузить одну строку");
  await waitText(browser, byTest("import-done"), /Загружено операций: 1.*пропущено с ошибками: 1/i);
  await check(false, 104500, 3, 20000, 15500);
  await close();

  await writeFile(mixed, [header, row("0", "Продукты", "Исправляемая строка")].join("\n"));
  await pick(mixed);
  await waitText(browser, byTest("import-summary"), /строк 1, без ошибок 0, с ошибками 1/);
  await waitText(browser, byTest("import-problems"), /сумм/i);
  assert.equal(await field("statement-save").isExisting(), false);
  await writeFile(mixed, [header, row("-40", "Продукты", "Исправляемая строка")].join("\n"));
  await clickControl(browser, await field("statement-recover"), "Проверить снова");
  await waitText(browser, byTest("import-summary"), /строк 1, без ошибок 1/);
  await close();
  await check(false, 104500, 3, 20000, 15500);

  await pick(empty);
  await waitText(browser, `${dialog}//*[@role="alert"]`, /нет.*(строк|операций)/i);
  assert.equal(await field("statement-save").isExisting(), false);
  await check(false, 104500, 3, 20000, 15500);
  await close();

  const reserve = "Учебный резерв";
  const reserveId = await invoke("create_account", { input: {
    name: reserve, type: "debit", currencyCode: "RUB", openingBalance: 0, openingDate: today,
    creditLimit: null, includeInTotal: true,
  } });
  await invoke("archive_account", { id: reserveId, archived: true });
  await writeFile(mixed, [header, row("-80", "Переводы", "Учебный перевод"),
    row("-50", "Продукты", "Покупка с резерва", reserve)].join("\n"));
  // Наводим курсор на строку до получения расчёта. Нажатие по прежнему
  // месту после ответа должно открыть именно этот перевод.
  await holdCommands(browser, ["import_impact"]);
  let point;
  try {
    await pick(mixed);
    await waitText(browser, byTest("import-summary"), /строк 2, без ошибок 1, с ошибками 1/);
    await browser.waitUntil(() => browser.execute(() => window.heldCommands.calls.includes("import_impact")));
    const button = await browser.$('tr[data-testid="import-row"] button[aria-label="Уточнить перевод в строке 2"]');
    await browser.execute(b => b.scrollIntoView({ block: "center", inline: "nearest" }), button);
    await button.moveTo();
    point = await browser.execute(b => {
      const rect = b.getBoundingClientRect();
      return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
    }, button);
  } finally { await browser.execute(() => window.heldCommands.restore()); }
  await waitText(browser, byTest("import-impact"), /Что изменится/);
  assert.equal(await browser.execute(({ x, y }) =>
    document.elementFromPoint(x, y)?.closest("button")?.getAttribute("aria-label"), point), "Уточнить перевод в строке 2");
  await browser.action("pointer").move(point).down().up().perform();
  const transfer = browser.$('//tr[@data-testid="import-row"][contains(., "Учебный перевод")]');
  await transfer.$('select[name="transfer-row-account"]').selectByAttribute("value", "@own");
  await waitText(browser, byTest("import-transfer-source"), /Ваш выбор/);
  for (const [control, summary] of [
    ["statement-restore-preview", /строк 2, без ошибок 2/],
    ["statement-keep-archived", /строк 2, без ошибок 1, с ошибками 1/],
    ["statement-restore-preview", /строк 2, без ошибок 2/],
  ]) {
    await clickControl(browser, await field(control), "Изменить план восстановления");
    await waitText(browser, byTest("import-summary"), summary);
    assert.match(await transfer.getText(), /Свой перевод[\s\S]*Ваш выбор/);
  }
  await clickControl(browser, await field("statement-save"), "Сохранить выписку с уточнением");
  await waitText(browser, byTest("import-done"), /Загружено операций: 2.*восстановлено счетов: 1/);
  const balances = Object.fromEntries((await accounts()).map(a => [a.name, a.balance]));
  assert.deepEqual(balances, { [accountName]: 96500, [reserve]: -5000 });
  const journal = await invoke("list_transactions", { filter: { limit: 10 } });
  assert.equal(journal.total, 5);
  assert.equal(journal.items.find(tx => tx.payee === "Учебный перевод").unpairedOwnTransfer, true);
  const summary = await invoke("period_summary", { from: today, to: today });
  assert.deepEqual([summary.income, summary.expense], [20000, 20500]);
});
