// Сравнение двух любых периодов (Отчёты → «Сравнение»): что стало больше и что меньше, в рублях и в %.
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { openWorkbook } from "./xlsx.mjs";
import { capture } from "./money-budget.mjs";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { start, stop, openSection, onboard, fill, choose, click, save, waitText, money, setDate } from "./app.mjs";

const pad = (n) => String(n).padStart(2, "0");
const now = new Date();
const iso = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const prev = (day) => iso(new Date(now.getFullYear(), now.getMonth() - 1, day));
const cur = iso(new Date(now.getFullYear(), now.getMonth(), 1));
const files = mkdtempSync(join(tmpdir(), "p-treasury-files-"));

let browser;
before(async () => {
  ({ browser } = await start());
  await onboard(browser, [
    { name: "Наличные", balance: "0" },
    { name: "Карта", balance: "100000" },
  ]);
  // Прошлый месяц: продукты 10 000, кафе 4 000, транспорт 2 000.
  // Этот месяц: продукты 12 500 (+25 %), кафе 3 000 (−25 %), транспорта нет, здоровье 1 500 (новое).
  for (const [date, amount, category, payee] of [
    [prev(10), "10000", "Питание", "Пятёрочка"],
    [prev(11), "4000", "Общепит", "Шоколадница"],
    [prev(12), "2000", "Транспорт", ""],
    [cur, "12500", "Питание", "Пятёрочка"],
    [cur, "3000", "Общепит", "Шоколадница"],
    [cur, "1500", "Медицина", ""],
  ]) {
    await click(browser, "+ Расход");
    await fill(browser, "amount", amount);
    await choose(browser, "account", "Карта (₽)");
    await choose(browser, "category", category);
    if (payee) await fill(browser, "payee", payee);
    await setDate(browser, "date", date);
    await save(browser);
  }
});
after(async () => {
  await stop(browser);
});

const row = (name, section = "") => `//*[@data-testid="${section || "compare"}"]//li[@data-testid="cmp-row" and @data-name="${name}"]`;
const names = async (section) => {
  const out = [];
  for (const r of await browser.$$(`[data-testid="${section}"] [data-testid="cmp-row"]`)) out.push(await r.getAttribute("data-name"));
  return out;
};

async function openCompare() {
  await openSection(browser, "Отчёты");
  await click(browser, "Сравнение", '//*[@role="tablist"]');
  await browser.$('[data-testid="compare"]').waitForExist({ timeout: 5000 });
}

test("месяц к прошлому: продукты +2 500 ₽ (+25 %), кафе −25 %, транспорт пропал, здоровье новое", async () => {
  await openCompare();
  await waitText(browser, '[data-testid="cmp-expense"]', money("17 000 ₽"));
  await waitText(browser, '[data-testid="cmp-expense-diff"]', /\+1[\s ]000[\s ]₽ \(\+6 %\)/);
  await waitText(browser, `${row("Питание", "cmp-up")}//*[@data-testid="cmp-diff"]`, money("+2 500 ₽"));
  assert.equal(await browser.$(`${row("Питание")}//*[@data-testid="cmp-percent"]`).getText(), "+25 %");
  assert.match(await browser.$(`${row("Питание")}//*[@data-testid="cmp-a"]`).getText(), money("10 000 ₽"));
  assert.match(await browser.$(`${row("Питание")}//*[@data-testid="cmp-b"]`).getText(), money("12 500 ₽"));
  assert.equal(await browser.$(`${row("Общепит", "cmp-down")}//*[@data-testid="cmp-percent"]`).getText(), "−25 %");
  // Порядок по силе изменения: больше — сверху самое выросшее, меньше — самое упавшее.
  assert.deepEqual(await names("cmp-up"), ["Питание", "Медицина"]);
  assert.deepEqual(await names("cmp-down"), ["Транспорт", "Общепит"]);
  assert.match(await browser.$(row("Медицина")).getText(), /новое/);
  assert.match(await browser.$(row("Транспорт")).getText(), /нет в периоде 2/);
  assert.equal(await browser.$(`${row("Транспорт")}//*[@data-testid="cmp-percent"]`).getText(), "−100 %");
  await waitText(browser, '[data-testid="cmp-presence"]', /Новых позиций: 1, пропало: 1/);
  // Полоски: рост расходов — «хуже», снижение — «лучше».
  assert.match(await browser.$(`${row("Питание")}//*[contains(@class,"dbar")]`).getAttribute("class"), /up worse/);
  assert.match(await browser.$(`${row("Общепит")}//*[contains(@class,"dbar")]`).getAttribute("class"), /down better/);
});

test("по получателям и по счетам", async () => {
  await openCompare();
  await click(browser, "Получатели", '//*[contains(@class,"compare-switches")]');
  await waitText(browser, `${row("Пятёрочка")}//*[@data-testid="cmp-percent"]`, /^\+25 %$/);
  await click(browser, "Счета", '//*[contains(@class,"compare-switches")]');
  await waitText(browser, `${row("Карта")}//*[@data-testid="cmp-diff"]`, money("+1 000 ₽"));
  await click(browser, "Категории", '//*[contains(@class,"compare-switches")]');
});

test("любые периоды: первая половина прошлого месяца против этого", async () => {
  await openCompare();
  await setDate(browser, "cmp1From", prev(1));
  await setDate(browser, "cmp1To", prev(10));
  // В первом периоде только продукты 10 000: кафе стало «новым».
  await waitText(browser, `${row("Общепит")}//*[@data-testid="cmp-percent"]`, /^новое$/);
  await waitText(browser, '[data-testid="cmp-total"]', /Итого: 10[\s ]000[\s ]₽ → 17[\s ]000[\s ]₽/);
  // Готовая пара возвращает «месяц к прошлому».
  await click(browser, "Месяц к прошлому");
  await waitText(browser, `${row("Общепит")}//*[@data-testid="cmp-percent"]`, /^−25 %$/);
});

test("клик по позиции открывает её операции за период 2", async () => {
  await openCompare();
  await browser.$(row("Питание")).waitForExist({ timeout: 5000 });
  await (await browser.$(`${row("Питание")}//button[contains(@class,"cat-link")]`)).click();
  await browser.$('//main//h1[normalize-space()="Операции"]').waitForDisplayed({ timeout: 5000 });
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
});

test("сравнение выгружается в Excel: лист «Сравнение расходов» с суммами числами", async () => {
  await openCompare();
  await browser.$(row("Питание")).waitForExist({ timeout: 5000 });
  const path = join(files, "сравнение.xlsx");
  await browser.execute((p) => (window.__ptPick = p), [path]);
  await click(browser, "Выгрузить", '//*[@data-testid="compare"]');
  await click(browser, "Скачать в Excel", '//*[@data-testid="compare"]');
  await waitText(browser, '[data-testid="export-done"]', /Выгружено: сравнение\.xlsx/);
  const readPart = await openWorkbook(path);
  const workbook = await readPart("workbook");
  assert.deepEqual([...workbook.matchAll(/<sheet name="([^"]+)"/g)].map((m) => m[1]), ["Сравнение расходов"]);
  const sheet = await readPart("worksheets/sheet1");
  assert.match(sheet, /<v>2500<\/v>/, "изменение по продуктам записано числом");
  assert.match(sheet, /<v>0\.25<\/v>/, "и процент тоже");
});

test("исчезнувшая категория и обе суммы открывают свой период, возврат восстанавливает детали", async () => {
  await openCompare();
  await click(browser, "Месяц к прошлому");
  await waitText(browser, row("Транспорт"), /нет в периоде 2/);
  const back = async (target) => {
    await browser.$('[data-testid="back-to-report"]').click();
    await browser.waitUntil(() => browser.$(target).isFocused(), { timeout: 5000 });
  };
  const gone = `${row("Транспорт")}//button[contains(@class,"cat-link")]`;
  await browser.$(gone).click();
  await waitText(browser, '[data-testid="txn-row"]', money("2 000 ₽"));
  assert.equal(await browser.$('[name="dateFrom"]').getValue(), prev(1));
  await back(gone);

  const food = row("Питание");
  const details = `${food}//*[@data-testid="cmp-breakdown"]`;
  await browser.$(`${food}//button[@aria-expanded="false"]`).click();
  await waitText(browser, details, /Средний чек/);
  await waitText(browser, details, money("+2 500 ₽"));
  await browser.$(details).scrollIntoView({ block: "center" });
  await capture(browser, "pulse25-compare");
  for (const [column, price, start] of [["a", "10 000 ₽", prev(1)], ["b", "12 500 ₽", cur]]) {
    const source = `${food}//button[@data-testid="cmp-${column}"]`;
    await browser.$(source).click();
    await waitText(browser, '[data-testid="txn-row"]', money(price));
    assert.equal(await browser.$('[name="dateFrom"]').getValue(), start);
    await back(source);
    await waitText(browser, details, /Число покупок/);
  }
});

test("за одинаковое число дней не заходим в соседний месяц", async () => {
  await openCompare();
  await click(browser, "За одинаковое число дней");
  await waitText(browser, '[data-testid="cmp-equal-days"]', /календарного месяца/);
  assert.equal(await browser.$('[name="cmp1From"]').getValue(), prev(1));
  assert.equal(await browser.$('[name="cmp2From"]').getValue(), iso(new Date(now.getFullYear(), now.getMonth(), 1)));
  const elapsed = Math.min(now.getDate(), new Date(now.getFullYear(), now.getMonth(), 0).getDate());
  await waitText(browser, '[data-testid="cmp-equal-days"]', new RegExp(`— ${elapsed}\\.`));
  assert.equal(await browser.$('[name="cmp1To"]').getValue(), prev(elapsed));
  assert.equal(await browser.$('[name="cmp2To"]').getValue(), iso(new Date(now.getFullYear(), now.getMonth(), elapsed)));
  await click(browser, "Месяц к прошлому");
  await waitText(browser, row("Транспорт"), /нет в периоде 2/);
});

test("из точной строки получателя — в журнал и обратно к тем же периодам и строке", async () => {
  await openSection(browser, "Главная");
  for (const [payee, amount] of [["Полис М15", "1000"], ["Полис М15 копия", "275"]]) {
    await click(browser, "+ Расход");
    await fill(browser, "amount", amount);
    await choose(browser, "account", "Карта (₽)");
    await choose(browser, "category", "Питание");
    await fill(browser, "payee", payee);
    await setDate(browser, "date", cur);
    await save(browser);
  }
  await openCompare();
  await click(browser, "Получатели", '//*[contains(@class,"compare-switches")]');
  await setDate(browser, "cmp1To", prev(15));
  await waitText(browser, `${row("Полис М15")}//*[@data-testid="cmp-b"]`, money("1 000 ₽"));
  const link = `${row("Полис М15")}//button[contains(@class,"cat-link")]`;
  await browser.$(link).click();
  await waitText(browser, '[data-testid="filter-compare-payee"]', /Полис М15/);
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
  await waitText(browser, '[data-testid="txn-row"]', money("1 000 ₽"));
  await browser.$('[data-testid="back-to-report"]').click();
  await browser.waitUntil(() => browser.$(link).isFocused());
  assert.equal(await browser.$('[name="cmp1To"]').getValue(), prev(15));
});
