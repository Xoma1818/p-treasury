import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { click, clickControl, fill, openSection, openSettings, saveHomeEditor, start, stop, waitText } from "./app.mjs";

let browser;
const field = id => browser.$('[data-testid="' + id + '"]');
const press = async selector => clickControl(browser, await browser.$(selector), selector);

before(async () => {
  ({ browser } = await start(undefined, { homeDefaults: true }));
  await browser.$("//h1[normalize-space()='Основная валюта']").waitForDisplayed({ timeout: 14000 });
  await click(browser, "Посмотреть на примере");
  await field("pulse-free").waitForDisplayed({ timeout: 14000 });
});
after(async () => { await stop(browser); });

// Настоящее нажатие мыши важно для проверки одиночного click после отпускания.
async function dragAcross(selector, target) {
  await browser.$(selector).waitForDisplayed();
  const { x, y, end } = await browser.execute((selector, target) => {
    const source = document.querySelector(selector);
    source.scrollIntoView({ block: "center", behavior: "instant" });
    const center = el => {
      const box = el.getBoundingClientRect();
      return Math.floor(box.left + box.width / 2);
    };
    const bounds = source.getBoundingClientRect();
    const x = center(source);
    return { x, y: Math.floor(bounds.top + bounds.height / 2),
      end: typeof target === "number" ? x + target : center(document.querySelector(target)) };
  }, selector, target);
  try {
    await browser.performActions([{ type: "pointer", id: "range", parameters: { pointerType: "mouse" }, actions: [
      { type: "pointerMove", duration: 0, origin: "viewport", x, y },
      { type: "pointerDown", button: 0 },
      { type: "pointerMove", duration: 180, origin: "viewport", x: end, y },
      { type: "pointerUp", button: 0 },
    ] }]);
  } finally { await browser.releaseActions(); }
}

test("ручка ширины работает мышью и клавишами, Esc возвращает исходный макет", async () => {
  await openSection(browser, "Главная");
  await press('[data-testid="home-customize"]');
  const card = '.home-grid [data-block="days"]';
  const handle = card + ' [data-testid="home-resize"]';
  await dragAcross(handle, -40);
  await browser.$(card + ".half").waitForExist();
  await browser.waitUntil(async () => await browser.$(handle).isFocused());
  await browser.keys("ArrowRight");
  await browser.$(card + ":not(.half)").waitForExist();
  await browser.$(card + ' [data-testid="home-auto"]').waitForExist();
  await browser.keys("Escape");
  await field("home-customize").waitForDisplayed();
  await browser.$('.home-grid[data-pulse-trio]').waitForExist();
  await browser.waitUntil(async () => await field("home-customize").isFocused());
});

test("треть и две трети строки можно выбрать с клавиатуры, примерить и сохранить", async () => {
  await openSection(browser, "Главная");
  const card = id => `.home-grid > [data-block="${id}"]`;
  const days = card("days"), recent = card("recent");
  await press('[data-testid="home-customize"]');
  await press(days + ' [data-width="third"]');
  await press(recent + ' [data-width="half"]');
  await browser.keys("ArrowRight");
  await browser.$(recent + ' [data-width="twoThirds"][aria-pressed="true"]').waitForExist();
  assert.ok(await browser.$(recent + ' [data-width="twoThirds"]').isFocused());
  await press('[data-testid="home-preview-open"]');
  await browser.$('.home-grid[data-preview="mine"] > [data-block="days"].third').waitForExist();
  await press('[data-testid="home-preview-pulse"]');
  await browser.$(".home-grid[data-pulse-trio]").waitForExist();
  await press('[data-testid="home-preview-mine"]');
  await saveHomeEditor(browser);
  await browser.refresh();
  await browser.$(days + ".third").waitForExist();
  await browser.$(recent + ".twoThirds").waitForExist();
  await press('[data-testid="home-customize"]');
  await press('[data-testid="home-cards-default"]');
  await saveHomeEditor(browser);
  await browser.$(".home-grid[data-pulse-trio]").waitForExist();
});

test("предпросмотр меню показывает реальные сочетания, отмена сохраняет прежний порядок", async () => {
  await openSettings(browser, "controls");
  const key = () => browser.execute(() => localStorage.getItem("kazna.navLayout"));
  const original = await key();
  const home = '[data-testid="nav-order-home"]';
  const move = async () => {
    await press('[data-testid="nav-preview"]');
    await browser.waitUntil(() => browser.execute(s => document.activeElement?.closest("li")?.matches(s), home));
    await browser.keys(["Alt", "ArrowDown"]);
    await waitText(browser, home + " kbd", /Ctrl\+2/);
    await waitText(browser, '[data-testid="nav-preview-layout"]', /Главная/);
  };
  await move();
  assert.equal(await key(), original);
  await browser.keys("Escape");
  await waitText(browser, home + " kbd", /Ctrl\+1/);
  assert.equal(await key(), original);
  await browser.waitUntil(async () => await field("nav-preview").isFocused());
  await move();
  await press('[data-testid="nav-apply"]');
  assert.equal(JSON.parse(await key()).order[1], "home");
  await browser.keys(["Control", "1"]);
  await browser.$('main[data-section="transactions"]').waitForDisplayed();
  await openSettings(browser, "controls");
  await press('[data-testid="nav-reset"]');
  await waitText(browser, home + " kbd", /Ctrl\+1/);
});

test("журнал возвращает фокус в строку и к быстрому повтору, ошибка оставляет черновик", async () => {
  await openSection(browser, "Операции");
  const repeat = '[data-testid="txn-repeat-today"]';
  const trigger = browser.$(repeat);
  await trigger.waitForExist();
  const before = await browser.execute(button => {
    const row = button.closest("tr");
    row.scrollIntoView({ block: "center", behavior: "instant" });
    row.focus({ preventScroll: true });
    return { top: scrollY, id: row.dataset.txnId, period: document.querySelector("#txn-results-title").textContent };
  }, await trigger);
  const row = browser.$(`tr[data-txn-id="${before.id}"]`);
  await browser.keys("Enter");
  await browser.$('[role="dialog"][data-side] form.txn-editor').waitForDisplayed();
  await browser.keys("Escape");
  await browser.waitUntil(async () => await row.isFocused());
  assert.ok(Math.abs(await browser.execute(() => scrollY) - before.top) < 2);
  await browser.keys(["Shift", "F10"]);
  await field("context-menu").waitForDisplayed();
  await browser.keys("Escape");
  await browser.waitUntil(async () => await row.isFocused());
  await browser.execute(el => el.focus(), await trigger);
  await browser.keys("Enter");
  const editor = '[role="dialog"][aria-label="Новая операция"] .txn-editor';
  await browser.$(editor).waitForDisplayed();
  assert.equal(await browser.$(editor + ' [name="date"]').getValue(), await browser.execute(() => {
    const now = new Date();
    return new Date(now.getTime() - now.getTimezoneOffset() * 60000).toISOString().slice(0, 10);
  }));
  await fill(browser, "amount", "0");
  await press(editor + ' button[type="submit"]');
  await waitText(browser, editor + ' [role="alert"]', /Введите сумму больше нуля/);
  await click(browser, "Отмена", '//*[@role="dialog"]');
  await browser.waitUntil(async () => await trigger.isFocused());
  assert.equal(await browser.$("#txn-results-title").getText(), before.period);
});

test("смена первой вкладки сохраняется, Главная остаётся доступной в «Ещё»", async () => {
  async function replaceFirst(value) {
    await press('[data-testid="nav-more"]');
    await press('[data-testid="customize-tabs"]');
    await browser.$('[name="nav-tab-1"]').selectByAttribute("value", value);
    await press('[data-testid="save-tabs"]');
    await browser.$('.pulse-tab[data-section="' + value + '"]').waitForDisplayed();
  }
  await replaceFirst("budget");
  await browser.refresh();
  await browser.$('.pulse-tab[data-section="budget"]').waitForDisplayed();
  await openSection(browser, "Бюджет");
  await openSection(browser, "Главная");
  await field("pulse-free").waitForDisplayed();
  await replaceFirst("home");
});

for (const [section, chart] of [["Главная", "home-days"], ["Отчёты", "report-days"]]) {
  test(section + " открывает журнал на дату с графика в режиме Kazna", async () => {
    await openSection(browser, section);
    const selector = '[data-testid="' + chart + '"] .ps-days button:last-child';
    const day = browser.$(selector);
    await day.waitForDisplayed();
    const label = (await day.getAttribute("aria-label")).replace("Операции за ", "");
    const date = label.includes(".") ? label.split(".").reverse().join("-") : label;
    await press(selector);
    await field("txn-bank-mode").waitForExist();
    await browser.waitUntil(async () => await browser.$('[name="dateFrom"]').getValue() === date);
    assert.equal(await browser.$('[name="dateTo"]').getValue(), date);
    assert.equal(await field("txn-bank-mode").getAttribute("aria-checked"), "false");
    if (chart === "report-days") {
      await press('[data-testid="back-to-report"]');
      await browser.waitUntil(async () => await browser.$(selector).isFocused());
    }
  });
}

test("диапазон столбцов в обратном направлении открывает обе даты, возврат восстанавливает фокус", async () => {
  await openSection(browser, "Отчёты");
  const chart = '[data-testid="report-days"]';
  await press(chart + ' button[aria-label="Столбцы"]');
  const start = chart + ' .ps-days button:nth-child(3)';
  const end = chart + ' .ps-days button:nth-child(9)';
  await browser.$(end).waitForDisplayed();
  const from = await browser.$(start).getAttribute("data-date");
  const to = await browser.$(end).getAttribute("data-date");
  await dragAcross(end, start);
  await field("txn-bank-mode").waitForExist();
  await browser.waitUntil(async () => await browser.$('[name="dateFrom"]').getValue() === from);
  assert.equal(await browser.$('[name="dateTo"]').getValue(), to);
  await press('[data-testid="back-to-report"]');
  await browser.waitUntil(async () => await browser.$(start).isFocused());
  await browser.keys(["Shift", "ArrowRight"]);
  await browser.waitUntil(async () => (await browser.$$(chart + ' .ps-days [data-selected]')).length === 2);
  await browser.keys("Escape");
  await browser.$(chart + ' .ps-days [data-selected]').waitForExist({ reverse: true });
  await press(chart + ' button[aria-label="Линии"]');
});

test("без выписки и линии, и категории показывают пустую банковскую выборку", async () => {
  await openSection(browser, "Главная");
  await press('[data-testid="home-bank-mode"]');
  const chart = '[data-testid="home-days"]';
  await browser.waitUntil(async () => (await browser.$(chart).getText()).includes("Загрузите выписку"));
  await press(chart + ' button[aria-label="Категории"]');
  await browser.waitUntil(async () => (await browser.$(chart).getText()).includes("Категории выписки"));
  assert.ok((await browser.$(chart).getText()).includes("Загрузите выписку"));
  assert.equal(await browser.$(chart + " .ps-list").isExisting(), false);
  assert.equal(await browser.$(chart + " .ps-amount").isExisting(), false);
  await press(chart + ' button[aria-label="Линии"]');
  await press('[data-testid="home-bank-mode"]');
});

test("тепловая карта не меняет счёт и период графика и открывает выбранный стрелками день", async () => {
  await openSection(browser, "Главная");
  const chart = '[data-testid="home-days"]';
  const period = chart + ' select[aria-label="Период графика расходов"]';
  const account = chart + ' select[aria-label="Счёт графика расходов"]';
  const heat = chart + ' button[aria-label="Тепловая карта"]';
  await browser.waitUntil(async () => (await browser.$$(account + " option")).length > 1);
  await browser.$(account).selectByIndex(1);
  const chosen = await browser.$(account).getValue();
  assert.ok(chosen);
  await browser.$(period).selectByAttribute("value", "week");
  await press(heat);
  const cell = chart + ' [data-testid="heat-cell"]';
  await field("heat-count").waitForDisplayed();
  assert.match(await field("heat-count").getText(), /\d+ .+ без трат/);
  const current = await browser.$(cell + '[aria-current="date"]').getAttribute("data-date");
  const [year, month] = current.split("-").map(Number);
  assert.equal((await browser.$$(cell)).length, new Date(year, month, 0).getDate());
  assert.equal(await browser.$(period).isExisting(), false);
  assert.equal(await browser.$(account).isExisting(), false);
  assert.ok((await browser.$(chart).getText()).includes("все счета без своих переводов"));
  await press(chart + ' button[aria-label="Линии"]');
  assert.equal(await browser.$(period).getValue(), "week");
  assert.equal(await browser.$(account).getValue(), chosen);
  await press(heat);
  await browser.$(cell).waitForDisplayed();
  await browser.execute(s => document.querySelector(s).focus(), cell);
  await browser.keys("ArrowDown");
  const eighth = current.slice(0, 8) + "08";
  assert.ok(await browser.$(cell + '[data-date="' + eighth + '"]').isFocused());
  await browser.keys("Enter");
  await browser.$('[data-testid="cal-day"][data-date="' + eighth + '"][aria-pressed="true"]').waitForDisplayed();
});

test("свободная сумма скрывается, выбор уменьшенного движения переживает перезагрузку", async () => {
  await openSection(browser, "Главная");
  const amount = () => field("home-free").getText();
  await browser.waitUntil(async () => (await amount()).includes("₽"));
  await press('[data-testid="hide-amounts"]');
  await browser.waitUntil(async () => !/\d/.test(await amount()));
  await press('[data-testid="hide-amounts"]');
  await browser.waitUntil(async () => (await amount()).includes("₽"));
  await openSettings(browser, "appearance");
  await press('button[name="uiMotion"]');
  await browser.$('html[data-motion="reduce"]').waitForExist();
  await browser.refresh();
  await browser.$("main.content").waitForDisplayed();
  assert.equal(await browser.$("html").getAttribute("data-motion"), "reduce");
});
