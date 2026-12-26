// 0.16 «Быстрые победы» на примере данных: карточки «Проверьте» и «Необычно в этом месяце»,
// цвет полос и «к обычному» в Бюджете, выделение и полоса сумм в Операциях, пачка с отменой Ctrl+Z,
// разбитый чек одной строкой, теги и фильтр по тегу, отчёты «По тегу» и «Чистые активы»,
// выключатель «Предупреждать о бюджете». Постановка: docs/product/0.16-quick-wins.md.
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { holdCommands } from "./hold-commands.mjs";
import { start, stop, openSection, openSettings, click, clickControl, fill, choose, save, setDate, waitText, waitContent, waitCount, money, openFilters, openMore } from "./app.mjs";

const pad = (n) => String(n).padStart(2, "0");
const now = new Date();
const iso = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const daysAgo = (n) => new Date(now.getFullYear(), now.getMonth(), now.getDate() - n);
const dialog = '//*[@role="dialog"]';
const checkRow = (kind, text = "") => `//li[@data-testid="check-row" and @data-kind="${kind}"${text ? ` and contains(., "${text}")` : ""}]`;
const yandex = checkRow("price", "Яндекс Плюс");
const keys = (...k) => browser.keys(k);
/** Убрать фокус из полей: Ctrl+Z в поле ввода — отмена набора текста, а не действия. */
const blur = () => browser.execute(() => document.activeElement?.blur());
/** Выбрать пункт списка, в тексте которого есть `text` (подкатегории идут как «Родитель → Имя»). */
async function pickLike(name, text) {
  const value = await browser.execute(
    (n, t) => {
      const sel = document.querySelector(`[role="dialog"] select[name="${n}"]`) ?? document.querySelector(`select[name="${n}"]`);
      return [...sel.options].find((o) => o.value && o.text.includes(t))?.value ?? null;
    },
    name,
    text,
  );
  if (value === null) throw new Error(`В списке ${name} нет пункта с «${text}»`);
  await (await browser.$(`select[name="${name}"]`)).selectByAttribute("value", value);
}
/** Кнопка по XPath: ставим в середину окна, плашку «Отменить» над ней закрываем;
 *  если щелчок всё равно перехвачен, в ошибке видно, чем закрыта кнопка. */
async function press(xpath) {
  const el = await browser.$(xpath);
  await el.waitForExist({ timeout: 5000 });
  const cover = await browser.execute((b) => {
    b.scrollIntoView({ block: "center" });
    const r = b.getBoundingClientRect();
    const top = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
    const bar = top?.closest('[data-testid="undo-bar"]');
    if (bar && !bar.contains(b)) bar.querySelector('button[aria-label="Закрыть"]')?.click();
    return top && !b.contains(top) ? top.outerHTML.slice(0, 200) : null;
  }, el);
  try {
    await el.click();
  } catch (e) {
    throw new Error(`${e.message}; сверху: ${cover}`);
  }
}
const count = (sel) => browser.execute((s) => document.querySelectorAll(s).length, sel);

let browser;
async function invoke(command, args = {}) {
  const result = await browser.executeAsync((cmd, input, done) => {
    window.__TAURI_INTERNALS__.invoke(cmd, input)
      .then((value) => done({ value }), (error) => done({ error: String(error) }));
  }, command, args);
  assert.equal(result.error, undefined, `${command}: ${result.error}`);
  return result.value;
}

before(async () => {
  ({ browser } = await start());
  await browser.$("//h1[normalize-space()='Основная валюта']").waitForDisplayed({ timeout: 15000 });
  await click(browser, "Посмотреть на примере");
  await browser.$('//main//h1[normalize-space()="Главная"]').waitForDisplayed({ timeout: 15000 });
});
after(async () => {
  await stop(browser);
});

test("из «Проверьте» открывается общий список операций на проверке", async () => {
  await openSection(browser, "Главная");
  await (await browser.$('[data-testid="open-operations-review"]')).click();
  await waitText(browser, '[data-testid="operations-review"]', /Операции на проверке/);
  await (await browser.$('[data-testid="transactions-review-toggle"]')).click();
  await browser.$('[data-testid="operations-review"]').waitForExist({ reverse: true, timeout: 5000 });
  await openSection(browser, "Главная");
});

test("Главная, «Проверьте»: подорожание и дубль из примера; «Всё в порядке» убирает строку насовсем", async () => {
  await waitText(browser, '[data-testid="home-checks"]', /Проверьте/);
  await waitText(browser, yandex, /Яндекс Плюс: было 399 ₽, стало 449 ₽ \(\+50 ₽ в месяц, \+600 ₽ в год\)/);
  await waitText(browser, checkRow("duplicate"), /Похоже на дубль: Самокат[\s\S]*2 раза по 1[\s ]540 ₽/);
  // У каждой строки «Открыть» и «Всё в порядке», у дубля ещё «Удалить второй».
  // Строки ниже края окна WebKit не отдаёт через getText: берём textContent.
  const textOf = (xp) => browser.execute((x) => document.evaluate(x, document, null, 9, null).singleNodeValue?.textContent ?? "", xp);
  for (const xp of [yandex, checkRow("duplicate")]) {
    const text = await textOf(xp);
    assert.match(text, /Открыть/);
    assert.match(text, /Всё в порядке/);
  }
  assert.match(await textOf(checkRow("duplicate")), /Удалить второй/);
  // «?» у карточки.
  assert.ok(await browser.$('[data-testid="home-checks"] [data-testid="hint"]').isExisting(), "подсказка «?» у «Проверьте»");

  await click(browser, "Всё в порядке", yandex);
  await browser.$(yandex).waitForExist({ timeout: 5000, reverse: true });
  // После ухода с Главной и возврата строка не появляется.
  await openSection(browser, "Операции");
  await openSection(browser, "Главная");
  await waitText(browser, checkRow("duplicate"), /Самокат/);
  assert.equal(await browser.$(yandex).isExisting(), false, "подорожание «Яндекс Плюс» больше не показывается");
});

test("«Открыть» у дубля открывает операцию", async () => {
  await openSection(browser, "Главная");
  await click(browser, "Открыть", checkRow("duplicate"));
  try {
    await browser.$(dialog).waitForDisplayed({ timeout: 5000 });
  } catch {
    const card = await (await browser.$('[data-testid="home-checks"]')).getText();
    assert.fail(`форма операции не открылась: «${/Операция не найдена[^\n]*/.exec(card)?.[0] ?? "нет сообщения"}»`);
  }
  assert.equal(await (await browser.$('[role="dialog"] [name="payee"]')).getValue(), "Самокат");
  await browser.keys("Escape");
  await browser.$(dialog).waitForExist({ timeout: 5000, reverse: true });
});

test("«Удалить второй» у дубля отменяется через Ctrl+Z", async () => {
  await openSection(browser, "Операции");
  // Две записи примера датированы двумя и тремя днями ранее и могут попасть в разные месяцы.
  await click(browser, "Показать все операции");
  await fill(browser, "search", "Самокат");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  await openSection(browser, "Главная");
  await click(browser, "Удалить второй", checkRow("duplicate"));
  await browser.$(checkRow("duplicate")).waitForExist({ timeout: 5000, reverse: true });
  await blur();
  await keys("Control", "z");
  await waitText(browser, checkRow("duplicate"), /Самокат/);
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", "Самокат");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
});

test("Главная, «Необычно в этом месяце»: карточка есть, строка ведёт к операциям категории за месяц", async () => {
  await openSection(browser, "Главная");
  const text = await waitText(browser, '[data-testid="home-unusual"]', /Необычно в этом месяце[\s\S]*(обычного|как обычно|не с чем)/);
  assert.ok(await browser.$('[data-testid="home-unusual"] [data-testid="hint"]').isExisting(), "подсказка «?»");
  const rows = await count('[data-testid="unusual-row"]');
  assert.ok(rows <= 3, `не больше трёх строк, а их ${rows}`);
  if (rows > 0) {
    assert.match(text, /на \d+ % (больше|меньше) обычного|раньше не было/);
    await clickControl(browser, await browser.$('[data-testid="unusual-row"] .qw-main b'), "Категория с необычными расходами");
    await browser.$('//main//h1[normalize-space()="Операции"]').waitForDisplayed({ timeout: 5000 });
    // Фильтр «категория за месяц»: даты с 1-го числа этого месяца.
    const from = await (await browser.$('[name="dateFrom"]')).getValue().catch(() => "");
    if (from) assert.match(from, new RegExp(`^${now.getFullYear()}-${pad(now.getMonth() + 1)}-`));
    await waitText(browser, '[data-testid="txn-count"]', /Показано \d+ из \d+/);
    await waitText(browser, '[data-testid="txn-flow-expense"]', /₽/);
  }
});

async function expectedBudgetBars() {
  const result = await browser.executeAsync((date, done) => {
    const { invoke } = window.__TAURI_INTERNALS__;
    invoke("month_of", { date }).then(({ month }) => invoke("get_budget", { month }))
      .then(({ lines }) => done({ lines }), (error) => done({ error: String(error) }));
  }, iso(now));
  assert.ok(!result.error, result.error);
  return new Map(result.lines.map(({ categoryName, actual, limit }) => {
    if (actual > limit) return [categoryName, "bar over"];
    if (limit > 0 && actual === limit) return [categoryName, "bar used"];
    return [categoryName, limit > 0 && actual * 100 >= limit * 80 ? "bar warn" : "bar"];
  }));
}

test("Главная: точный лимит нейтрален, красная полоса только при перерасходе", async () => {
  await openSection(browser, "Главная");
  await browser.$(".budget-brief .bar").waitForExist();
  const expected = await expectedBudgetBars();
  const bars = await browser.execute(() =>
    [...document.querySelectorAll(".budget-brief li")]
      .map((li) => [li.firstElementChild.textContent, li.querySelector(".bar").className]),
  );
  assert.ok(bars.length > 0, "на Главной есть полосы бюджета");
  for (const [name, cls] of bars) assert.equal(cls, expected.get(name), name);
});

test("Бюджет: цвет полос по порогам, пометки «к обычному», страховка по 1 000 ₽ в месяц", async () => {
  await openSection(browser, "Бюджет");
  await browser.$('[data-testid="budget-line"]').waitForDisplayed({ timeout: 5000 });
  const expected = await expectedBudgetBars();
  const lines = await browser.execute(() =>
    [...document.querySelectorAll('[data-testid="budget-expense"] [data-testid="budget-line"]')].map((tr) => [
      tr.dataset.category,
      tr.querySelector(".bar")?.className ?? "",
    ]),
  );
  assert.ok(lines.length > 0);
  for (const [name, cls] of lines) assert.equal(cls, expected.get(name), name);
  const pills = await browser.execute(() => [...document.querySelectorAll('[data-testid="usual-pill"]')].map((e) => e.textContent));
  for (const t of pills) assert.match(t, /^[+−]\d+ % к обычному$/);
  assert.ok(await browser.$('[data-testid="budget-expense"] [data-testid="hint"]').isExisting(), "подсказка «?» у полос");
  // Страховка 12 000 ₽ прошлого месяца «на 12 месяцев»: в этом месяце 1 000 ₽.
  await waitText(browser, '//tr[@data-testid="budget-line" and @data-category="Страхование"]', money("1 000 ₽"));
});

test("Операции: разбитый чек одной строкой с раскрытием, значки тега и «по месяцам»", async () => {
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await setDate(browser, "dateFrom", iso(daysAgo(60)));
  const receipt = '//tr[@data-testid="txn-row" and @data-receipt="3"]';
  await waitText(browser, receipt, /Ашан, 3 категории/);
  await waitText(browser, receipt, money("−5 000 ₽"));
  await waitText(browser, receipt, /Магазины, [^,]*Лекарства, [^,]*Одежда|Одежда, [^,]*Лекарства, [^,]*Магазины/);
  await press(`${receipt}//button[@aria-label="Раскрыть чек"]`);
  await waitCount(browser, '[data-testid="receipt-part"]', 3);
  const parts = await browser.execute(() => [...document.querySelectorAll('[data-testid="receipt-part"]')].map((r) => r.textContent));
  // Части идут по названию категории: «Дети → Одежда», «Медицина → Лекарства», «Питание → Магазины».
  for (const re of [/Магазины\D*3\s200\s₽/, /Лекарства\D*450\s₽/, /Одежда\D*1\s350\s₽/]) assert.ok(parts.some((p) => re.test(p)), `${re} в ${parts.join(" | ")}`);
  await press(`${receipt}//button[@aria-label="Свернуть чек"]`);
  await waitCount(browser, '[data-testid="receipt-part"]', 0);
  // Ремонт с тегом «дача» и страховка «÷ 12 мес.».
  await waitText(browser, '//tr[@data-testid="txn-row"][.//*[@data-testid="txn-tag"]]', /#дача/);
  await waitText(browser, '//tr[@data-testid="txn-row"][.//*[@data-testid="txn-spread"]]', /÷ 12 мес\./);
  // Нажатие на чек открывает весь чек.
  // Строку — в середину окна: у таблицы теперь заголовок, и низ строки может уйти под нижнюю полосу.
  const dateCell = await browser.$(`${receipt}/td[@class="date"]`);
  await browser.execute((el) => el.scrollIntoView({ block: "center" }), dateCell);
  await dateCell.click();
  await waitText(browser, `${dialog}//h2`, /Разбитый чек/);
  await waitText(browser, '[data-testid="receipt-split"]', /По категориям/);
  assert.equal(await count('[role="dialog"] [name^="partCategory"]'), 3);
  assert.ok(await browser.$(`${dialog}//button[normalize-space()="Удалить чек"]`).isExisting());
  await browser.keys("Escape");
  await browser.$(dialog).waitForExist({ timeout: 5000, reverse: true });
});

test("выделение: флажки, Shift-диапазон, полоса «Выбрано», итог найденного без выделения", async () => {
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", "Самокат");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  // Без выделения итог найденного показан над таблицей.
  await waitText(browser, '[data-testid="txn-flow-expense"]', money("3 080 ₽"));
  await waitText(browser, '[data-testid="txn-flow-income"]', money("0 ₽"));
  await waitText(browser, '[data-testid="txn-flow-net"]', money("−3 080 ₽"));
  assert.equal(await browser.$('[data-testid="sel-bar"]').isExisting(), false);
  const boxes = await browser.$$('[data-testid="txn-select"]');
  await clickControl(browser, boxes[0], "Выбрать первую операцию");
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано 1: расходы 1[\s ]540 ₽/);
  await clickControl(browser, boxes[1], "Выбрать вторую операцию после появления панели");
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано 2: расходы 3[\s ]080 ₽, доходы 0 ₽, итог −3[\s ]080 ₽/);
  for (const b of ["Категория", "Получатель", "Счёт", "Тег", "Удалить"]) {
    assert.ok(await browser.$(`//*[@data-testid="sel-bar"]//button[normalize-space()="${b}"]`).isExisting(), `кнопка «${b}»`);
  }
  await browser.keys("Escape");
  await browser.$('[data-testid="sel-sum"]').waitForExist({ reverse: true });
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);

  // Shift-щелчок выделяет диапазон строк.
  await click(browser, "Показать все операции");
  await setDate(browser, "dateFrom", iso(daysAgo(10)));
  await browser.$('[data-testid="txn-row"]').waitForDisplayed({ timeout: 5000 });
  await browser.pause(300);
  const rows = await browser.$$('[data-testid="txn-row"]');
  assert.ok(rows.length >= 4, `строк ${rows.length}`);
  await clickControl(browser, await browser.$('[data-testid="txn-select"]'), "Начало диапазона");
  await browser.execute(() => {
    const cb = document.querySelectorAll('[data-testid="txn-select"]')[3];
    cb.dispatchEvent(new MouseEvent("click", { bubbles: true, shiftKey: true }));
  });
  await browser.waitUntil(async () => (await count('tr[data-testid="txn-row"][aria-selected="true"]')) === 4, { timeout: 5000 });
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано \d+:/);
  // Ctrl+A выделяет всё найденное.
  await blur();
  await keys("Control", "a");
  const total = Number(/из (\d+)/.exec(await (await browser.$('[data-testid="txn-count"]')).getText())[1]);
  await browser.waitUntil(async () => (await count('tr[data-testid="txn-row"][aria-selected="true"]')) === rows.length, { timeout: 5000 });
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано \d+:/);
  const selected = Number(/Выбрано (\d+)/.exec(await (await browser.$('[data-testid="sel-sum"]')).getText())[1]);
  assert.ok(selected >= total, `Ctrl+A: выбрано ${selected}, найдено строк ${total}`);
  await browser.keys("Escape");
});

test("пачка: категория двум операциям, переводы пропускаются, всё отменяется одним Ctrl+Z", async () => {
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", "Самокат");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  for (const b of await browser.$$('[data-testid="txn-select"]')) await b.click();
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано 2/);
  await click(browser, "Категория", '//*[@data-testid="sel-bar"]');
  await pickLike("bulkCategory", "Общепит");
  await click(browser, "Поставить", '//*[@data-testid="sel-bar"]');
  await waitText(browser, '[data-testid="bulk-message"]', /Категория поставлена: 2 операции\. Отменить — Ctrl\+Z\./);
  await browser.waitUntil(async () => (await browser.execute(() => [...document.querySelectorAll('[data-testid="txn-row"] .main')].map((e) => e.textContent).join("|"))).match(/Общепит[^|]*\|[^|]*Общепит/), {
    timeout: 5000,
    timeoutMsg: "обе операции получили «Общепит»",
  });
  await blur();
  await keys("Control", "z");
  await browser.waitUntil(async () => (await browser.execute(() => [...document.querySelectorAll('[data-testid="txn-row"] .main')].map((e) => e.textContent).join("|"))).match(/Магазины[^|]*\|[^|]*Магазины/), {
    timeout: 5000,
    timeoutMsg: "одним Ctrl+Z обе вернулись в «Магазины»",
  });

  // Переводы категорию не получают: программа говорит, сколько пропущено.
  await click(browser, "Показать все операции");
  await setDate(browser, "dateFrom", iso(daysAgo(60)));
  const transfer = await browser.$('//tr[@data-testid="txn-row"][.//div[@class="main" and starts-with(normalize-space(), "Перевод")]]');
  if (await transfer.isExisting()) {
    // Полоса снизу может закрыть строку: щёлкаем флажки через страницу.
    await browser.execute(() => {
      const rows = [...document.querySelectorAll('tr[data-testid="txn-row"]:not([data-receipt])')];
      const isTransfer = (r) => r.querySelector(".main")?.textContent.startsWith("Перевод");
      rows.find(isTransfer).querySelector('[data-testid="txn-select"]').click();
      // Второй — обычный расход: верхняя строка бывает доходом (зарплата 5-го числа), а доход
      // расходную категорию тоже не получает.
      rows.find((r) => r.querySelector(".main")?.textContent.includes("Магазины")).querySelector('[data-testid="txn-select"]').click();
    });
    await browser.$('//*[@data-testid="sel-bar"]//button[normalize-space()="Категория"]').click();
    await pickLike("bulkCategory", "Общепит");
    await click(browser, "Поставить", '//*[@data-testid="sel-bar"]');
    await waitText(browser, '[data-testid="bulk-message"]', /пропущено 1: переводы/);
    await blur();
    await keys("Control", "z");
    await waitText(browser, '[data-testid="undo-bar"]', /Отменено/);
  }
});

test("удаление пачки спрашивает подтверждение на полосе и отменяется Ctrl+Z", async () => {
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", "Самокат");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  // После первого выбора нижняя панель может перекрыть следующую строку.
  for (const box of await browser.$$('[data-testid="txn-select"]')) {
    await clickControl(browser, box, "Выделить операцию");
  }
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано 2/);
  const deleteTrigger = 'button[data-testid="bulk-delete"]';
  const cancel = '//*[@data-testid="bulk-delete"]//button[normalize-space()="Отмена"]';
  await browser.execute((selector) => document.querySelector(selector).focus(), deleteTrigger);
  await browser.keys("Enter");
  await browser.waitUntil(() => browser.$(cancel).isFocused(), { timeout: 5000 });
  await browser.keys("Enter");
  await browser.$(deleteTrigger).waitForDisplayed({ timeout: 5000 });
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  assert.ok(await browser.$(deleteTrigger).isFocused(), "отмена вернула фокус к действию");
  await browser.keys("Enter");
  await browser.waitUntil(() => browser.$(cancel).isFocused(), { timeout: 5000 });
  await browser.keys("Escape");
  await browser.waitUntil(() => browser.$(deleteTrigger).isFocused(), { timeout: 5000 });
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано 2/);
  await browser.keys("Enter");
  await waitText(browser, '[data-testid="bulk-delete"]', /Удалить 2 операции\? Отменить можно через Ctrl\+Z\./);
  // Изменившееся выделение не может унаследовать подтверждение удаления.
  await browser.execute(() => document.querySelector('[data-testid="txn-select"]').click());
  await browser.$('[data-testid="bulk-delete-confirm"]').waitForExist({ reverse: true, timeout: 5000 });
  await browser.execute(() => document.querySelector('[data-testid="txn-select"]').click());
  assert.equal(await browser.$('[data-testid="bulk-delete-confirm"]').isExisting(), false);
  await waitText(browser, '[data-testid="sel-sum"]', /Выбрано 2/);
  await clickControl(browser, await browser.$(deleteTrigger), "Удалить выбранные операции");
  await waitText(browser, '[data-testid="bulk-delete"]', /Удалить 2 операции\?/);
  assert.match(await (await browser.$('[data-testid="txn-count"]')).getText(), /Показано 2 из 2/, "до подтверждения ничего не удалено");
  // Подтверждение доступно, когда проверены части разбитых чеков.
  const confirm = await browser.$('[data-testid="bulk-delete-confirm"]');
  await confirm.waitForEnabled({ timeout: 5000 });
  await clickControl(browser, confirm, "Подтвердить удаление");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 0 из 0/);
  await blur();
  await keys("Control", "z");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
});

test("форма расхода: разбить чек на две категории, сохранить можно только при нулевом остатке; новый тег по Enter", async () => {
  await openSection(browser, "Главная");
  await click(browser, "+ Расход");
  await fill(browser, "amount", "3000");
  await fill(browser, "payee", "Перекрёсток");
  await click(browser, "Разбить по категориям", dialog);
  await waitText(browser, '[data-testid="receipt-split"]', /По категориям/);
  await pickLike("partCategory0", "Магазины");
  await fill(browser, "partAmount0", "2000");
  await pickLike("partCategory1", "Лекарства");
  await fill(browser, "partAmount1", "500");
  await waitText(browser, '[data-testid="receipt-left"]', /Остаток: 500/);
  await click(browser, "Сохранить", dialog);
  await waitText(browser, '[role="alert"]', /Распределите остаток/);
  await fill(browser, "partAmount1", "1000");
  await waitText(browser, '[data-testid="receipt-left"]', /Распределено полностью/);
  await openMore(browser);
  await clickControl(browser, await browser.$('[role="dialog"] [name="tags"]'), "Теги чека");
  await (await browser.$('[role="dialog"] [name="tags"]')).setValue("праздник");
  await browser.keys("Enter");
  await waitText(browser, '[data-testid="tag-input"]', /#праздник/);
  await save(browser);

  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", "Перекрёсток");
  const row = '//tr[@data-testid="txn-row" and @data-receipt="2"]';
  await waitText(browser, row, /Перекрёсток, 2 категории/);
  await waitText(browser, row, money("−3 000 ₽"));
  await waitText(browser, row, /#праздник/);
});

test("форма расхода: «Учитывать по месяцам» показывает части; тег из подсказки", async () => {
  await openSection(browser, "Главная");
  await click(browser, "+ Расход");
  await fill(browser, "amount", "1000");
  await openMore(browser);
  await clickControl(browser, await browser.$('[role="dialog"] [name="spreadOn"]'), "Учитывать по месяцам");
  // Поле числа перерисовывается при каждом вводе: значение ставим через страницу.
  await setDate(browser, "spreadMonths", "3");
  // 1 000 / 3: копейки уходят в первую часть.
  await waitText(browser, '[data-testid="spread-preview"]', /по 333,33 ₽ в месяц[\s\S]*в первом 333,34/);
  await clickControl(browser, await browser.$('[role="dialog"] [name="tags"]'), "Теги операции");
  await (await browser.$('[role="dialog"] [name="tags"]')).setValue("да");
  await waitText(browser, '[role="dialog"] .tag-hints', /#дача/);
  await browser.keys("Escape");
  await browser.$(dialog).waitForExist({ timeout: 5000, reverse: true }).catch(async () => {
    await click(browser, "Отмена", dialog);
  });
});

test("фильтр «Тег» в Операциях и Ctrl+K находит тег", async () => {
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await openFilters(browser);
  await pickLike("filterTag", "#дача");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
  await waitText(browser, '[data-testid="txn-flow-expense"]', money("4 500 ₽"));
  await click(browser, "Показать все операции");
  await waitText(browser, '[data-testid="txn-count"]', /Показано \d+ из \d+/);

  await blur();
  await keys("Control", "k");
  await browser.$('[data-testid="palette"]').waitForDisplayed({ timeout: 3000 });
  await fill(browser, "paletteQuery", "дача");
  // Название в пункте обрезается многоточием, WebKit не отдаёт его через getText.
  await waitContent(browser, '[data-testid="palette"]', /Теги[\s\S]*дача/i);
  // Пункт тега — после заголовка «Теги».
  await browser.execute(() => {
    const items = [...document.querySelectorAll('[data-testid="palette-item"]')];
    const heads = [...document.querySelectorAll('[data-testid="palette"] *')].filter((e) => e.children.length === 0 && e.textContent.trim().toLowerCase() === "теги");
    const after = items.find((i) => heads.some((h) => h.compareDocumentPosition(i) & Node.DOCUMENT_POSITION_FOLLOWING) && /дача/i.test(i.textContent));
    (after ?? items.find((i) => /дача/i.test(i.textContent))).click();
  });
  await browser.$('//main//h1[normalize-space()="Операции"]').waitForDisplayed({ timeout: 5000 });
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
  await waitText(browser, '[data-testid="txn-row"]', /#дача/);
});

test("Отчёты «По тегу»: итог, категории и месяцы", async () => {
  await openSection(browser, "Отчёты");
  await click(browser, "По тегу", '//*[@role="tablist"]');
  await choose(browser, "periodKind", "Произвольный");
  await setDate(browser, "reportFrom", iso(daysAgo(60)));
  await setDate(browser, "reportTo", iso(now));
  await pickLike("reportTag", "#дача (1)");
  await waitText(browser, '[data-testid="tag-expense"]', money("4 500 ₽"));
  await waitText(browser, '[data-testid="tag-report"]', /По категориям[\s\S]*Жильё[\s\S]*100 %[\s\S]*По месяцам[\s\S]*4[\s\u00a0]500 ₽/);
  assert.ok(await browser.$('[data-testid="tag-report"] [data-testid="hint"]').isExisting(), "подсказка «?»");
});

test("Отчёты «Чистые активы»: 12 точек, разбивка под мышкой, 3 года и всё время", async () => {
  await click(browser, "Чистые активы", '//*[@role="tablist"]');
  await waitText(browser, '[data-testid="networth-last"]', /\d.*₽/);
  assert.equal(await count('[data-testid="networth-report"] rect.hit'), 12);
  assert.ok(await browser.$('[data-testid="networth-report"] [data-testid="hint"]').isExisting(), "подсказка «?»");
  const hits = await browser.$$('[data-testid="networth-report"] rect.hit');
  await hits[hits.length - 1].moveTo();
  await waitText(browser, '[data-testid="networth-tip"]', /Деньги на счетах[\s\S]*Чистые активы[\s\S]*К прошлому месяцу/);
  await click(browser, "3 года", '//*[@data-testid="networth-report"]');
  await browser.waitUntil(async () => (await count('[data-testid="networth-report"] rect.hit')) === 36, { timeout: 5000 });
  await click(browser, "Всё время", '//*[@data-testid="networth-report"]');
  await browser.waitUntil(async () => (await count('[data-testid="networth-report"] rect.hit')) >= 1, { timeout: 5000 });
});

test("Чистые активы: стрелки показывают ту же месячную разбивку, что и мышь", async () => {
  await openSection(browser, "Отчёты");
  const report = '[data-testid="networth-report"]';
  if (!(await browser.$(report).isExisting())) await click(browser, "Чистые активы", '//*[@role="tablist"]');
  await click(browser, "12 месяцев", '//*[@data-testid="networth-report"]');
  await waitCount(browser, `${report} rect.hit`, 12);
  const points = await browser.$$(`${report} rect.hit`);
  const tip = await browser.$('[data-testid="networth-tip"]');
  async function readMonth(index) {
    await points[index].moveTo();
    await tip.waitForDisplayed();
    const text = await tip.getText();
    assert.match(text, /Деньги на счетах[\s\S]*Чистые активы/);
    return text;
  }
  const first = await readMonth(0);
  const previous = await readMonth(10);
  const latest = await readMonth(11);
  assert.notEqual(previous, latest);

  const lastPeriodButton = await browser.$('//*[@data-testid="networth-report"]//button[normalize-space()="Всё время"]');
  await lastPeriodButton.moveTo();
  await tip.waitForExist({ reverse: true });
  await browser.execute(button => button.focus(), lastPeriodButton);
  await browser.keys("Tab");
  const slider = await browser.$('[data-testid="networth-month-slider"]');
  assert.ok(await slider.isFocused(), "С переключателей периода Tab переводит фокус на месяц графика");
  await browser.keys("End");
  await browser.keys("ArrowLeft");
  assert.equal(await tip.getText(), previous);
  await browser.keys("ArrowRight");
  assert.equal(await tip.getText(), latest);
  await browser.keys("ArrowRight");
  assert.equal(await tip.getText(), latest, "На последнем месяце стрелка вправо сохраняет разбивку");
  await browser.keys("Home");
  await browser.keys("ArrowLeft");
  assert.equal(await tip.getText(), first, "На первом месяце стрелка влево сохраняет разбивку");
  // После прокрутки под неподвижным курсором WebView2 посылает события входа без движения.
  await browser.execute(point => {
    point.dispatchEvent(new PointerEvent("pointerover", { bubbles: true, pointerType: "mouse", relatedTarget: document.body }));
    point.dispatchEvent(new MouseEvent("mouseover", { bubbles: true, relatedTarget: document.body }));
  }, points[10]);
  assert.equal(await tip.getText(), first, "Прокрутка под неподвижным курсором сохраняет месяц, выбранный клавиатурой");
  await browser.keys("Tab");
  assert.equal(await slider.isFocused(), false, "Tab уходит с графика");
  await tip.waitForExist({ reverse: true });
});

test("Настройки: «Предупреждать о бюджете» включён по умолчанию и запоминается", async () => {
  await openSettings(browser, "notifications");
  const sw = () => browser.$('[data-testid="budget-alerts"]');
  await (await sw()).waitForDisplayed({ timeout: 5000 });
  assert.equal(await (await sw()).getAttribute("aria-checked"), "true");
  assert.match(await (await sw()).getText(), /Включено/);
  await (await sw()).click();
  await browser.waitUntil(async () => (await (await sw()).getAttribute("aria-checked")) === "false", { timeout: 5000 });
  await openSection(browser, "Главная");
  await openSettings(browser, "notifications");
  assert.equal(await (await sw()).getAttribute("aria-checked"), "false");
  assert.match(await (await sw()).getText(), /Выключено/);
  await (await sw()).click();
  await browser.waitUntil(async () => (await (await sw()).getAttribute("aria-checked")) === "true", { timeout: 5000 });
});

test("быстрый ввод понимает «#ремонт»", async () => {
  await openSection(browser, "Главная");
  await browser.$('textarea[name="quickText"]').setValue("леруа 4500 #ремонт");
  await waitText(browser, '[data-testid="quick-draft"]', /#ремонт/);
  await setDate(browser, "quickText", "");
});

test("Категории → Теги: переименовать и объединить, операции остаются", async () => {
  await openSection(browser, "Категории");
  const row = (t) => `//li[@data-testid="tag-row" and @data-tag="${t}"]`;
  await waitText(browser, row("дача"), /#дача/);
  // Кнопки строки видны под мышкой.
  await (await browser.$(row("дача"))).moveTo();
  await click(browser, "Переименовать", row("дача"));
  await fill(browser, "tagName", "дом и дача");
  await click(browser, "Сохранить", row("дача"));
  await waitText(browser, row("дом и дача"), /#дом и дача/);
  await (await browser.$(row("дом и дача"))).moveTo();
  await click(browser, "Объединить", row("дом и дача"));
  await pickLike("mergeInto", "#отпуск");
  await click(browser, "Объединить", `${row("дом и дача")}//form`);
  await browser.$(row("дом и дача")).waitForExist({ timeout: 5000, reverse: true });
  // Операция «Леруа Мерлен» осталась и теперь с тегом «отпуск».
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", "Леруа");
  await waitText(browser, '[data-testid="txn-row"]', /#отпуск/);
});

// Подготовка напрямую через Tauri обходит useAction. Как после записи в другом
// окне, сообщаем об изменениях до открытия формы. При удалении события во время
// редактирования намеренно оставляем открытой прежнюю версию списка.
const notifyFixtureChange = () => invoke("plugin:event|emit", { event: "data-changed", payload: null });

test("событие разбитого чека: создание, смена и снятие сохраняются целиком и отменяются одним Ctrl+Z", async () => {
  // Команды используются для подготовки событий и чтения записанных частей;
  // создание и каждое изменение самого чека проходят через настоящую форму.
  const eventNames = ["E2E: поездка чека", "E2E: другое событие"];
  const eventIds = [];
  for (const name of eventNames) {
    eventIds.push(await invoke("create_event", {
      input: { name, startDate: iso(now), endDate: iso(now), budget: null, note: null },
    }));
  }
  await notifyFixtureChange();
  const payee = "Чек события E2E";
  const parts = () => invoke("list_transactions", { filter: { search: payee, limit: 100 } });
  const assertEvent = async (expected) => {
    const page = await parts();
    assert.equal(page.total, 2, "у чека остались обе части");
    assert.ok(page.items.every((p) => p.eventId === expected), "событие сохранено у каждой части");
    const receipt = await invoke("get_receipt", { splitId: page.items[0].splitId });
    assert.equal(receipt.eventId, expected);
    assert.equal(receipt.total, 120000, "смена события не меняет сумму");
  };
  const openReceipt = async () => {
    await browser.$('[data-testid="txn-row"] .date').click();
    await waitText(browser, `${dialog}//h2`, /Разбитый чек/);
    await waitCount(browser, '[role="dialog"] [name^="partCategory"]', 2);
    await browser.$('[role="dialog"] button[type="submit"]').waitForEnabled({ timeout: 5000 });
  };

  await openSection(browser, "Главная");
  await click(browser, "+ Расход");
  await fill(browser, "amount", "1200");
  await fill(browser, "payee", payee);
  await click(browser, "Разбить по категориям", dialog);
  await pickLike("partCategory0", "Магазины");
  await fill(browser, "partAmount0", "800");
  await pickLike("partCategory1", "Лекарства");
  await fill(browser, "partAmount1", "400");
  await browser.$(`[role="dialog"] select[name="event"] option[value="${eventIds[0]}"]`).waitForExist({ timeout: 5000 });
  await choose(browser, "event", eventNames[0]);
  await save(browser);
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", payee);
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  await assertEvent(eventIds[0]);

  // Сохранение чека и привязка к событию — одна запись журнала, а не две команды.
  await blur();
  await keys("Control", "z");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 0 из 0/);
  await keys("Control", "y");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  await assertEvent(eventIds[0]);

  await openReceipt();
  await fill(browser, "newNote", "Гарантия на весь чек E2E");
  await click(browser, "Добавить", dialog);
  await waitText(browser, '[data-testid="notes-block"]', /Гарантия на весь чек E2E/);
  await choose(browser, "event", eventNames[1]);
  await save(browser);
  await waitText(browser, '[data-testid="txn-event"]', /другое событие/);
  await assertEvent(eventIds[1]);
  await blur();
  await keys("Control", "z");
  await waitText(browser, '[data-testid="txn-event"]', /поездка чека/);
  await assertEvent(eventIds[0]);

  // Повторное открытие после undo должно получить свежий чек, а не старый кеш.
  await openReceipt();
  assert.equal(await browser.$('[role="dialog"] [name="event"]').getValue(), eventIds[0]);
  await choose(browser, "event", "Не относится");
  await save(browser);
  await browser.$('[data-testid="txn-event"]').waitForExist({ timeout: 5000, reverse: true });
  await assertEvent(null);
  await blur();
  await keys("Control", "z");
  await waitText(browser, '[data-testid="txn-event"]', /поездка чека/);
  await assertEvent(eventIds[0]);

  // После пересоздания частей заметка остаётся у всего чека. Открываем его через
  // категорию другой части: её ID отличается от канонического ID заметки.
  await openReceipt();
  await waitText(browser, '[data-testid="notes-block"]', /Гарантия на весь чек E2E/);
  await save(browser);
  const page = await parts();
  const canonical = page.items.map((p) => p.id).sort().at(-1);
  const other = page.items.find((p) => p.id !== canonical);
  await openFilters(browser);
  await browser.$('[name="filterCategory"]').selectByAttribute("value", other.categoryId);
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
  await openReceipt();
  await waitText(browser, '[data-testid="notes-block"]', /Гарантия на весь чек E2E/);
  await browser.keys("Escape");
  await browser.$(dialog).waitForExist({ timeout: 5000, reverse: true });
});

test("правка покупки и события: исчезнувшее событие сохраняет прежнюю сумму, успешная правка отменяется один раз", async () => {
  const payee = "Контрольная покупка со сменой события";
  const accounts = await invoke("list_accounts", { includeArchived: false });
  const account = accounts.find((a) => a.currencyCode === "RUB");
  const categories = await invoke("list_categories", { includeArchived: false });
  const category = categories.find((c) => c.kind === "expense");
  const date = iso(now);
  const createEvent = (name) => invoke("create_event", { input: {
    name, startDate: date, endDate: date, budget: null, note: null,
  } });
  const oldEvent = await createEvent("Подготовка поездки E2E");
  const newEvent = await createEvent("Новая поездка E2E");
  const deletedEvent = await createEvent("Отменённая поездка E2E");
  const id = await invoke("create_transaction", { eventId: oldEvent, input: {
    type: "expense", accountId: account.id, amount: 100000, categoryId: category.id, date, payee,
  } });
  await notifyFixtureChange();
  const read = () => invoke("get_transaction", { id });
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", payee);
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
  await browser.$('[data-testid="txn-row"] .date').click();
  await fill(browser, "amount", "1200");
  const event = await browser.$('[role="dialog"] select[name="event"]');
  await event.$(`option[value="${deletedEvent}"]`).waitForExist();
  await event.selectByAttribute("value", deletedEvent);
  // Имитируем изменение базы, пока у человека открыта форма.
  await invoke("delete_event", { id: deletedEvent });
  await click(browser, "Сохранить", dialog);
  await waitText(browser, '[role="dialog"] [role="alert"]', /событие/i);
  const unchanged = await read();
  assert.equal(unchanged.amount, 100000);
  assert.equal(unchanged.eventId, oldEvent);
  await event.selectByAttribute("value", newEvent);
  await click(browser, "Сохранить", dialog);
  await browser.$(dialog).waitForExist({ timeout: 5000, reverse: true });
  const saved = await read();
  assert.equal(saved.amount, 120000);
  assert.equal(saved.eventId, newEvent);
  await blur();
  await keys("Control", "z");
  await browser.waitUntil(async () => {
    const restored = await read();
    return restored.amount === 100000 && restored.eventId === oldEvent;
  }, { timeout: 5000 });
});

test("замок записи форм: сохранение покупки и удаление напоминания исключают встречное действие", async () => {
  // Задерживаем только отправку выбранных команд. Ответ и изменение базы настоящие.
  const startRace = async (commands, firstButton) => {
    await holdCommands(browser, commands);
    await browser.execute((first) => {
      const form = document.querySelector('[role="dialog"] > form');
      const submit = form.querySelector('.actions button[type="submit"]');
      const remove = form.querySelector(".actions button.danger");
      const firstAction = first === "save" ? submit : remove;
      firstAction.focus();
      firstAction.click();
      (first === "save" ? remove : submit).click();
      form.requestSubmit();
      for (const [key, code] of [["Enter", "Enter"], ["t", "KeyT"], ["z", "KeyZ"]]) {
        form.dispatchEvent(new KeyboardEvent("keydown", { key, code, ctrlKey: true, bubbles: true, cancelable: true }));
      }
    }, firstButton);
  };
  const finish = () => browser.execute(() => window.heldCommands.release());
  const restore = () => browser.execute(() => { window.heldCommands?.restore(); });
  const waitLocked = async (field, message, command) => {
    await waitText(browser, '[role="dialog"] form [role="status"]:not(.sr-only)', message);
    const actual = await browser.execute((name) => {
      const form = document.querySelector('form[data-write-pending]');
      return { calls: window.heldCommands.calls, disabled: form?.querySelector(`[name="${name}"]`)?.matches(":disabled"),
        actionsDisabled: [...(form?.querySelectorAll(".actions:last-child button") ?? [])].every((b) => b.matches(":disabled")),
        ownsFocus: !!form?.closest('[role="dialog"]')?.contains(document.activeElement) };
    }, field);
    assert.deepEqual(actual, { calls: [command], disabled: true, actionsDisabled: true, ownsFocus: true });
  };

  const accounts = await invoke("list_accounts", { includeArchived: false });
  const category = (await invoke("list_categories", { includeArchived: false })).find((c) => c.kind === "expense");
  const payee = "Проверка двух действий формы";
  const date = iso(now);
  const id = await invoke("create_transaction", { eventId: null, input: { type: "expense", date, amount: 100000,
    accountId: accounts.find((a) => a.currencyCode === "RUB").id, categoryId: category.id, payee } });
  const event = await invoke("create_event", { input: { name: "Исчезающее событие формы", startDate: date, endDate: date } });
  await notifyFixtureChange();
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await fill(browser, "search", payee);
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
  // При открытии формы приходит фоновый ответ с подсказками получателя.
  // Даём ему завершиться во время прямой замены выделенной суммы клавиатурой.
  await holdCommands(browser, ["payee_hints"]);
  try {
    await browser.$('[data-testid="txn-row"] .date').click();
    const amount = await browser.$('[role="dialog"] input[name="amount"]');
    await browser.waitUntil(() => browser.execute(() => window.heldCommands.calls.includes("payee_hints")));
    assert.equal(await amount.getValue(), "1000");
    await amount.click();
    await keys("Control", "a");
    const selected = await browser.execute(el => el === document.activeElement && el.value.slice(el.selectionStart, el.selectionEnd), amount);
    assert.equal(selected, "1000");
    await browser.execute(el => el.addEventListener("beforeinput", window.heldCommands.release, { once: true }), amount);
    await keys("1");
    await browser.$(`#payee-hints option[value="${payee}"]`).waitForExist();
    assert.equal(await amount.getValue(), "1");
    for (const digit of "200") await keys(digit);
    assert.equal(await amount.getValue(), "1200");
  } finally { await restore(); }
  const select = await browser.$('[role="dialog"] select[name="event"]');
  await select.$(`option[value="${event}"]`).waitForExist();
  await select.selectByAttribute("value", event);
  await invoke("delete_event", { id: event });
  try {
    await startRace(["update_transaction_full", "delete_transaction", "undo"], "save");
    await waitLocked("amount", /Сохраняем операцию/, "update_transaction_full");
    await finish();
    await waitText(browser, '[role="dialog"] [role="alert"]', /событие/i);
    await browser.waitUntil(() => browser.$('[role="dialog"] .actions button[type="submit"]').isFocused());
    assert.equal((await invoke("get_transaction", { id })).amount, 100000);
    assert.equal(await browser.$('[role="dialog"] [name="amount"]').getValue(), "1200");
  } finally { await restore(); }
  await click(browser, "Отмена", dialog);

  const title = "Одно удаление расписания";
  await openSection(browser, "Календарь");
  await click(browser, "Напоминания");
  await click(browser, "+ Напоминание");
  await fill(browser, "reminderTitle", title);
  await save(browser);
  const row = `//*[@data-testid="reminder-row"][.//span[@class="main" and text()="${title}"]]`;
  await browser.$(`${row}//button[contains(@class,"reminder-edit")]`).click();
  try {
    await startRace(["update_reminder", "delete_reminder", "undo"], "delete");
    await waitLocked("reminderTitle", /Удаляем напоминание/, "delete_reminder");
    await finish();
    await browser.$(dialog).waitForExist({ reverse: true, timeout: 5000 });
    assert.equal(await browser.$(row).isExisting(), false);
    assert.deepEqual(await browser.execute(() => window.heldCommands.calls), ["delete_reminder"]);
  } finally { await restore(); }
});
