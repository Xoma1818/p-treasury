import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { click, clickControl, openSection, openSettings, start, stop } from "./app.mjs";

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
