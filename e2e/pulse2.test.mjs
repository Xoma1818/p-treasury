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

for (const bank of [false, true]) {
  test("день на графике открывает журнал на ту же дату в режиме " + (bank ? "банка" : "Kazna"), async () => {
    await openSection(browser, "Главная");
    const mode = await field("home-bank-mode");
    await mode.waitForExist();
    if (await mode.getAttribute("aria-checked") !== String(bank)) {
      await clickControl(browser, mode, "Как в банке");
      await browser.waitUntil(async () => await mode.getAttribute("aria-checked") === String(bank));
    }
    const selector = '[data-testid="home-days"] .ps-days button:last-child';
    const day = browser.$(selector);
    await day.waitForDisplayed();
    const label = (await day.getAttribute("aria-label")).replace("Операции за ", "");
    const date = label.includes(".") ? label.split(".").reverse().join("-") : label;
    await press(selector);
    await field("txn-bank-mode").waitForExist();
    await browser.waitUntil(async () => await browser.$('[name="dateFrom"]').getValue() === date);
    assert.equal(await browser.$('[name="dateTo"]').getValue(), date);
    assert.equal(await field("txn-bank-mode").getAttribute("aria-checked"), String(bank));
  });
}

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
