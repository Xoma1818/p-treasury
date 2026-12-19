import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { click, clickControl, money, openSection, selectValue, start, stop, waitText } from "./app.mjs";

test("Счета из выписки и банковские итоги на Главной и в журнале", async () => {
  const { browser, dataDir } = await start(undefined, { homeDefaults: true });
  const field = name => browser.$(`[data-testid="${name}"]`);
  const toggleHomeTransfers = async () =>
    clickControl(browser, await field("home-bank-without-transfers"), "Без переводов на Главной");
  const invoke = (cmd, args = {}) => browser.executeAsync((command, input, done) => {
    window.__TAURI_INTERNALS__.invoke(command, input).then(done, error => done({ error: String(error) }));
  }, cmd, args);
  const totals = async (page, income, expense, net) => {
    for (const [kind, value] of [["income", income], ["expense", expense], ["net", net]]) {
      await waitText(browser, `[data-testid="${page}-flow-${kind}"]`, new RegExp("^" + money(value + " ₽").source + "$"));
    }
  };
  try {
    await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
    const { today } = await invoke("app_info");
    const date = today.split("-").reverse().join(".");
    await invoke("finish_onboarding", { setup: { baseCurrency: "RUB", defaultCategories: true, accounts: [] } });
    await browser.refresh();
    await openSection(browser, "Операции");
    const path = join(dataDir, "три-учебных-счёта.csv");
    const rows = [
      ["Основная", "-125,30", "Продукты", "", "Учебный магазин", "Да"],
      ["Основная", "-50,00", "Переводы", "", "Ирина А.", "Да"],
      ["Основная", "+600,00", "Переводы", "Гонорар", "Учебная оплата", "Да"],
      ["Основная", "-90,00", "Общепит", "", "Учебное кафе", "Нет"],
      ["Запасная", "+20,00", "Доход", "", "Учебный доход", "Да"],
      ["Дорожная", "-30,00", "Транспорт", "", "Учебная поездка", "Да"],
    ];
    await writeFile(path, [
      "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория по-умолчанию;Ваша категория;Описание;Учёт в аналитике",
      ...rows.map(([account, value, category, ownCategory, payee, analytics]) =>
        [account, date, value, "RUB", "Ок", category, ownCategory, payee, analytics].join(";")),
    ].join("\n"), "utf8");
    const accounts = () => invoke("list_accounts", { includeArchived: false });
    const pickFile = async () => {
      if (await field("txn-import").isExisting()) await field("txn-import").click();
      else { await field("head-more").click(); await click(browser, "Загрузить выписку"); }
      await browser.execute(p => { window.__ptPick = [p]; }, path);
      await click(browser, "Выбрать файл");
      await field("import-summary").waitForDisplayed();
    };
    await pickFile();
    const plan = await field("import-planned-accounts").getText();
    for (const name of ["Основная", "Запасная", "Дорожная"]) assert.ok(plan.includes(name));
    assert.equal((await accounts()).length, 0);
    await click(browser, "Загрузить 6");
    await field("import-done").waitForDisplayed();
    await click(browser, "Закрыть", '//*[@role="dialog"]');
    const imported = await accounts();
    assert.equal(imported.length, 3);
    const card = imported.find(a => a.name === "Основная");
    assert.equal(card.balance, 33470);
    await pickFile();
    await waitText(browser, '[data-testid="import-summary"]', /уже загружено раньше 6/);
    await browser.keys("Escape");

    await openSection(browser, "Главная");
    await field("home-bank-mode").click();
    await totals("home", "620", "205,30", "+414,70");
    await toggleHomeTransfers();
    await totals("home", "620", "155,30", "+464,70");
    await field("home-period-operations").click();
    await totals("txn", "620", "155,30", "+464,70");
    await waitText(browser, '[data-testid="txn-count"]', /Показано 6 из 6/);
    const rowAmounts = () => browser.execute(() =>
      Array.from(document.querySelectorAll('[data-testid="txn-row"] td.num'), el => el.textContent.trim()));
    const before = await rowAmounts();
    assert.equal(new Set(before).size, 6);
    await field("txn-bank-without-transfers").click();
    await totals("txn", "620", "205,30", "+414,70");
    assert.deepEqual(await rowAmounts(), before);
    await waitText(browser, '[data-testid="txn-count"]', /Показано 6 из 6/);

    const changePeople = async (screen, expected) => {
      await field(screen + "-bank-settings").click();
      const toggle = field("bank-transfer-toPeople");
      await toggle.waitForDisplayed();
      assert.equal(await toggle.getAttribute("aria-checked"), String(expected));
      await toggle.click();
      await field("bank-transfer-apply").click();
      await field("bank-transfer-apply").waitForExist({ reverse: true });
    };
    await changePeople("txn", true);
    await totals("txn", "620", "155,30", "+464,70");
    await waitText(browser, ".txn-table", /исключён в настройках операций/);
    assert.deepEqual(await rowAmounts(), before);
    assert.deepEqual(await accounts(), imported);
    await openSection(browser, "Главная");
    await toggleHomeTransfers();
    await totals("home", "620", "155,30", "+464,70");
    await changePeople("home", false);
    await totals("home", "620", "205,30", "+414,70");
    await selectValue(browser, await field("home-bank-account"), card.id);
    await totals("home", "600", "175,30", "+424,70");
    await toggleHomeTransfers();
    await totals("home", "600", "125,30", "+474,70");
    // В кольце та же банковская сумма. Перевод и исключённая покупка не
    // создают секторов, возврат из журнала сохраняет счёт и тип графика.
    const graph = '[data-testid="home-days"]';
    const changeGraph = async name => clickControl(browser, await browser.$(graph + ' button[aria-label="' + name + '"]'), name);
    await changeGraph("Категории");
    await waitText(browser, graph + " .ps-list", /Продукты/);
    await browser.waitUntil(async () => (await browser.$$(graph + " .ps-list button")).length === 1);
    await waitText(browser, graph + " .ps-amount", money("125,30 ₽"));
    await clickControl(browser, await browser.$(graph + " .ps-list button"), "Расходы по категории из выписки");
    await waitText(browser, '[data-testid="chip-bank-category"]', /Продукты/);
    await totals("txn", "0", "125,30", "−125,30");
    await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
    await openSection(browser, "Главная");
    await waitText(browser, graph + " .ps-list", /Продукты/);
    assert.equal(await field("home-bank-account").getValue(), card.id);
    await changeGraph("Линии");
    // С графика на выбранном счёте должны перейти дата, режим и исключение переводов.
    const day = await browser.$(graph + ' .ps-days button[data-date="' + today + '"]');
    await clickControl(browser, day, "День операции на графике");
    await totals("txn", "600", "125,30", "+474,70");
    assert.equal(await browser.$('[name="dateFrom"]').getValue(), today);
    assert.equal(await browser.$('[name="dateTo"]').getValue(), today);
    assert.equal(await field("txn-bank-mode").getAttribute("aria-checked"), "true");
    const count = () => waitText(browser, '[data-testid="txn-count"]', /Показано 4 из 4/);
    await count();
    assert.equal(await field("txn-bank-without-transfers").getAttribute("aria-checked"), "true");
    await waitText(browser, ".txn-table", /Гонорар/);
    await field("txn-bank-without-transfers").click();
    await totals("txn", "600", "175,30", "+424,70");
    await count();
    const purchase = browser.$('//tr[@data-testid="txn-row"][.//*[@data-testid="txn-bank-note" and contains(., "Продукты")]]');
    const includePurchase = purchase.$('[data-testid="txn-analytics-toggle"]');
    const report = () => invoke("period_summary", { from: today, to: today });
    const budget = () => invoke("get_budget", { month: today.slice(0, 7) });
    const originalReport = await report();
    const originalBudget = await budget();
    assert.equal(await includePurchase.getAttribute("aria-pressed"), "true");
    await clickControl(browser, await includePurchase, "Не учитывать покупку");
    await totals("txn", "600", "50", "+550");
    await count();
    assert.equal(await includePurchase.getAttribute("aria-pressed"), "false");
    assert.equal((await report()).expense, originalReport.expense - 12530);
    assert.equal((await budget()).actualExpense, originalBudget.actualExpense - 12530);
    assert.deepEqual(await accounts(), imported);
    await clickControl(browser, await purchase.$('[data-testid="txn-analytics-reset"]'), "Вернуть учёт покупки");
    await totals("txn", "600", "175,30", "+424,70");
    assert.deepEqual(await report(), originalReport);
    assert.deepEqual(await budget(), originalBudget);
    assert.deepEqual(await accounts(), imported);
  } finally {
    await stop(browser);
  }
});
