// Обновление 0.10, этап 3: имущество, поездки и события, общие траты, дни без трат
// и итог недели, своя Главная, перетаскивание. Сценарии из docs/product/mvp-features.md («Версия 0.10»).
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { start, stop, resizeAppWindow, openSection, openSettings, selectTheme, selectValue, fill, choose, chooseLike, click, clickControl, clickMoreChoice, save, waitText, waitContent, money, openMore, addHomeCard, saveHomeEditor, showAllHomeCards } from "./app.mjs";
import { pointerDrag } from "./pointer-drag.mjs";

const pad = (n) => String(n).padStart(2, "0");
const iso = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const today = iso(new Date());

let browser;
before(async () => {
  ({ browser } = await start());
  // Форма общей траты высокая: окно побольше, чтобы кнопка «Сохранить» была видна.
  await resizeAppWindow(browser, 1280, 1000);
  await browser.$("//h1[normalize-space()='Основная валюта']").waitForDisplayed({ timeout: 15000 });
  await click(browser, "Посмотреть на примере");
  await browser.$('//main//h1[normalize-space()="Главная"]').waitForDisplayed({ timeout: 10000 });
});
after(async () => {
  await stop(browser);
});

test("имущество: оценка входит в чистые активы на Главной", async () => {
  await waitText(browser, '[data-testid="home-net-worth"]', /Чистые активы с имуществом и долгами/);
  const before = await browser.$('[data-testid="home-net-worth"]').getText();
  await openSection(browser, "Счета");
  await waitText(browser, '[data-testid="assets"]', /Квартира[\s\S]*\+3 % с[\s\S]*9 800 000 ₽/);
  await click(browser, "+ Имущество");
  await fill(browser, "assetName", "Дача");
  await fill(browser, "assetValue", "2000000");
  await save(browser);
  await waitText(browser, '[data-testid="assets"]', /Дача[\s\S]*2 000 000 ₽/);
  await openSection(browser, "Главная");
  await browser.waitUntil(async () => (await browser.$('[data-testid="home-net-worth"]').getText()) !== before, { timeout: 5000 });
  // Пример данных строится от сегодняшнего дня, поэтому сверяем прирост, а не сумму.
  const rub = (t) => Number(t.replace(/[^\d,−-]/g, "").replace(",", ".").replace("−", "-"));
  const after = await browser.$('[data-testid="home-net-worth"]').getText();
  assert.equal(Math.round((rub(after) - rub(before)) * 100), 200000000, `${before} → ${after}`);
});

test("поездка: итог против бюджета, трата этих дней добавляется одной кнопкой", async () => {
  await openSection(browser, "Бюджет");
  const trip = '//*[@data-testid="event-row" and @data-name="Поездка в Казань"]';
  await waitText(browser, `${trip}//*[@data-testid="event-spent"]`, money("23 050 ₽ из 40 000 ₽"));
  await browser.$(`${trip}//*[@data-testid="event-add-all"]`).click();
  await browser.$(`${trip}//*[@data-testid="event-add-all"]`).waitForExist({ timeout: 5000, reverse: true });
  const spent = await waitText(browser, `${trip}//*[@data-testid="event-spent"]`, /из 40 000/);
  assert.doesNotMatch(spent, money("23 050 ₽"), "трата этих дней вошла в итог");
  const ops = await browser.$(`${trip}//button[starts-with(normalize-space(), "Операции:")]`);
  const n = Number((await ops.getText()).match(/\d+/)[0]);
  assert.ok(n > 4);
  await ops.click();
  await browser.$('//main//h1[normalize-space()="Операции"]').waitForDisplayed({ timeout: 5000 });
  await waitText(browser, '[data-testid="filter-event"]', /Поездка в Казань/);
  await waitText(browser, '[data-testid="txn-count"]', new RegExp(`Показано ${n} из ${n}`));
  await waitText(browser, "main", /Гостиница/);
});

test("событие на сегодня: расход отмечается в форме операции", async () => {
  await openSection(browser, "Бюджет");
  await click(browser, "+ Событие");
  await fill(browser, "eventName", "Ремонт кухни");
  await fill(browser, "eventBudget", "150000");
  await save(browser);
  await waitText(browser, '//*[@data-testid="event-row" and @data-name="Ремонт кухни"]', /идёт сейчас[\s\S]*0 ₽ из 150 000 ₽/);
  await openSection(browser, "Главная");
  await click(browser, "+ Расход");
  await fill(browser, "amount", "12500");
  await chooseLike(browser, "category", "Ремонт");
  await choose(browser, "event", "Ремонт кухни");
  await save(browser);
  await openSection(browser, "Бюджет");
  await waitText(browser, '//*[@data-testid="event-row" and @data-name="Ремонт кухни"]//*[@data-testid="event-spent"]', money("12 500 ₽ из 150 000 ₽"));
  // Трата события не входит в факт месячного бюджета, её итог показан отдельно.
  await waitText(browser, '[data-testid="budget-events"]', money("поездки и события отдельно: 12 500 ₽"));
});

test("общая трата за троих: своя доля — расход, доли друзей — долги «мне должны»", async () => {
  await openSection(browser, "Главная");
  const expense = await browser.$('[data-testid="month-expense"]').getText();
  await click(browser, "+ Расход");
  await fill(browser, "amount", "3000");
  await chooseLike(browser, "category", "Общепит");
  await fill(browser, "payee", "Пиццерия");
  await openMore(browser);
  await click(browser, "Разделить с друзьями");
  await fill(browser, "friend0", "Аня");
  await click(browser, "+ ещё человек");
  await fill(browser, "friend1", "Петя");
  await click(browser, "Поровну");
  await waitText(browser, '[data-testid="split-mine"]', money("Моя доля: 1 000 ₽"));
  await save(browser);
  await browser.waitUntil(async () => (await browser.$('[data-testid="month-expense"]').getText()) !== expense, { timeout: 5000 });
  await openSection(browser, "Займы и долги");
  await waitText(browser, "main", /Аня[\s\S]*1 000 ₽/);
  await waitText(browser, "main", /Петя[\s\S]*1 000 ₽/);
});

test("календарь: дни без трат отмечены, итог недели, операция перетаскивается на другой день", async () => {
  await openSection(browser, "Календарь");
  // В начале месяца дней без трат может ещё не быть (в примере траты 1–4-го, а сегодня
  // траты добавили прошлые тесты), тогда отметки проверяем в прошлом месяце и возвращаемся.
  await browser.$(`[data-testid="cal-day"][data-date="${today}"]`).waitForExist({ timeout: 5000 });
  if (!(await browser.$('[data-testid="no-spend"]').isExisting())) {
    await (await browser.$('button[aria-label="Предыдущий месяц"]')).click();
    await browser.$('[data-testid="no-spend"]').waitForExist({ timeout: 5000 });
    await (await browser.$('button[aria-label="Следующий месяц"]')).click();
    await browser.$(`[data-testid="cal-day"][data-date="${today}"]`).waitForExist({ timeout: 5000 });
  } else {
    await browser.$('[data-testid="no-spend"]').waitForExist({ timeout: 5000 });
  }
  await waitText(browser, '[data-testid="no-spend-card"]', /\d+ (день|дня|дней) в этом месяце/);
  await waitText(browser, '[data-testid="week-summary"]', /Итог прошлой недели[\s\S]*Расходы/);
  // Сегодняшнюю операцию переносим на вчера (если сегодня 1-е, вчера в другом месяце — пропускаем).
  const target = today.endsWith("-01") ? today : iso(new Date(Date.now() - 86400000));
  await browser.$(`[data-testid="cal-day"][data-date="${today}"]`).click();
  await browser.$('[data-testid="day-panel"] [data-testid="txn-row"]').waitForExist({ timeout: 5000 });
  const rows = async () => (await browser.$$('[data-testid="day-panel"] [data-testid="txn-row"]')).length;
  const n = await rows();
  if (target !== today) {
    const movable = '[data-testid="day-panel"] tr.draggable';
    const id = await browser.$(movable).getAttribute("data-txn-id");
    assert.ok(id, "У переносимой операции должен быть идентификатор");
    const movedRow = `[data-testid="day-panel"] [data-txn-id="${id}"]`;
    await pointerDrag(browser, movedRow, `[data-testid="cal-day"][data-date="${target}"]`);
    await browser.waitUntil(async () => (await rows()) === n - 1, { timeout: 5000, timeoutMsg: "операция не ушла с этого дня" });
    assert.equal(await browser.$(movedRow).isExisting(), false);
    await browser.$(`[data-testid="cal-day"][data-date="${target}"]`).click();
    await browser.$(movedRow).waitForDisplayed({ timeout: 5000, timeoutMsg: "перенесённая операция не появилась на новой дате" });
  }
  await browser.$('[name="weeklySummary"]').click();
  await browser.waitUntil(async () => !(await browser.$('[name="weeklySummary"]').isSelected()), { timeout: 5000 });
});

/** Щелчок с повтором: список перерисовывается (поиск, обновление данных), и найденный узел устаревает. */
async function tap(sel) {
  for (let i = 0; ; i++) {
    try {
      const el = await browser.$(sel);
      await el.waitForClickable({ timeout: 5000 });
      return await el.click();
    } catch (e) {
      if (i >= 4 || !/stale|not found/i.test(String(e.message))) throw e;
      await browser.pause(200);
    }
  }
}

test("Главная: «+ Расход ▾» и операция панелью справа (0.30)", async () => {
  await openSection(browser, "Главная");
  // Доход и перевод — в меню у «+ Расход».
  assert.equal(await browser.$('//main//button[normalize-space()="+ Доход"]').isExisting(), false, "доход спрятан в меню");
  await clickControl(browser, await browser.$('[data-testid="add-menu-toggle"]'), "Другие операции");
  await tap('//*[@role="menu"]//button[normalize-space()="+ Доход"]');
  await browser.$('[role="dialog"]').waitForDisplayed({ timeout: 5000 });
  await browser.keys("Escape");
  await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  // Существующая операция — панелью справа, с похожими операциями.
  await openSection(browser, "Операции");
  // Пример заполняет месяц по дням: за весь срок у «Пятёрочки» точно несколько покупок.
  await tap('//*[@data-testid="period"]//button[normalize-space()="Всё время"]');
  await fill(browser, "search", "Пятёрочка");
  await browser.waitUntil(
    async () => browser.execute(() => {
      const rows = [...document.querySelectorAll('[data-testid="txn-row"]')];
      return rows.length > 1 && rows.every((r) => r.textContent.includes("Пятёрочка"));
    }),
    { timeout: 5000 },
  );
  await tap('[data-testid="txn-row"] td.date');
  await browser.$('[role="dialog"][data-side="true"]').waitForDisplayed({ timeout: 5000 });
  await browser.$('[data-testid="similar-txns"] li button').waitForDisplayed({ timeout: 5000 });
  // Несохранённая правка: переход к похожей сначала спрашивает, «Остаться» оставляет форму.
  await fill(browser, "amount", "77");
  await tap('[data-testid="similar-txns"] li button');
  await browser.$('[data-testid="similar-confirm"]').waitForDisplayed({ timeout: 5000 });
  await tap('//*[@data-testid="similar-confirm"]//button[normalize-space()="Остаться"]');
  assert.equal(await (await browser.$('[role="dialog"] [name="amount"]')).getValue(), "77", "правка на месте");
  await browser.keys("Escape");
  await tap('//*[@data-testid="unsaved-ask"]//button[normalize-space()="Закрыть"]');
  await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  // В Настройках можно вернуть окно.
  await openSettings(browser, "controls");
  await choose(browser, "txnOpen", "окном");
  await openSection(browser, "Операции");
  await tap('[data-testid="txn-row"] td.date');
  await browser.$('[role="dialog"]').waitForDisplayed({ timeout: 5000 });
  assert.equal(await browser.$('[role="dialog"]').getAttribute("data-side"), null, "окно посередине");
  await browser.keys("Escape");
  await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  await openSettings(browser, "controls");
  await choose(browser, "txnOpen", "панелью справа");
});

test("Отчёты «Ещё ▾», «⋯» у счёта и разделы Настроек (0.30)", async () => {
  await openSection(browser, "Отчёты");
  // Четыре главных отчёта видны, остальные — в «Ещё ▾»; выбранный встаёт на место кнопки.
  assert.equal(await browser.$('//*[@role="tablist"]//button[normalize-space()="Итоги года"]').isExisting(), false);
  await tap('[data-testid="more-tabs-toggle"]');
  await tap('//*[@role="menu"]//button[normalize-space()="Итоги года"]');
  await waitText(browser, '[data-testid="more-tabs-toggle"]', /Итоги года/);
  await click(browser, "Структура", '//*[@role="tablist"]');
  await waitText(browser, '[data-testid="more-tabs-toggle"]', /Ещё/);
  // Счета: «Изменить» и «Закрыть счёт» — в меню «⋯».
  await openSection(browser, "Счета");
  await tap('[data-testid="account-row"] [data-testid="row-menu"]');
  await tap('//*[@role="menu"]//button[normalize-space()="Изменить"]');
  await browser.$('[role="dialog"]').waitForDisplayed({ timeout: 5000 });
  await browser.keys("Escape");
  await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  // Переключение темы настроек с клавиатуры открывает нужную панель.
  await openSection(browser, "Настройки");
  await tap('[data-testid="settings-tab-general"]');
  await browser.keys("End");
  const aboutTab = await browser.$('[data-testid="settings-tab-about"]');
  assert.ok(await aboutTab.isFocused());
  assert.equal(await aboutTab.getAttribute("aria-selected"), "true");
  assert.equal(await browser.$("#set-general").isDisplayed(), false);
  assert.ok(await browser.$("#set-about").isDisplayed());
});

test("Ctrl+K находит настройку и действие, правая кнопка, «Возможности» (0.30)", async () => {
  // Ctrl+K: «формат даты» ведёт в Настройки к полю; «тема» переключает тему.
  await openSection(browser, "Главная");
  await browser.keys(["Control", "k"]);
  await browser.$('[data-testid="palette"]').waitForDisplayed({ timeout: 3000 });
  await fill(browser, "paletteQuery", "формат даты");
  await waitContent(browser, '[data-testid="palette"]', /Настройки[\s\S]*Формат даты/i);
  await browser.keys("Enter");
  await browser.$('//main//h1[normalize-space()="Настройки"]').waitForDisplayed({ timeout: 5000 });
  await browser.waitUntil(async () => (await browser.execute(() => document.activeElement?.getAttribute("name"))) === "dateFormat", { timeout: 5000, timeoutMsg: "курсор не в поле формата даты" });
  await fill(browser, "rate", "97,25");
  await browser.keys(["Control", "k"]);
  await fill(browser, "paletteQuery", "масштаб интерфейса");
  await waitContent(browser, '[data-testid="palette"]', /Масштаб интерфейса/);
  await browser.keys("Enter");
  await browser.waitUntil(async () => (await browser.$('[name="uiScale"]')).isFocused());
  await tap('[data-testid="settings-tab-general"]');
  assert.equal(await browser.$('[name="rate"]').getValue(), "97,25", "поиск не сбросил несохранённый курс");
  await browser.keys(["Control", "k"]);
  await fill(browser, "paletteQuery", "начало недели");
  await waitContent(browser, '[data-testid="palette"]', /Начало недели/);
  await browser.keys("Enter");
  await browser.waitUntil(async () => (await browser.$('[name="fineWeek"]')).isFocused());
  assert.equal(await browser.$('[data-testid="settings-tab-general"]').getAttribute("aria-selected"), "true");
  const before = await browser.execute(() => document.documentElement.dataset.theme);
  await browser.keys(["Control", "k"]);
  await browser.$('[data-testid="palette"]').waitForDisplayed({ timeout: 3000 });
  await fill(browser, "paletteQuery", "тема");
  await waitContent(browser, '[data-testid="palette"]', /Действия[\s\S]*тема/i);
  await browser.keys("Enter");
  await browser.waitUntil(async () => (await browser.execute(() => document.documentElement.dataset.theme)) !== before, { timeout: 3000, timeoutMsg: "тема не сменилась" });
  await selectTheme(browser, before);
  // Правая кнопка по операции: меню с действиями, «Открыть» открывает её.
  await openSection(browser, "Операции");
  await browser.$('[data-testid="txn-row"]').waitForExist({ timeout: 5000 });
  await browser.execute(() => {
    const r = document.querySelector('[data-testid="txn-row"] td.date');
    const b = r.getBoundingClientRect();
    r.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: b.x + 5, clientY: b.y + 5 }));
  });
  await browser.$('[data-testid="context-menu"]').waitForDisplayed({ timeout: 3000 });
  await waitText(browser, '[data-testid="context-menu"]', /Открыть[\s\S]*(Удалить|Открыть долг)/);
  await tap('//*[@data-testid="context-menu"]//button[normalize-space()="Открыть"]');
  await browser.$('[role="dialog"]').waitForDisplayed({ timeout: 5000 });
  await browser.keys("Escape");
  await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  // «Возможности»: выключенные «Заметки» пропадают из меню и возвращаются.
  await openSettings(browser, "controls");
  const notesToggle = await browser.$('[name="module-notes"]');
  await clickControl(browser, notesToggle, "Выключить заметки");
  await browser.waitUntil(async () => !(await notesToggle.isSelected()));
  await browser.$('nav button[data-section="notes"]').waitForExist({ reverse: true, timeout: 5000 });
  await click(browser, "Включить всё", '//*[@data-testid="modules-card"]');
  assert.ok(await browser.$('[name="module-notes"]').isFocused(), "фокус у включённого модуля");
  await browser.$('nav button[data-section="notes"]').waitForExist({ timeout: 5000 });
});

test("своё меню и главная кнопка «+»: скрыть, переставить, вернуть как было (0.31)", async () => {
  await openSettings(browser, "controls");
  await browser.$('[data-testid="nav-card"]').waitForExist({ timeout: 5000 });
  try {
    // Скрыть «Календарь»: пропадает из меню.
    await tap('[name="nav-calendar"]');
    await browser.$('//nav//button[normalize-space()="Календарь"]').waitForExist({ reverse: true, timeout: 5000 });
    // После скрытия календаря и подъёма на строку «Счета» получат Ctrl+5.
    await tap('[data-testid="nav-order-accounts"] button[aria-label="Счета: выше"]');
    await browser.keys(["Control", "5"]);
    await browser.$('main[data-section="accounts"]').waitForDisplayed();
    await openSettings(browser, "controls");
    // Главная кнопка — перевод; расход уходит в меню ▾.
    await choose(browser, "addMain", "Перевод");
    await openSection(browser, "Главная");
    await waitContent(browser, '[data-testid="add-main"]', /Перевод/);
    await clickControl(browser, await browser.$('[data-testid="add-menu-toggle"]'), "Другие операции");
    await waitContent(browser, '[data-testid="add-menu"] [role="menu"]', /Расход[\s\S]*Доход/);
    await browser.keys("Escape");
  } finally {
    // «Как было» возвращает всё, даже если проверка выше упала: остальные тесты ждут «+ Расход».
    await openSettings(browser, "controls");
    await click(browser, "Как было", '//*[@data-testid="nav-card"]');
    assert.ok(await browser.$('[name="addMain"]').isFocused(), "фокус у выбора главной кнопки");
    await browser.$('//nav//button[normalize-space()="Календарь"]').waitForExist({ timeout: 5000 });
    await openSection(browser, "Главная");
  }
  await waitContent(browser, '[data-testid="add-main"]', /Расход/);
  // Следующий тест начинает с перехода на Главную, как и раньше — из Настроек.
  await openSection(browser, "Настройки");
});

test("смена вкладок через «Ещё» не переназначает сочетания клавиш", async () => {
  const tabs = () => browser.execute(() =>
    [...document.querySelectorAll(".pulse-tab[data-section]")].map(b => b.dataset.section));
  const edit = async () => {
    await clickMoreChoice(browser, await browser.$('[data-testid="customize-tabs"]'));
    await browser.$('[name="nav-tab-1"]').waitForDisplayed();
  };
  const before = await tabs();
  try {
    // Временный «Бюджет» на месте «Календаря» не должен закрепиться при замене другой вкладки.
    await openSettings(browser, "controls");
    await tap('[name="nav-calendar"]');
    assert.equal((await tabs())[2], "budget");
    await edit();
    await choose(browser, "nav-tab-5", "Заметки");
    await tap('[data-testid="save-tabs"]');
    await tap('[name="nav-calendar"]');
    assert.deepEqual(await tabs(), [...before.slice(0, 4), "notes"]);
    await tap('[data-testid="nav-reset"]');
    assert.deepEqual(await tabs(), before);
    await edit();
    await choose(browser, "nav-tab-1", "Бюджет");
    await browser.keys("Escape");
    await browser.$('[name="nav-tab-1"]').waitForExist({ reverse: true });
    assert.deepEqual(await tabs(), before);
    await edit();
    await choose(browser, "nav-tab-1", "Бюджет");
    await tap('[data-testid="save-tabs"]');
    assert.deepEqual(await tabs(), ["budget", ...before.slice(1)]);
    await openSection(browser, "Бюджет");
    await browser.keys(["Control", "1"]);
    await browser.$('main[data-section="home"]').waitForDisplayed();
    await openSection(browser, "Бюджет");
    await openSection(browser, "Главная");
  } finally {
    await openSettings(browser, "controls");
    const reset = await browser.$('[data-testid="nav-reset"]');
    if (await reset.isExisting()) await tap('[data-testid="nav-reset"]');
    assert.deepEqual(await tabs(), before);
  }
});

test("форма операции: комментарий без «Ещё», свой счёт по умолчанию (0.31)", async () => {
  await openSettings(browser, "controls");
  await browser.$('[data-testid="txn-form-card"]').waitForExist({ timeout: 5000 });
  try {
    await tap('[name="pinNote"]');
    // Счёт по умолчанию — последний в списке (не тот, что подставился бы сам).
    const want = await browser.execute(() => {
      const sel = document.querySelector('[name="formAccount"]');
      const opt = sel.options[sel.options.length - 1];
      return opt.value;
    });
    const sel = await browser.$('[name="formAccount"]');
    await selectValue(browser, sel, want);
    await openSection(browser, "Главная");
    await click(browser, "+ Расход");
    await browser.$('[role="dialog"] [name="note"]').waitForDisplayed({ timeout: 5000 });
    assert.equal(await (await browser.$('[role="dialog"] [name="account"]')).getValue(), want, "счёт из настройки");
    await browser.keys("Escape");
    await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  } finally {
    if (await browser.$('[role="dialog"]').isExisting()) await browser.keys("Escape");
    await openSettings(browser, "controls");
    const reset = await browser.$('[data-testid="txn-form-reset"]');
    if (await reset.isExisting()) await tap('[data-testid="txn-form-reset"]');
  }
  await browser.$('[data-testid="txn-form-reset"]').waitForExist({ reverse: true, timeout: 5000 });
});

test("своя шапка «Операций»: выписку в «⋯», шаблон в шапку, как было (0.32)", async () => {
  await openSection(browser, "Операции");
  await browser.$('[data-testid="txn-import"]').waitForExist({ timeout: 5000 });
  try {
    await clickControl(browser, await browser.$('[data-testid="head-more"]'), "Ещё действия");
    await tap('[data-head="import"]');
    await browser.$('[data-testid="txn-import"]').waitForExist({ reverse: true, timeout: 5000 });
    // Скрытая кнопка не пропала: она в «⋯» и открывает то же окно.
    await tap('//*[@data-testid="head-menu"]//button[@role="menuitem" and normalize-space()="Загрузить выписку"]');
    await browser.$('[role="dialog"]').waitForDisplayed({ timeout: 5000 });
    await browser.keys("Escape");
    await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
    // Шаблон из примера — кнопкой в шапке.
    await clickControl(browser, await browser.$('[data-testid="head-more"]'), "Ещё действия");
    const tpl = await browser.$('[data-testid="head-menu"] [data-head^="tpl:"]');
    if (await tpl.isExisting()) {
      await tpl.click();
      await browser.$('[data-testid="head-template"]').waitForExist({ timeout: 5000 });
    }
  } finally {
    if (await browser.$('[role="dialog"]').isExisting()) await browser.keys("Escape");
    if (!(await browser.$('[data-testid="head-menu"]').isExisting())) {
      await clickControl(browser, await browser.$('[data-testid="head-more"]'), "Ещё действия");
    }
    const reset = await browser.$('[data-testid="head-reset"]');
    if (await reset.isExisting()) await reset.click();
  }
  await browser.$('[data-testid="txn-import"]').waitForExist({ timeout: 5000 });
  assert.equal(await browser.$('[data-testid="head-template"]').isExisting(), false);
  await browser.keys("Escape");
  await openSection(browser, "Настройки");
});

test("вид: компактно и синий акцент сразу видны, возвращаются обратно (0.32)", async () => {
  await openSettings(browser, "appearance");
  await browser.$('[data-testid="accent-pick"]').waitForExist({ timeout: 5000 });
  const attr = (name) => browser.execute((n) => document.documentElement.dataset[n] ?? "", name);
  const initialAccent = await attr("accent");
  const initialDensity = await attr("density");
  try {
    await tap('[data-testid="accent-pick"] [data-accent="blue"]');
    await browser.waitUntil(async () => (await attr("accent")) === "blue", { timeout: 5000, timeoutMsg: "акцент не сменился" });
    await (await browser.$('[name="uiDensity"]')).selectByAttribute("value", "compact");
    await browser.waitUntil(async () => (await attr("density")) === "compact", { timeout: 5000, timeoutMsg: "плотность не сменилась" });
  } finally {
    await tap('[data-testid="accent-pick"] [data-accent="mint"]');
    await browser.waitUntil(async () => (await attr("accent")) === "mint", { timeout: 5000 });
    await tap(`[data-testid="accent-pick"] [data-accent="${initialAccent}"]`);
    await (await browser.$('[name="uiDensity"]')).selectByAttribute("value", initialDensity || "normal");
  }
  await browser.waitUntil(async () => (await attr("accent")) === initialAccent && (await attr("density")) === initialDensity, { timeout: 5000, timeoutMsg: "вид не вернулся" });
});

test("Главная: карточка в половину ширины и обратно (0.32)", async () => {
  await openSection(browser, "Главная");
  const tiles = '[data-block="tiles"]';
  await browser.$(tiles).waitForExist({ timeout: 5000 });
  const isHalf = () => browser.execute((sel) => document.querySelector(sel)?.classList.contains("half") ?? false, tiles);
  await click(browser, "Настроить Главную");
  try {
    await tap(`${tiles} [data-testid="home-half"]`);
    await browser.waitUntil(isHalf, { timeout: 5000, timeoutMsg: "карточка не стала половинной" });
    await saveHomeEditor(browser);
    await browser.waitUntil(isHalf, { timeout: 5000, timeoutMsg: "после сохранения карточка во всю ширину" });
    await click(browser, "Настроить Главную");
  } finally {
    if (await isHalf()) await tap(`${tiles} [data-testid="home-half"]`);
    await browser.waitUntil(async () => !(await isHalf()), { timeout: 5000, timeoutMsg: "половина не снялась" });
    await saveHomeEditor(browser);
  }
});

test("свои клавиши: доход на Ctrl+I, занятое не принимается, как было (0.32)", async () => {
  await openSettings(browser, "controls");
  await browser.$('[data-testid="keys-card"]').waitForExist({ timeout: 5000 });
  try {
    await tap('[data-testid="key-newIncome"]');
    await waitContent(browser, '[data-testid="key-newIncome"]', /Нажмите/);
    await browser.keys(["Control", "t"]);
    await waitContent(browser, '[data-testid="keys-msg"]', /Ctrl\+T уже занято: «Новый перевод»/);
    await browser.keys(["Control", "i"]);
    await waitContent(browser, '[data-testid="key-newIncome"]', /Ctrl\+I/);
    await browser.execute(() => document.activeElement?.blur());
    await browser.keys(["Control", "i"]);
    await browser.$('[role="dialog"]').waitForDisplayed({ timeout: 5000 });
    assert.match(await browser.execute(() => document.querySelector('[role="dialog"] [role="tab"][aria-selected="true"]')?.textContent ?? ""), /Доход/);
    await browser.keys("Escape");
    await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
  } finally {
    if (await browser.$('[role="dialog"]').isExisting()) await browser.keys("Escape");
    const reset = await browser.$('[data-testid="keys-reset"]');
    if (await reset.isExisting()) await reset.click();
  }
  await browser.$('[data-testid="keys-reset"]').waitForExist({ reverse: true, timeout: 5000 });
});

test("своя Главная: скрыть карточку, переставить, вернуть как было", async () => {
  await showAllHomeCards(browser);
  await browser.$('[data-testid="home-spend"]').waitForDisplayed({ timeout: 5000 });
  await click(browser, "Настроить Главную");
  await browser.$('//*[@data-block="templates"]//button[normalize-space()="Скрыть"]').click();
  await browser.$('[data-block="templates"]').waitForExist({ reverse: true, timeout: 5000 });
  const lower = await browser.$('button[aria-label="Ниже: Быстрый ввод"]');
  await clickControl(browser, lower, "Опустить быстрый ввод");
  await browser.waitUntil(async () => (await browser.$('[data-testid="home-block"]').getAttribute("data-block")) === "summary", {
    timeout: 5000,
    timeoutMsg: "«Быстрый ввод» не опустился ниже",
  });
  // Перетаскивание карточки: «Напоминания» — в самый верх.
  await pointerDrag(browser, '[data-block="reminders"] .home-block-bar', '[data-block="summary"] .home-block-bar');
  await browser.waitUntil(async () => (await browser.$('[data-testid="home-block"]').getAttribute("data-block")) === "reminders", { timeout: 5000 });
  await saveHomeEditor(browser);
  assert.equal(await browser.$('//main//h2[normalize-space()="Шаблоны"]').isExisting(), false, "шаблоны скрыты");
  // Настройка сохраняется: после перезагрузки порядок тот же.
  await browser.refresh();
  await browser.$('//main//h1[normalize-space()="Главная"]').waitForDisplayed({ timeout: 10000 });
  assert.equal(await browser.$("main .home-block").getAttribute("data-block"), "reminders");
  await click(browser, "Настроить Главную");
  await tap('[data-testid="home-cards-default"]');
  await browser.waitUntil(async () => (await browser.$('[data-testid="home-block"]').getAttribute("data-block")) === "free", { timeout: 5000 });
  await saveHomeEditor(browser);
  await browser.$('.home-grid > [data-block="free"].half [data-testid="home-free"]').waitForDisplayed();
  await browser.$('.home-grid > [data-block="accounts"].half [data-testid="home-account"]').waitForExist();
  await browser.$('.home-grid > [data-block="tiles"]:not(.half) [data-testid="month-income"]').waitForExist();
  const firstBlocks = await browser.execute(() => [...document.querySelectorAll('.home-grid > [data-block]')].slice(0, 6).map((el) => el.dataset.block));
  assert.deepEqual(firstBlocks, ["free", "accounts", "days", "recent", "actions", "tiles"]);
  assert.equal(await browser.$('//main//h2[normalize-space()="Шаблоны"]').isExisting(), false);
  // Настройки открывают тот же редактор и каталог.
  await openSettings(browser, "appearance");
  await click(browser, "Настроить Главную");
  await addHomeCard(browser, "templates");
  await saveHomeEditor(browser);
  await browser.$('//main//h2[normalize-space()="Шаблоны"]').waitForDisplayed({ timeout: 5000 });
  await openSettings(browser, "appearance");
  await click(browser, "Настроить Главную");
  await tap('[data-testid="home-catalog-open"]');
  await tap('[data-testid="home-cards-all"]');
  await browser.waitUntil(async () => (await browser.$('[data-testid="home-save"]')).isFocused(), {
    timeout: 5000, timeoutMsg: "после добавления всех карточек фокус остаётся в редакторе на кнопке сохранения",
  });
  await saveHomeEditor(browser);
  await browser.$('[data-testid="home-spend"]').waitForDisplayed({ timeout: 5000 });
});

for (const pulse of [false, true]) {
  test(`счёт, перетащенный на категорию «Куда тратите», открывает расход с этим счётом · ${pulse ? "Пульс 2.0" : "прежняя раскладка"}`, async t => {
    if (pulse) {
      // В Xvfb 1280×800 нижний край окна высотой 1000 недоступен указателю.
      // Весь жест, включая автопрокрутку, должен проходить на видимом экране.
      await resizeAppWindow(browser, 1200, 720);
      t.after(() => resizeAppWindow(browser, 1280, 1000));
    }
    // У каждого варианта собственная подготовка, даже если проверка сброса остановилась в редакторе.
    await showAllHomeCards(browser);
    await browser.$('.home-account-list [data-testid="home-account"]').waitForDisplayed();
    if (pulse) {
      await click(browser, "Настроить Главную");
      await tap('[data-testid="home-preview-open"]');
      await tap('[data-testid="home-preview-pulse"]');
      await saveHomeEditor(browser);
      await browser.$('.pulse-account-rows [data-drag-source="spend-account"]').waitForDisplayed();
    }

    const source = '[data-testid="home-account"]:first-child';
    const target = '[data-testid="spend-chip"][data-category="Общепит"]';
    const cancel = async () => {
      await browser.keys("Escape");
      await browser.$('[role="dialog"]').waitForExist({ timeout: 5000, reverse: true });
    };
    const picked = async (name) => {
      const field = await browser.$(`[role="dialog"] select[name="${name}"]`);
      await field.waitForExist({ timeout: 5000 });
      return browser.execute((el) => el.selectedOptions[0]?.text.trim(), field);
    };
    await clickControl(browser, await browser.$('[data-testid="spend-chip"][data-category="Такси"]'), "Такси");
    assert.equal(await picked("category"), "Такси");
    await cancel();
    const handle = pulse ? source + ' button[data-drag-source="spend-account"]' : source;
    await pointerDrag(browser, handle, target, { checkPageScroll: pulse });
    assert.equal(await picked("category"), "Общепит");
    assert.match(await picked("account"), /^Наличные/);
    await cancel();

    // После жеста новый клик или Enter по счёту по-прежнему открывает его журнал.
    await clickControl(browser, await browser.$(source), "Наличные");
    await waitText(browser, '[data-testid="chip-account"]', /Наличные/);
    await openSection(browser, "Главная");
    const button = await browser.$(source + " button");
    await button.waitForExist({ timeout: 5000 });
    await browser.execute(el => el.focus(), button);
    await browser.keys("Enter");
    await waitText(browser, '[data-testid="chip-account"]', /Наличные/);
    await openSection(browser, "Главная");
  });
}

test("Ctrl+6 меняет назначение сразу после отключения раздела в настройках", async () => {
  await openSettings(browser, "controls");
  const box = '[name="module-forecast"]';
  const toggle = async enabled => {
    await clickControl(browser, await browser.$(box), "Переключить «Взгляд вперёд»");
    await browser.waitUntil(async () => (await browser.$(box).isSelected()) === enabled, { timeout: 5000 });
  };
  assert.equal(await browser.$(box).isSelected(), true);
  try {
    await toggle(false);
    await browser.keys(["Control", "6"]);
    await browser.$('main[data-section="accounts"]').waitForDisplayed({ timeout: 5000 });
  } finally {
    await openSettings(browser, "controls");
    if (!(await browser.$(box).isSelected())) await toggle(true);
  }
  await browser.keys(["Control", "6"]);
  await browser.$('main[data-section="forecast"]').waitForDisplayed({ timeout: 5000 });
});

test("таблица операций: маска переключается сразу у всех строк открытого журнала", async () => {
  await openSection(browser, "Операции");
  await tap('//*[@data-testid="period"]//button[normalize-space()="Прошлый"]');
  const cells = '[data-testid="txn-row"] td.num';
  await waitText(browser, cells, /₽/);
  const values = () => browser.execute(sel => [...document.querySelectorAll(sel)].map(td => td.textContent.trim()), cells);
  const before = await values();
  assert.ok(before.length > 1);
  try {
    await browser.keys(["Control", "h"]);
    await browser.waitUntil(async () => {
      const current = await values();
      return current.length === before.length && current.every(value => value.includes("•••") && !/\d/.test(value));
    }, { timeout: 5000 });
  } finally {
    if ((await values())[0]?.includes("•••")) await browser.keys(["Control", "h"]);
  }
  await waitText(browser, cells, /₽/);
  assert.deepEqual(await values(), before);
});

test("таблица операций: столбец «Получатель», порядок по сумме, группы по категориям, как было (0.32)", async () => {
  await openSection(browser, "Операции");
  await tap('//*[@data-testid="period"]//button[normalize-space()="Прошлый"]');
  await browser.$('[data-testid="txn-row"]').waitForExist({ timeout: 5000 });
  const amounts = () =>
    browser.execute(() =>
      [...document.querySelectorAll('[data-testid="txn-row"] td.num')].map((td) => Math.abs(Number(td.textContent.replace(/[^\d,-]/g, "").replace(",", ".")) || 0)),
    );
  try {
    await tap('[data-testid="table-view"]');
    await tap('[data-testid="table-menu"] [data-col="payee"]');
    await waitContent(browser, ".txn-table .txn-head", /Получатель/);
    assert.ok(await browser.$('.txn-head th[scope="col"] [data-sort="amount"]').isExisting());
    // Сумма по убыванию — нажатием на заголовок; порядок делает ядро для всего списка.
    await browser.keys("Escape");
    await tap('.txn-table th [data-sort="amount"]');
    await browser.waitUntil(
      async () => {
        const a = await amounts();
        return a.length > 1 && a.every((x, i) => i === 0 || a[i - 1] >= x);
      },
      { timeout: 5000, timeoutMsg: "строки не встали по сумме" },
    );
    await tap('[data-testid="table-view"]');
    await tap('[data-testid="table-menu"] [data-group="category"]');
    await browser.$('[data-testid="txn-group"]').waitForExist({ timeout: 5000 });
  } finally {
    if (!(await browser.$('[data-testid="table-menu"]').isExisting())) await tap('[data-testid="table-view"]');
    const reset = await browser.$('[data-testid="table-reset"]');
    if (await reset.isExisting()) await reset.click();
    await browser.keys("Escape");
  }
  await browser.$('[data-testid="txn-group"]').waitForExist({ reverse: true, timeout: 5000 });
  assert.equal(await browser.execute(() => document.querySelector(".txn-table .txn-head")?.textContent.includes("Получатель")), false);
  await openSection(browser, "Настройки");
});

test("тонкие настройки: суммы кодом валюты, неделя с воскресенья, как было (0.32)", async () => {
  await openSettings(browser, "general");
  const card = await browser.$('[data-testid="fine-card"]');
  await card.waitForExist({ timeout: 5000 });
  try {
    if (!(await browser.execute(() => document.querySelector('[data-testid="fine-card"]').open))) await tap('[data-testid="fine-card"] summary');
    await (await browser.$('[name="fineCode"]')).selectByAttribute("value", "1");
    await (await browser.$('[name="fineWeek"]')).selectByAttribute("value", "sun");
    await openSection(browser, "Главная");
    await waitContent(browser, "main", /\d[\s\u00a0\u202f]RUB/);
    await openSection(browser, "Календарь");
    await waitContent(browser, '[data-testid="calendar"] .cal-weekday', /^Вс$/);
  } finally {
    await openSettings(browser, "general");
    if (!(await browser.execute(() => document.querySelector('[data-testid="fine-card"]').open))) await tap('[data-testid="fine-card"] summary');
    const reset = await browser.$('[data-testid="fine-reset"]');
    if (await reset.isExisting()) await reset.click();
  }
  await browser.$('[data-testid="fine-reset"]').waitForExist({ reverse: true, timeout: 5000 });
});

test("значок и цвет категории: автоматически, вручную и без значка", async () => {
  const row = (n) => `//*[@data-testid="category-item" and @data-name="${n}"]`;
  const edit = (n) => browser.execute((x) => document.evaluate(x, document, null, 9, null).singleNodeValue.click(), `${row(n)}//button[normalize-space()="Изменить"]`);
  const mark = (icon, color) => `//*[@data-testid="cat-mark" and @data-icon="${icon}" and @data-color="${color}"]`;
  const custom = mark("car", "sky");
  await openSection(browser, "Категории");
  await browser.$(row("Питание") + mark("shopping-cart", "olive")).waitForExist();
  try {
    await edit("Питание");
    await tap('[data-testid="icon-pick"] [data-icon="car"]');
    await tap('[data-testid="color-pick"] [data-color="sky"]');
    await save(browser);
    await browser.$(row("Питание") + custom).waitForExist();
    await browser.$(row("Магазины") + custom).waitForExist();
    await openSection(browser, "Операции");
    await browser.$('//tr[.//div[@class="main" and contains(normalize-space(), "Магазины")]]' + custom).waitForExist();
    await openSection(browser, "Категории");
    await edit("Питание");
    await tap('[data-testid="icon-pick"] [data-icon="none"]');
    await save(browser);
    await browser.$(`${row("Магазины")}//*[@data-testid="cat-mark"]`).waitForExist({ reverse: true });
    await browser.keys(["Control", "z"]);
    await browser.$(row("Магазины") + custom).waitForExist();
  } finally {
    await openSection(browser, "Категории");
    await browser.$(row("Питание")).waitForExist({ timeout: 5000 });
    await edit("Питание");
    await tap('[data-testid="icon-pick"] [data-icon="auto"]');
    await tap('[data-testid="color-pick"] [data-color="auto"]');
    await save(browser);
  }
  await browser.$(row("Питание") + mark("shopping-cart", "olive")).waitForExist();
});

test("готовые фильтры, «Найти похожие», слои дня и вид «Год» (Р3, Р5, Р6, Р7, 0.33)", async () => {
  const total = async () => Number(((await (await browser.$('[data-testid="txn-count"]')).getText()).match(/из\s+([\d\s ]+)/)?.[1] ?? "0").replace(/\D/g, ""));
  await openSection(browser, "Операции");
  await browser.$('[data-testid="txn-row"]').waitForExist({ timeout: 5000 });
  await clickControl(browser, await browser.$('//div[@data-testid="period"]//button[normalize-space()="Всё время"]'), "Всё время");
  await waitText(browser, '[data-testid="txn-count"]', /из/);
  const all = await total();
  // Р3: готовые фильтры внутри «Фильтров», плашкой с крестиком.
  const toggle = await browser.$('[data-testid="filters-toggle"]');
  const wasOpen = (await toggle.getAttribute("data-open")) === "true";
  if (!wasOpen) await toggle.click();
  await tap('[data-testid="quick-recurring"]');
  await browser.$('[data-testid="chip-quick-recurring"]').waitForExist({ timeout: 5000 });
  await browser.waitUntil(async () => (await total()) < all, { timeout: 5000, timeoutMsg: "«Повторяющиеся» не сузили список" });
  assert.ok((await total()) > 0, "в примере есть повторяющиеся получатели");
  await tap('[data-testid="quick-large"]');
  await waitText(browser, '[data-testid="chip-large"]', /Крупные: от 10[\s ]000/);
  await tap('[data-testid="chip-quick-recurring"] button');
  await tap('[data-testid="chip-large"] button');
  await browser.$('[data-testid="chip-large"]').waitForExist({ reverse: true, timeout: 5000 });
  await browser.waitUntil(async () => (await total()) === all, { timeout: 5000, timeoutMsg: "фильтры не снялись" });
  // Панель «Фильтры» запоминается в окне: возвращаем, как было, чтобы не менять раскладку другим тестам.
  if (!wasOpen) await toggle.click();
  // Р5: «Найти похожие» из меню правой кнопки, оттуда — шаблон.
  await browser.execute(() => {
    const r = document.querySelector('[data-testid="txn-row"] td');
    const b = r.getBoundingClientRect();
    r.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: b.x + 5, clientY: b.y + 5 }));
  });
  await tap('//*[@data-testid="context-menu"]//button[normalize-space()="Найти похожие…"]');
  await waitText(browser, '[data-testid="similar-count"]', /Найдено: [1-9]/);
  await tap('[data-testid="similar-by-amount"]');
  await waitText(browser, '[data-testid="similar-count"]', /Найдено: [1-9]/);
  await tap('[data-testid="similar-make-template"]');
  await waitText(browser, '[data-testid="similar-done"]', /Шаблон «.+» сохранён/);
  const byAmount = '[data-testid="similar-by-amount"]';
  await waitText(browser, byAmount, /\d/);
  await browser.keys(["Control", "h"]);
  try {
    await waitText(browser, byAmount, /•••/);
    const label = await browser.$(byAmount).getComputedLabel();
    assert.match(label, /Сумма/);
    assert.doesNotMatch(label, /\d/);
    await tap('[data-testid="similar-show-all"]');
    await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
    await waitText(browser, '[data-testid="chip-amount"]', /Точная сумма/);
    const removeLabel = await browser.$('[data-testid="chip-amount"] button').getComputedLabel();
    assert.match(removeLabel, /Точная сумма/);
    assert.doesNotMatch(removeLabel, /\d/);
    await waitText(browser, '[data-testid="txn-result-period"]', /За всё время/i);
  } finally {
    await browser.keys(["Control", "h"]);
  }
  await waitText(browser, '[data-testid="chip-amount"]', /Сумма:.*\d/);
  // Р6: слои дня в календаре включаются по отдельности.
  await openSection(browser, "Календарь");
  await browser.$('[data-testid="calendar"]').waitForExist({ timeout: 5000 });
  try {
    await tap('[data-testid="cal-layer-balance"]');
    await browser.$('[data-testid="cal-balance"]').waitForExist({ timeout: 5000 });
    await tap('[data-testid="cal-layer-expense"]');
    await browser.waitUntil(() => browser.execute(() => !document.querySelector('[data-testid="calendar"] .chips .minus')), { timeout: 5000, timeoutMsg: "траты не скрылись" });
  } finally {
    for (const k of ["balance", "expense"]) {
      const b = await browser.$(`[data-testid="cal-layer-${k}"]`);
      if ((await b.getAttribute("aria-pressed")) !== (k === "expense" ? "true" : "false")) await b.click();
    }
  }
  await browser.$('[data-testid="cal-balance"]').waitForExist({ reverse: true, timeout: 5000 });
  // Р7: «Год» — тепловая карта, день открывает свою панель.
  await tap('//div[contains(@class,"cal-tabs")]//button[normalize-space()="Год"]');
  await browser.$('[data-testid="year-heat"]').waitForExist({ timeout: 5000 });
  assert.ok((await browser.execute(() => document.querySelectorAll('[data-testid="heat-day"]').length)) >= 365);
  const spentDate = await browser.$('[data-testid="heat-day"]:not([data-level="0"])').getAttribute("data-date");
  const heatDay = await browser.$(`[data-testid="heat-day"][data-date="${spentDate}"]`);
  const visibleTitle = await heatDay.getAttribute("title");
  const visibleLabel = await heatDay.getAttribute("aria-label");
  assert.match(visibleTitle, /₽/);
  assert.match(visibleLabel, /₽/);
  await browser.keys(["Control", "h"]);
  try {
    await waitText(browser, '[data-testid="year-total"]', /•••/);
    assert.doesNotMatch(await browser.$('[data-testid="year-total"]').getText(), /₽/);
    for (const hidden of [await heatDay.getAttribute("title"), await heatDay.getAttribute("aria-label")]) {
      assert.ok(hidden && hidden !== visibleTitle && hidden !== visibleLabel);
      assert.doesNotMatch(hidden, /₽/);
    }
  } finally {
    await browser.keys(["Control", "h"]);
  }
  await waitText(browser, '[data-testid="year-total"]', /₽/);
  assert.equal(await heatDay.getAttribute("title"), visibleTitle);
  assert.equal(await heatDay.getAttribute("aria-label"), visibleLabel);
  await tap('[data-testid="heat-day"].today');
  await browser.$('[data-testid="day-panel"]').waitForExist({ timeout: 5000 });
  await tap('//div[contains(@class,"cal-tabs")]//button[normalize-space()="Месяц"]');
});
