// 0.22 «Понятные цифры»: «Как посчитано» у плиток Главной, сопоставление строк
// выписки с записанными вручную покупками, разбор сомнительных совпадений и
// история импорта с отменой. Окно выбора файла не нажимается: путь
// подкладывается в window.__ptPick.
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { start, stop, openSection, openSettings, onboard, click, clickControl, choose, fill, save, setDate, waitText, waitCount } from "./app.mjs";

const fixtures = join(import.meta.dirname, "..", "crates/core/testdata");
const dialog = '//*[@role="dialog"]';

let browser;
const pick = (...paths) => browser.execute((p) => (window.__ptPick = p), paths);
const invoke = async (command, args = {}) => {
  const result = await browser.executeAsync((cmd, input, done) => {
    window.__TAURI_INTERNALS__.invoke(cmd, input).then((value) => done({ value }), (error) => done({ error: String(error) }));
  }, command, args);
  assert.equal(result.error, undefined, `${command}: ${result.error}`);
  return result.value;
};

let card;
const localDay = () => browser.execute(() => {
  const now = new Date();
  return [now.getFullYear(), String(now.getMonth() + 1).padStart(2, "0"), String(now.getDate()).padStart(2, "0")].join("-");
});

async function recordHomeExpense(day, amount, payee, category) {
  await click(browser, "+ Расход");
  await (await browser.$('[role="dialog"] select[name="account"]')).selectByAttribute("value", card);
  await setDate(browser, "date", day);
  await fill(browser, "amount", amount);
  await fill(browser, "payee", payee);
  await choose(browser, "category", category);
  await save(browser);
}

before(async () => {
  ({ browser } = await start());
  await onboard(browser, [{ name: "Карта", balance: "100000" }]);
  card = (await invoke("list_accounts", { includeArchived: false })).find((a) => a.name === "Карта").id;
  const cats = await invoke("list_categories", { includeArchived: false });
  const cat = (name) => cats.find((c) => c.name === name).id;
  const add = (date, amount, category, payee, note = null) =>
    invoke("create_transaction", {
      input: { type: "expense", date, accountId: card, amount, categoryId: cat(category), toAccountId: null, toAmount: null, payee, note },
      eventId: null,
    });
  // Выписка tbank.csv: «Пятерочка» 1 053,77 за 20.10, Steam 1 200 за 18.10.
  await add("2026-10-19", 105_377, "Питание", "Питание", "на неделю");
  // Две записи по 1 200 рядом с Steam: какая из них — неясно, спросим.
  await add("2026-10-17", 120_000, "Досуг", "Игра");
  await add("2026-10-19", 120_000, "Досуг", "Игра другу");
});
after(async () => {
  await stop(browser);
});

test("строка выписки узнаёт ручную запись, сомнительная — ждёт подтверждения", async () => {
  await openSettings(browser, "data");
  await click(browser, "Импорт выписки или CSV");
  await browser.$('[role="dialog"][aria-modal="true"]').waitForDisplayed();
  await browser.keys(["Control", "k"]);
  assert.equal(await browser.$('[data-testid="palette"]').isExisting(), false);
  await browser.keys(["Control", "1"]);
  assert.ok(await browser.$('[role="dialog"][aria-modal="true"]').isDisplayed());
  assert.ok(await browser.execute(() => Boolean(document.activeElement?.closest('[role="dialog"]'))));
  await pick(join(fixtures, "tbank.csv"));
  await click(browser, "Выбрать файл", dialog);
  await choose(browser, "importAccount", "Карта (₽)");
  await waitText(browser, '[data-testid="import-summary"]', /свяжутся с вашими записями 1, возможные совпадения 1/);
  await waitCount(browser, '[data-testid="import-row"][data-linked="1"]', 1);
  assert.equal(await browser.$('[data-testid="statement-save"]').isExisting(), false, "без решения запись недоступна");
  const before = await invoke("list_transactions", { filter: { accountId: card, types: ["expense"], limit: 100 } });
  assert.equal(before.items.filter((t) => t.amount === 120_000).length, 2);

  // Первый нерешённый случай доступен даже из фильтра, который скрывает его строку.
  await browser.$('select[name="importRowFilter"]').selectByAttribute("value", "link");
  await click(browser, "Разобрать 1 строку", dialog);
  await waitText(browser, '.statement-review', /Игра другу/);
  await browser.$('input[name="statement-choice"][value="skip"]').click();
  await click(browser, "К итогу", dialog);
  await waitText(browser, '[data-testid="statement-totals"]', /Пропустить\s*1/);
  const revisit = await browser.$('select[name="statementReviewLine"]');
  await revisit.selectByIndex(1);
  const id = before.items.find((t) => t.payee === "Игра").id;
  await browser.$(`input[name="statement-choice"][value="link:${id}"]`).click();
  await click(browser, "К итогу", dialog);
  await waitText(browser, '[data-testid="statement-totals"]', /Связать\s*2/);
  await click(browser, "Загрузить 2 и связать 2", dialog);
  await waitText(browser, '[data-testid="import-done"]', /Загружено операций: 2, связано с вашими записями: 2/);
  await browser.keys("Escape");

  // Своя запись с заметкой осталась, покупка не задвоилась.
  const page = await invoke("list_transactions", { filter: { accountId: card, types: ["expense"], limit: 100 } });
  assert.equal(page.items.filter((t) => t.amount === 105_377).length, 1);
  assert.equal(page.items.find((t) => t.amount === 105_377).note, "на неделю");
  assert.equal(page.items.filter((t) => t.amount === 120_000).length, 2, "Steam связан с одной из двух записей");
});

test("история импорта: счётчики и отмена импорта целиком", async () => {
  await click(browser, "История импорта");
  await waitCount(browser, '[data-testid="history-row"]', 1);
  await waitText(browser, '[data-testid="history-row"]', /tbank\.csv\s*выписка Т-Банк\s*2\s*2\s*0\s*Операции/);
  await (await browser.$('[data-testid="history-undo"]')).click();
  await waitText(browser, '[data-testid="history-confirm"]', /все операции этого импорта: 2\?/);
  await (await browser.$('[data-testid="history-undo-yes"]')).click();
  await waitText(browser, '[data-testid="history-row"]', /отменён/);
  await browser.keys("Escape");
  const page = await invoke("list_transactions", { filter: { accountId: card, limit: 100 } });
  assert.deepEqual(page.items.map((t) => t.amount).sort(), [105_377, 120_000, 120_000].sort(), "остались только ручные записи");
});

test("«Как посчитано»: расходы месяца раскладываются по категориям ровно в итог плитки", async () => {
  await openSection(browser, "Главная");
  const day = await localDay();
  await recordHomeExpense(day, "500", "Рынки", "Питание");
  // В октябре 2026 года в этом бюджете уже есть три ручные записи на 3 453,77 ₽.
  const expected = day.startsWith("2026-10-") ? /^\s*3\s953,77\s₽\s*$/ : /^\s*500\s₽\s*$/;
  const tile = '[data-testid="explain-expense"]';
  await waitText(browser, tile, expected);
  // После сохранения у нижнего края окна кнопку может закрывать «Отменить».
  await clickControl(browser, await browser.$(tile), "Расходы месяца на Главной");
  await waitText(browser, '[data-testid="explain-total"]', expected);
  await waitText(browser, '[data-testid="explain"]', /Питание/);
  await browser.keys("Escape");

  await clickControl(browser, await browser.$('[data-testid="explain-balance"]'), "Общий баланс");
  await waitText(browser, '[data-testid="explain-row"]', /Карта/);
  await browser.keys("Escape");
});

test("«Состояние данных» и курсы в «Как посчитано»: копия, курсы, операции без категории", async () => {
  await openSection(browser, "Главная");
  const day = await localDay();
  const { start: dateFrom, end: dateTo } = await invoke("month_of", { date: day });
  const filter = { dateFrom, dateTo, quick: ["uncategorized"], limit: 1 };
  const before = await invoke("list_transactions", { filter });
  const uncategorized = '[data-testid="data-status-row"][data-key="uncategorized"]';
  await waitText(browser, uncategorized, new RegExp(`Без категории в этом месяце: ${before.total || "нет"}`));
  const usd = await invoke("create_account", {
    input: { name: "Доллары", type: "debit", currencyCode: "USD", openingBalance: 10_000, openingDate: day, creditLimit: null, includeInTotal: true },
  });
  assert.ok(usd);
  await invoke("set_rate", { date: day, from: "USD", to: "RUB", rate: "90" });
  // Запись из формы обновляет уже открытую Главную тем же путём, что и у пользователя.
  await recordHomeExpense(day, "70", "Неразобранное", "Прочие расходы");
  const page = await invoke("list_transactions", { filter });
  assert.equal(page.total, before.total + 1);

  await waitCount(browser, '[data-testid="data-status-row"]', 3, 10000);
  await waitText(browser, uncategorized, new RegExp(`Без категории в этом месяце: ${page.total}\\b`));
  await waitText(browser, '[data-testid="data-status-row"][data-key="rates"]', /Курс/);
  assert.equal(await (await browser.$('[data-testid="data-status-row"][data-key="rates"]')).getAttribute("data-level"), "ok");
  await waitText(browser, '[data-testid="data-status-row"][data-key="backup"]', /Копия/);

  // «Как посчитано» у баланса называет курс, которым пересчитан долларовый счёт.
  await clickControl(browser, await browser.$('[data-testid="explain-balance"]'), "Общий баланс");
  await waitText(browser, '[data-testid="explain-rates"]', /1 \$ = [\d\s,]+ ₽/);
  await browser.keys("Escape");

  // «Разобрать» открывает операции месяца без категории.
  await (await browser.$('//*[@data-key="uncategorized"]//button[normalize-space()="Разобрать"]')).click();
  await browser.waitUntil(() => browser.execute(() => [...document.querySelectorAll('[data-testid="txn-row"]')].some((r) => r.textContent.includes("Неразобранное"))), {
    timeout: 5000,
    timeoutMsg: "в «Без категории» нет операции «Неразобранное»",
  });
  // В отфильтрованном списке нет операций с обычной категорией.
  assert.equal(await browser.execute(() => [...document.querySelectorAll('[data-testid="txn-row"]')].some((r) => r.textContent.includes("Рынки"))), false);
});
