import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";

const uid = n => "019a0000-0000-7000-8000-" + String(n).padStart(12, "0");
const card = "Учебная карта Рубин";
const reserve = "Учебный резерв 048";
const balances = { [card]: 1973456, "Учебные наличные": 43211, "Учебный доллар": 5775 };
const withReserve = { ...balances, [reserve]: 46000 };
const period = { from: "2026-11-10", to: "2026-12-09" };
const header = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория по-умолчанию;Ваша категория;Описание;Учёт в аналитике";
const statement = (...rows) => [header, ...rows.map(row => row.join(";"))].join("\r\n");
const enrichCsv = statement([card, "13.11.2026", "-234,56", "RUB", "Ок", "Учебные услуги", "", "Перевод учебному получателю", "Да"]);
const reserveCsv = statement(
  [reserve, "19.11.2026", "+600,00", "RUB", "Ок", "Переводы", "Гонорар", "Учебная оплата", "Да"],
  [reserve, "20.11.2026", "-50,00", "RUB", "Ок", "Переводы", "", "Учебный получатель", "Да"],
  [reserve, "21.11.2026", "-90,00", "RUB", "Ок", "Общепит", "", "Учебное кафе", "Нет"],
);

// Compare the actual visible amounts (including their signs) with independently calculated kopecks.
function rub(amount, signed = false) {
  const magnitude = Math.abs(amount);
  const units = String(Math.floor(magnitude / 100)).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  const cents = magnitude % 100;
  return (amount < 0 ? "−" : signed && amount > 0 ? "+" : "") + units +
    (cents ? "," + String(cents).padStart(2, "0") : "") + " ₽";
}

export async function runFeatures({ phase, browser, cmd, helpers, evidence, scratch, report, event }) {
  assert.ok(["features", "reopen"].includes(phase));
  const { openSection, click, clickControl, waitText, money } = helpers;
  const field = name => browser.$('[data-testid="' + name + '"]');
  const wait = (id, re) => waitText(browser, '[data-testid="' + id + '"]', re, 12000);
  const press = async id => clickControl(browser, await field(id), id);
  const shot = name => browser.saveScreenshot(join(evidence, phase + "-" + name + ".png"));
  const row = day => browser.$('//tr[@data-testid="txn-row"][td[@class="date" and normalize-space()="' + day + '.11.2026"]]');
  const state = async () => {
    const accounts = await cmd("list_accounts", { includeArchived: true });
    const { items, total } = await cmd("list_transactions", { filter: { limit: 100 } });
    const rows = items.map(t => [t.id, t.date, t.type, t.accountId, t.amount, t.toAccountId, t.toAmount, t.refundOf])
      .sort((a, b) => a[0].localeCompare(b[0]));
    assert.equal(rows.length, total);
    return { balances: Object.fromEntries(accounts.map(a => [a.name, a.balance])), rows };
  };
  async function checkState(expectedBalances, count) {
    const observed = await state();
    assert.deepEqual(observed.balances, expectedBalances);
    assert.equal(observed.rows.length, count);
    for (let i = 101; i <= 107; i++) assert.ok(observed.rows.some(r => r[0] === uid(i)));
    return observed;
  }
  async function toggle(id, on) {
    await field(id).waitForDisplayed({ timeout: 12000 });
    if (await field(id).getAttribute("aria-checked") !== String(on)) await press(id);
    await browser.waitUntil(async () => (await field(id).getAttribute("aria-checked")) === String(on));
  }
  async function flows(screen, income, expense, label) {
    const observed = {};
    const expected = { income, expense, net: income - expense };
    for (const [key, amount] of Object.entries(expected)) {
      observed[key] = await wait(screen + "-flow-" + key,
        new RegExp("^" + money(rub(amount, key === "net")).source + "$"));
    }
    event(label, { screen, expectedMinor: expected, observed });
  }
  async function visible(count) {
    await wait("txn-count", new RegExp("Показано " + count + " из " + count + "(?!\\d)"));
    const list = await browser.execute(() => Array.from(document.querySelectorAll('tr[data-testid="txn-row"]'),
      tr => [tr.querySelector("td.date").innerText, tr.querySelector("td.num").innerText]));
    assert.equal(list.length, count);
    assert.equal(new Set(list.map(r => r[0])).size, count, "Каждая из учебных операций имеет свой календарный день");
    return list;
  }
  async function selectDates(from, to) {
    for (const [id, value] of [["home-bank-from", from], ["home-bank-to", to]]) {
      await field(id).waitForDisplayed();
      await browser.execute((el, date) => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, date);
        el.dispatchEvent(new Event("input", { bubbles: true }));
        el.dispatchEvent(new Event("change", { bubbles: true }));
      }, await field(id), value);
      assert.equal(await field(id).getValue(), value);
    }
  }
  async function pick(path) {
    await openSection(browser, "Операции");
    if (await field("txn-import").isExisting()) await press("txn-import");
    else {
      await press("head-more");
      await click(browser, "Загрузить выписку");
    }
    await browser.execute(file => { window.__ptPick = [file]; }, path);
    await click(browser, "Выбрать файл");
    await wait("import-bank", /Т-Банк/);
  }
  async function saveImport(label, added, metadata) {
    await wait("statement-save", new RegExp("^" + label + "$"));
    await press("statement-save");
    const summary = await wait("import-done", new RegExp("Загружено операций: " + added + "(?!\\d)"));
    assert.ok(summary.includes("строк с банковской аналитикой: " + metadata), summary);
    event(label, { observed: summary, nativeFilePicker: "Путь к учебному CSV подставлен вместо системного выбора" });
    await click(browser, "Закрыть", '//*[@role="dialog"]');
  }
  async function homeScope(accountId = "", from = period.from, to = period.to) {
    await openSection(browser, "Главная");
    await toggle("home-bank-mode", true);
    await field("home-bank-account").selectByAttribute("value", accountId);
    await selectDates(from, to);
  }
  async function rowDecision(day, expected, reset = false) {
    const parent = row(day);
    const target = parent.$('[data-testid="txn-analytics-toggle"]');
    await target.waitForExist();
    assert.equal(await target.getAttribute("aria-pressed"), String(expected));
    if (reset) await clickControl(browser, await parent.$('[data-testid="txn-analytics-reset"]'), "По умолчанию");
    else await clickControl(browser, await target, "Учитывать операцию в аналитике");
    await browser.waitUntil(async () => (await row(day).$('[data-testid="txn-analytics-toggle"]').getAttribute("aria-pressed")) !== String(expected));
  }
  async function ordinarySummary(income, expense) {
    const summary = await cmd("period_summary", period);
    assert.deepEqual([summary.income, summary.expense], [income, expense]);
    return { income: summary.income, expense: summary.expense };
  }

  if (phase === "features") {
    const original = await checkState(balances, 7);
    const legacyPath = join(scratch, "учебная-покупка-13-ноября.csv");
    const freshPath = join(scratch, "учебный-резерв-три-строки.csv");
    await writeFile(legacyPath, enrichCsv, "utf8");
    await writeFile(freshPath, reserveCsv, "utf8");
    await pick(legacyPath);
    await wait("import-summary", /уже загружено раньше 1/);
    await shot("enrich-preview");
    await saveImport("Обновить банковскую аналитику", 0, 1);
    assert.deepEqual(await state(), original, "Обогащение существующей покупки не создаёт движение денег");
    await pick(freshPath);
    await wait("import-summary", /строк 3, без ошибок 3/);
    await wait("import-planned-accounts", /Учебный резерв 048/);
    assert.deepEqual(await state(), original, "Предпросмотр не создаёт счёт и операции");
    await shot("new-account-preview");
    await saveImport("Загрузить 3", 3, 3);
    const loaded = await checkState(withReserve, 10);
    assert.deepEqual(loaded.rows.filter(r => original.rows.some(p => p[0] === r[0])), original.rows);
    report.ledgerAfterImport = loaded;
    await pick(freshPath);
    const repeated = await wait("import-summary", /уже загружено раньше 3/);
    assert.equal(await field("statement-save").isExisting(), false);
    await click(browser, "Закрыть", '//*[@role="dialog"]');
    assert.deepEqual(await state(), loaded);
    event("Повтор файла распознан, все исходные ID, суммы и остатки сверены", { repeated, balances: loaded.balances });

    await homeScope();
    await toggle("home-bank-without-transfers", false);
    await flows("home", 60000, 25000, "Все счета, все банковские категории");
    await toggle("home-bank-without-transfers", true);
    await flows("home", 60000, 20000, "Все счета без банковской категории Переводы");
    await shot("home-bank");
    await press("home-period-operations");
    await flows("txn", 60000, 20000, "Переход с Главной передал режим банковской аналитики и период");
    const allRows = await visible(10);
    assert.equal(await field("txn-bank-without-transfers").getAttribute("aria-checked"), "true");
    assert.match(await row(19).getText(), /Гонорар/);
    assert.match(await row(20).getText(), /перевод вне итога/);
    assert.match(await row(21).getText(), /выключен учёт в аналитике/);
    await toggle("txn-bank-without-transfers", false);
    await flows("txn", 60000, 25000, "Банковская категория Переводы включена в журнале");
    assert.deepEqual(await visible(10), allRows);
    await toggle("txn-bank-mode", false);
    for (const [without, income, expense] of [[true,183456,61039],[false,313456,191039]]) {
      await toggle("txn-without-own-transfers", without);
      await flows("txn", income, expense, without ? "Обычный учёт без своих переводов" : "Обычный учёт со своими переводами");
      assert.deepEqual(await visible(10), allRows);
    }
    const ordinary = await ordinarySummary(183456, 61039);
    await homeScope(uid(1), "2026-11-13", "2026-11-13");
    await flows("home", 0, 20000, "13 ноября, карта Рубин: расход 234,56 ₽ за вычетом возврата 34,56 ₽");
    await press("home-period-operations");
    await flows("txn", 0, 20000, "На дату покупки банк учитывает чистый расход");
    const purchase = await visible(1);
    assert.match(purchase[0][0], /13\.11\.2026/);
    assert.match(purchase[0][1], /−234,56/);
    await shot("purchase-date");
    await rowDecision(13, true);
    await flows("txn", 0, 0, "Исключение покупки убрало её и связанный возврат из итогов");
    await ordinarySummary(183456, 41039);
    assert.deepEqual(await visible(1), purchase);
    assert.deepEqual(await state(), loaded);
    await rowDecision(13, false, true);
    await flows("txn", 0, 20000, "Сброс решения вернул правила из выписки");
    await ordinarySummary(ordinary.income, ordinary.expense);
    await homeScope(uid(1), "2026-11-14", "2026-11-14");
    await flows("home", 0, 0, "14 ноября, карта Рубин: день зачисления возврата");
    await press("home-period-operations");
    await flows("txn", 0, 0, "В день зачисления возврат не стал отдельным доходом");
    const refund = await visible(1);
    assert.match(refund[0][0], /14\.11\.2026/);
    assert.match(refund[0][1], /\+34,56/);
    assert.match(await row(14).getText(), /Возврат к покупке от 13\.11\.2026/);
    await shot("refund-date");
    event("Даты видимых строк выписки и физические суммы", { purchase, refund });
    const account = (await cmd("list_accounts", { includeArchived: false })).find(a => a.name === reserve);
    assert.ok(account);
    await homeScope(account.id);
    await flows("home", 60000, 0, "Один новый счёт: категория Гонорар учтена, Переводы и Нет исключены");
    await press("home-period-operations");
    await flows("txn", 60000, 0, "Один счёт в журнале до личного решения");
    const reserveRows = await visible(3);
    await rowDecision(21, false);
    await flows("txn", 60000, 9000, "Пользователь включил строку с исходным Нет");
    assert.deepEqual(await visible(3), reserveRows);
    assert.match(await row(21).getText(), /учёт включён вручную/);
    await shot("manual-inclusion");
    await ordinarySummary(183456, 61039);
    assert.deepEqual(await state(), loaded);
    event("Личное решение и два переключателя Главной оставлены для проверки после выхода", { persisted: ["home_bank_mode", "home_bank_without_transfers", "учёт строки 21 ноября"] });
    return;
  }

  const loaded = await checkState(withReserve, 10);
  const { readFile } = await import("node:fs/promises");
  const previous = JSON.parse(await readFile(join(evidence, "features.json"), "utf8"));
  assert.deepEqual(loaded, previous.ledgerAfterImport, "После закрытия и повторного открытия сохранились ID, денежные поля и остатки");
  await openSection(browser, "Главная");
  await field("home-bank-mode").waitForDisplayed();
  await field("home-bank-without-transfers").waitForDisplayed();
  for (const id of ["home-bank-mode", "home-bank-without-transfers"]) assert.equal(await field(id).getAttribute("aria-checked"), "true");
  await selectDates(period.from, period.to);
  await flows("home", 60000, 29000, "После перезапуска учтены расход по покупке и личное решение");
  await press("home-period-operations");
  await flows("txn", 60000, 29000, "После перезапуска журнал и Главная совпадают");
  const unchanged = await visible(10);
  assert.match(await row(21).getText(), /учёт включён вручную/);
  await rowDecision(21, true, true);
  await flows("txn", 60000, 20000, "По умолчанию: банковский флаг Нет снова действует");
  assert.match(await row(21).getText(), /выключен учёт в аналитике/);
  assert.deepEqual(await visible(10), unchanged);
  await ordinarySummary(183456, 61039);
  assert.deepEqual(await state(), loaded);
  await shot("restored-defaults");
  event("Сброс пользовательского выбора подтвердил исходные банковские правила; остатки и все десять записей сохранились", { balances: loaded.balances, visible: unchanged });
}
