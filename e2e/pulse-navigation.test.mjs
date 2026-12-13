// «Пульс 2.0». Управление клавиатурой в одном окне с отдельным учебным бюджетом.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { onboard, openSavedView, start, stop, waitCount, waitText, waitVisibleLabel } from "./app.mjs";

let browser;
const more = '[data-testid="nav-more"]';
const views = '[data-testid="nav-views"]';
const palette = '[data-testid="palette"]';

async function invoke(command, args) {
  const result = await browser.executeAsync((cmd, input, done) => {
    window.__TAURI_INTERNALS__.invoke(cmd, input).then(() => done(null), error => done(String(error)));
  }, command, args);
  assert.equal(result, null, command);
}

async function expectFocus(selector) {
  await browser.waitUntil(() => browser.execute(s => document.activeElement?.matches(s), selector), {
    timeout: 5000, timeoutMsg: `Не получен фокус на ${selector}`,
  });
}

before(async () => {
  ({ browser } = await start(undefined, { homeDefaults: true }));
  await onboard(browser, [{ name: "Учебная карта", balance: "1000" }]);
  for (const [name, type] of [["Поступления", "income"], ["Расходы", "expense"]]) {
    await invoke("create_view", { input: { name, kind: "transactions", params: JSON.stringify({ types: [type] }) } });
  }
  await browser.refresh();
  await waitText(browser, "main h1", /Главная/);
});
after(async () => { await stop(browser); });

test("Ctrl+K и Esc возвращают фокус на поиск с фона или на прежнюю кнопку", async () => {
  for (const opener of [null, 'button[data-section="settings"]']) {
    await browser.execute(s => {
      if (s) document.querySelector(s).focus();
      else document.activeElement?.blur();
    }, opener);
    await expectFocus(opener ?? "body");
    await browser.keys(["Control", "k"]);
    await expectFocus(`${palette} input`);
    await browser.$("#pal-a-subs").waitForExist();
    await browser.keys("Escape");
    await expectFocus(opener ?? '[data-testid="open-palette"]');
    await waitCount(browser, palette, 0);
  }
});

test("F1 объясняет порядок Ctrl+1…9, а Ctrl+4 открывает Бюджет при четвёртой вкладке Счета", async () => {
  await browser.$('[data-testid="nav-list"] li:nth-child(4) [data-section="accounts"]').waitForDisplayed();
  await browser.keys("F1");
  await waitText(browser, '//tr[td/kbd[normalize-space()="Ctrl+1 … Ctrl+9"]]/td[2]', /Меню и ввод/);
  await browser.keys("Escape");
  await waitCount(browser, '[data-testid="hotkeys"]', 0);
  await browser.keys(["Control", "4"]);
  await waitText(browser, "main h1", /Бюджет/);
});

test("Мои виды открываются с первой строки, сохраняют Tab, стрелки и возврат по Esc", async () => {
  const first = `${views} button:first-child`;
  const last = `${views} button:last-child`;
  for (const accept of [false, true]) {
    await browser.$(more).click();
    const show = await browser.$('[data-testid="open-nav-views"]');
    await show.waitForDisplayed();
    await show.click();
    await waitCount(browser, `${views} button`, 2);
    await expectFocus(first);
    for (const [keys, expected] of [
      ["ArrowDown", last], ["ArrowDown", first], ["ArrowUp", last], ["Home", first], ["End", last],
      [["Shift", "Tab"], first], ["Tab", last],
    ]) {
      await browser.keys(keys);
      await expectFocus(expected);
    }
    await browser.keys(accept ? "Enter" : "Escape");
    await waitCount(browser, views, 0);
    if (accept) await waitText(browser, "main h1", /Операции/);
    else await expectFocus(more);
  }
});

test("Отключённые подписки не открываются из поиска и старого вида отчёта", async () => {
  const name = "Старый отчёт";
  await invoke("create_view", { input: { name, kind: "report", params: JSON.stringify({ tab: "subs", kind: "quarter" }) } });
  await invoke("set_setting", { key: "ui_modules", value: JSON.stringify(["subs"]) });
  await browser.refresh();
  await waitText(browser, "main h1", /Главная/);
  await browser.keys(["Control", "k"]);
  await expectFocus(`${palette} input`);
  assert.equal(await browser.$("#pal-a-subs").isExisting(), false);
  await browser.keys("Escape");
  await openSavedView(browser, name);
  await browser.$('select[name="periodKind"] option[value="quarter"]:checked').waitForExist();
  await waitVisibleLabel(browser, '.report-tabs [aria-selected="true"]', /Структура/);
});
