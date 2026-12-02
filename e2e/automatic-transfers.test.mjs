import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { click, clickControl, money, openSection, start, stop, waitText } from "./app.mjs";

test("Выписка автоматически различает своих и людей, сохраняет ручное уточнение при повторе", async () => {
  const { browser, dataDir } = await start(undefined, { homeDefaults: true });
  const id = name => `[data-testid="${name}"]`;
  const field = name => browser.$(id(name));
  const invoke = async (cmd, args = {}) => {
    const result = await browser.executeAsync((name, input, done) => {
      window.__TAURI_INTERNALS__.invoke(name, input).then(value => done({ value }), e => done({ error: String(e) }));
    }, cmd, args);
    assert.equal(result.error, undefined, `${cmd}: ${result.error}`);
    return result.value;
  };
  const dialog = '//*[@role="dialog"]';
  const openFile = async (path, summary) => {
    if (await field("txn-import").isExisting()) await field("txn-import").click();
    else { await field("head-more").click(); await click(browser, "Загрузить выписку"); }
    await browser.execute(p => { window.__ptPick = [p]; }, path);
    await click(browser, "Выбрать файл", dialog);
    await waitText(browser, id("import-summary"), summary);
  };
  const closePreview = () => click(browser, "Закрыть", dialog);
  const commit = async expected => {
    await clickControl(browser, await field("statement-save"), "Загрузить выписку");
    await waitText(browser, id("import-done"), new RegExp(`Загружено операций: ${expected}`));
    await closePreview();
  };
  const accounts = () => invoke("list_accounts", { includeArchived: false });
  const report = (today) => invoke("period_summary", { from: today, to: today });
  const ledger = () => invoke("list_transactions", { filter: { limit: 50 } });
  const checkState = async (day, a, b, count, income, expense) => {
    assert.deepEqual(Object.fromEntries((await accounts()).map(row => [row.name, row.balance])), {
      "Учебная карта": a, "Учебный резерв": b,
    });
    await waitText(browser, id("txn-count"), new RegExp(`Показано ${count} из ${count}\\b`));
    for (const [kind, sum] of [["income", income], ["expense", expense]]) {
      await waitText(browser, id(`txn-flow-${kind}`), new RegExp("^" + money(`${sum / 100} ₽`).source + "$"));
    }
    const summary = await report(day);
    assert.deepEqual([summary.income, summary.expense], [income, expense]);
    const page = await ledger();
    assert.equal(page.total, count);
    return page.items;
  };
  try {
    await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
    const { today } = await invoke("app_info");
    const date = today.split("-").reverse().join(".");
    await invoke("finish_onboarding", { setup: { baseCurrency: "RUB", defaultCategories: true, accounts: [] } });
    await browser.refresh();
    await openSection(browser, "Операции");
    const named = join(dataDir, "Счета и переводы.csv");
    const cardOnly = join(dataDir, "Старый формат.csv");
    const rows = [
      ["Учебная карта", "*1001", "-300", "Между своими счетами"],
      ["Учебный резерв", "*1002", "300", "Между своими счетами"],
      ["Учебная карта", "*1001", "-300", "Учебный получатель"],
      ["Учебный резерв", "*1002", "300", "Учебный отправитель"],
      ["Учебная карта", "*1001", "-90", "Перевод самому себе"],
    ];
    await writeFile(named, [
      "Имя счёта;Номер карты;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике",
      ...rows.map(([account, card, amount, payee]) => `${account};${card};${date} 12:00:00;${amount};RUB;Ок;Переводы;${payee};Да`),
    ].join("\n"));
    await writeFile(cardOnly, [
      "Дата операции;Номер карты;Статус;Сумма операции;Валюта операции;Сумма платежа;Валюта платежа;Категория;Описание",
      `${date} 14:00:00;*1002;OK;45;RUB;45;RUB;Переводы;Пополнение по СБП`,
      `${date} 15:00:00;*1001;OK;-12;RUB;-12;RUB;Переводы;Перевод между своими картами`,
    ].join("\n"));

    await openFile(named, /строк 5, без ошибок 5/);
    assert.equal(await browser.$('[name="importSelfAccount"]').isExisting(), false);
    assert.ok(await field("statement-save").isEnabled());
    await closePreview();
    assert.equal((await accounts()).length, 0);
    assert.equal((await ledger()).total, 0);

    await openFile(named, /строк 5, без ошибок 5/);
    await commit(4);
    const imported = await checkState(today, -69000, 60000, 4, 30000, 30000);
    const pair = imported.find(row => row.type === "transfer");
    assert.deepEqual([pair.accountName, pair.toAccountName, pair.amount], ["Учебная карта", "Учебный резерв", 30000]);
    assert.equal(imported.find(row => row.payee === "Учебный получатель").type, "expense");
    assert.equal(imported.find(row => row.payee === "Учебный отправитель").type, "income");
    assert.equal(imported.find(row => row.amount === 9000).unpairedOwnTransfer, true);
    await field("txn-without-own-transfers").click();
    await waitText(browser, id("txn-flow-income"), money("600 ₽"));
    await waitText(browser, id("txn-flow-expense"), money("690 ₽"));
    await waitText(browser, id("txn-count"), /Показано 4 из 4/);
    await field("txn-without-own-transfers").click();
    await waitText(browser, id("txn-flow-expense"), money("300 ₽"));
    await openFile(named, /уже загружено раньше 5/);
    await closePreview();
    assert.deepEqual((await ledger()).items, imported);

    await openFile(cardOnly, /строк 2, без ошибок 2/);
    const sbpRow = browser.$('//tr[@data-testid="import-row"][contains(., "Пополнение по СБП")]');
    assert.match(await sbpRow.getText(), /Доход/);
    await clickControl(browser, await sbpRow.$("button=Уточнить перевод"), "Уточнить перевод");
    await sbpRow.$('select[name="transfer-row-account"]').selectByAttribute("value", "@own");
    await waitText(browser, id("import-transfer-source"), /Ваш выбор/);
    await commit(2);
    const corrected = await checkState(today, -70200, 64500, 6, 30000, 30000);
    assert.equal(corrected.find(row => row.amount === 4500).unpairedOwnTransfer, true);
    assert.equal(corrected.find(row => row.amount === 1200).unpairedOwnTransfer, true);
    await openFile(cardOnly, /уже загружено раньше 2/);
    await closePreview();
    assert.deepEqual((await ledger()).items, corrected);

    const sbp = browser.$('//tr[@data-testid="txn-row"][contains(., "Пополнение по СБП")]');
    await sbp.click({ button: "right" });
    await click(browser, "Считать доходом");
    const normal = await checkState(today, -70200, 64500, 6, 34500, 30000);
    assert.equal(normal.find(row => row.amount === 4500).unpairedOwnTransfer, false);
    await openFile(cardOnly, /уже загружено раньше 2/);
    await closePreview();
    assert.deepEqual((await ledger()).items, normal);
  } finally {
    await stop(browser);
  }
});
