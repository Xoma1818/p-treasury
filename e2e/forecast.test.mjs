// «Взгляд вперёд» (0.18): прогноз на 12 месяцев, сценарий «что если» и поток денег на настоящем окне.
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { start, stop, openSection, onboard, fill, choose, click, clickControl, save, waitText, waitCount, money } from "./app.mjs";

const MONTHS = ["Январь", "Февраль", "Март", "Апрель", "Май", "Июнь", "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь"];
const now = new Date();
const monthName = (delta) => MONTHS[(now.getMonth() + delta) % 12];
const PREP = ["январе", "феврале", "марте", "апреле", "мае", "июне", "июле", "августе", "сентябре", "октябре", "ноябре", "декабре"];

let browser;
before(async () => {
  ({ browser } = await start());
  await onboard(browser, [
    { name: "Наличные", balance: "0" },
    { name: "Карта", balance: "100000" },
  ]);
});
after(async () => {
  await stop(browser);
});

test("без истории прогноз ровный: 100 000 ₽ все 12 месяцев, денег хватает", async () => {
  await openSection(browser, "Взгляд вперёд");
  await waitText(browser, '[data-testid="fc-now"]', money("100 000 ₽"));
  await waitText(browser, '[data-testid="fc-end"]', money("100 000 ₽"));
  await waitText(browser, '[data-testid="fc-ok"]', /хватает на все 12 месяцев/);
  await waitCount(browser, '[data-testid="fc-row"]', 12);
  await waitText(browser, '[data-testid="fc-how"]', /ещё нет/);
  const month = await browser.$('[data-testid="fc-row"] button');
  assert.match(await month.getComputedLabel(), new RegExp(monthName(0)));
  await browser.execute((button) => button.focus(), month);
  await browser.keys("Enter");
  await waitText(browser, ".fc-detail", /Обычные доходы/);
  assert.equal(await month.getAttribute("aria-expanded"), "true");
  assert.ok(await browser.execute((button) => document.getElementById(button.getAttribute("aria-controls"))?.matches(".fc-detail"), month));
  await browser.keys(" ");
  await browser.$(".fc-detail").waitForExist({ reverse: true });
  assert.equal(await month.getAttribute("aria-expanded"), "false");
  assert.equal(await browser.execute((button) => button === document.activeElement, month), true);
  // Остаток в той же строке тоже открывает расшифровку.
  await (await browser.$('[data-testid="fc-row"] .num')).click();
  await waitText(browser, ".fc-detail", /Обычные доходы/);
  await month.click();
});

test("сценарий «Ипотека» −45 000 ₽ в месяц: на четвёртом месяце денег не хватит, удаление возвращает обычный прогноз", async () => {
  await click(browser, "+ Сценарий");
  await click(browser, "Ипотека или кредит", '//*[@role="dialog"]');
  await waitCount(browser, '[data-testid="scenario-row"]', 1);
  assert.equal(await (await browser.$('[name="scenario-name"]')).getValue(), "Ипотека");
  await save(browser);
  await waitText(browser, '[data-testid="fc-short"]', new RegExp(`В ${PREP[(now.getMonth() + 3) % 12]} \\d{4} денег может не хватить`));
  // 100 000 − 3 × 45 000 = −35 000 ₽ к концу четвёртого месяца, в конце года −395 000 ₽.
  await waitText(browser, '[data-testid="fc-short"]', money("−35 000 ₽"));
  await waitText(browser, '[data-testid="fc-end"]', money("−395 000 ₽"));
  await waitText(browser, '[data-testid="fc-table"] thead', /Ипотека/);

  // «Как сейчас» — без сценария, сценарий остаётся в списке.
  await click(browser, "Как сейчас");
  await waitText(browser, '[data-testid="fc-ok"]', /хватает/);
  await click(browser, "Ипотека", '//*[@data-testid="scenario-bar"]');
  await waitText(browser, '[data-testid="fc-short"]', /не хватить/);

  await (await browser.$('button[aria-label="Изменить сценарий «Ипотека»"]')).click();
  await click(browser, "Удалить", '//*[@role="dialog"]');
  await browser.waitUntil(async () => !(await browser.$('[role="dialog"]').isExisting()), { timeout: 5000 });
  await waitText(browser, '[data-testid="fc-ok"]', /хватает на все 12 месяцев\.$/);
  await waitCount(browser, '[data-testid="scenario-chip"]', 0);
});

test("горизонт 5 лет и два сценария на одном графике (Р15, Р16)", async () => {
  await openSection(browser, "Взгляд вперёд");
  try {
    await (await browser.$('[data-testid="fc-horizon-60"]')).click();
    await waitText(browser, '[data-testid="fc-end"]', /Через 5 лет/);
    await waitCount(browser, '[data-testid="fc-row"]', 60);
    await waitText(browser, '[data-testid="fc-ok"]', /хватает на все 5 лет/);
    // Два сценария: второй выбирается в «и сравнить с» и рисуется третьей линией.
    for (const name of ["Ипотека", "Ипотека 2"]) {
      await click(browser, "+ Сценарий");
      await click(browser, "Ипотека или кредит", '//*[@role="dialog"]');
      await fill(browser, "scenario-name", name);
      if (name === "Ипотека 2") await fill(browser, "scenario-amount", "20000");
      await save(browser);
      await browser.waitUntil(async () => !(await browser.$('[role="dialog"]').isExisting()), { timeout: 5000 });
    }
    await choose(browser, "scenario2", "Ипотека");
    await browser.$('[data-testid="fc-second-line"]').waitForExist({ timeout: 5000 });
    const nextMonth = (await browser.$$('[data-testid="fc-row"] button'))[1];
    await browser.execute((button) => button.focus(), nextMonth);
    await browser.keys("Enter");
    await waitText(browser, '[data-testid="fc-second-closing"]', money("55 000 ₽"));
    await waitText(browser, ".fc-detail", /На начало месяца/);
    await browser.keys(" ");
  } finally {
    for (const name of ["Ипотека 2", "Ипотека"]) {
      const edit = await browser.$(`button[aria-label="Изменить сценарий «${name}»"]`);
      if (!(await edit.isExisting())) continue;
      await clickControl(browser, edit, `Изменить сценарий «${name}»`);
      await click(browser, "Удалить", '//*[@role="dialog"]');
      await browser.waitUntil(async () => !(await browser.$('[role="dialog"]').isExisting()), { timeout: 5000 });
    }
    await (await browser.$('[data-testid="fc-horizon-12"]')).click();
  }
  await waitCount(browser, '[data-testid="fc-row"]', 12);
  await waitCount(browser, '[data-testid="scenario-chip"]', 0);
});

test("поток денег за месяц: продукты справа, недостающее — «Из накоплений» слева", async () => {
  await openSection(browser, "Главная");
  await click(browser, "+ Расход");
  await fill(browser, "amount", "5000");
  await choose(browser, "account", "Карта (₽)");
  await choose(browser, "category", "Питание");
  await save(browser);
  await openSection(browser, "Взгляд вперёд");
  await waitText(browser, '[data-testid="fc-now"]', money("95 000 ₽"));
  await click(browser, "Поток денег", '//*[@role="tablist"]');
  await waitText(browser, '[data-testid="flow-title"]', new RegExp(monthName(11)));
  await waitText(browser, '[data-testid="flow-card"]', /доходов, расходов и вложений нет/);
  await (await browser.$('button[aria-label="Позже"]')).click();
  await waitText(browser, '[data-testid="flow-title"]', new RegExp(monthName(0)));
  await waitText(browser, '[data-testid="flow-chart"]', /Питание/);
  await waitText(browser, '[data-testid="flow-chart"]', /Из накоплений/);
  await waitText(browser, '[data-testid="flow-card"]', money("Расходы 5 000 ₽"));

  const graphCategory = await browser.$('[data-testid="flow-chart"] [role="button"][aria-label="Показать операции «Питание»"]');
  await browser.execute((element) => element.focus(), graphCategory);
  await browser.keys("Enter");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
  await waitText(browser, '[data-testid="txn-flow-summary"]', money("5 000 ₽"));

  await openSection(browser, "Взгляд вперёд");
  await click(browser, "Поток денег", '//*[@role="tablist"]');
  await waitText(browser, '[data-testid="flow-title"]', new RegExp(monthName(11)));
  await (await browser.$('button[aria-label="Позже"]')).click();
  await (await browser.$(".flow-details summary")).click();
  const tableCategory = await browser.$('[data-testid="flow-table"] button[aria-label="Показать операции «Питание»"]');
  await clickControl(browser, tableCategory, "Показать операции «Питание» в таблице потока");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 1 из 1/);
});

test("0.19: плитка на Главной, строка в Календаре и выбор счетов прогноза", async () => {
  await openSection(browser, "Главная");
  await waitText(browser, '[data-testid="home-ahead"]', money("95 000 ₽"));
  await waitText(browser, '[data-testid="home-ahead"]', /хватает на все 12 месяцев/);

  await openSection(browser, "Календарь");
  await waitText(browser, '[data-testid="cal-forecast"]', money("95 000 ₽"));

  // Без «Карты» в прогнозе остаются только пустые наличные.
  await openSection(browser, "Взгляд вперёд");
  await waitCount(browser, '[data-testid="fc-account"]', 2);
  await click(browser, "Карта", '//*[@data-testid="fc-accounts"]');
  await waitText(browser, '[data-testid="fc-now"]', money("0 ₽"));
  await waitText(browser, '[data-testid="fc-how"]', /без Карта/);
  // Последний счёт убрать нельзя: кнопка не молчит, а выключена и объясняет почему.
  await waitText(browser, '[data-testid="fc-accounts"]', /Хотя бы один счёт остаётся в прогнозе/);
  assert.equal(await (await browser.$('//*[@data-testid="fc-accounts"]//button[normalize-space()="Наличные"]')).isEnabled(), false);
  await click(browser, "Карта", '//*[@data-testid="fc-accounts"]');
  await waitText(browser, '[data-testid="fc-now"]', money("95 000 ₽"));
});
