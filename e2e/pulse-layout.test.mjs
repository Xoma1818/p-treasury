import { test } from "node:test";
import assert from "node:assert/strict";
import { WIN, click, openSection, resizeAppWindow, selectTheme, start, stop } from "./app.mjs";
import { capture } from "./money-budget.mjs";

const sections = [
  "Главная", "Операции", "Календарь", "Счета", "Отчёты", "Бюджет",
  "Взгляд вперёд", "Займы и долги", "Категории", "Заметки", "Настройки",
];

// Внутренние таблицы могут прокручиваться. Сама страница, заголовки и панель
// навигации должны помещаться. У Главной заголовок доступен экранному диктору.
function geometry() {
  const issues = [];
  const root = document.documentElement;
  if (root.scrollWidth > innerWidth + 1) issues.push("ширина страницы");
  if (document.querySelectorAll(".app-nav [aria-current=page]").length !== 1) issues.push("активный раздел");
  const selector = [
    ".pulse-nav", ".pulse-tab", ".rail-label", ".screen", ".screen-head", ".screen h1", ".screen h2",
    ".screen-hint", ".home-grid", ".tile-value", ".wallet-start", ".settings-section", ".pulse-free-content",
  ].join(",");
  for (const el of document.querySelectorAll(selector)) {
    if (!el.clientWidth || el.closest(".sr-only, .pulse-heading:not(:focus-within)")) continue;
    const r = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    if (r.left < -2 || r.right > innerWidth + 2 || el.scrollWidth > el.clientWidth + 3) {
      issues.push("ширина " + (el.className || el.tagName));
    }
    if (!style.fontFamily.includes("Segoe UI Variable")) issues.push("шрифт " + el.tagName);
    if (el.matches("h1") && parseFloat(style.fontSize) < 26) issues.push("размер заголовка");
  }
  return { issues, theme: root.dataset.theme, width: innerWidth, height: innerHeight };
}

test("11 разделов помещаются в широкое и узкое окно в обеих темах", async t => {
  const { browser } = await start(undefined, { homeDefaults: true });
  t.after(() => stop(browser));
  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  await click(browser, "Посмотреть на примере");
  await browser.$('[data-testid="pulse-free"]').waitForDisplayed({ timeout: 15000 });
  for (const [prefix, w, h] of [["", WIN ? 1440 : 1200, WIN ? 900 : 720], ["small-", 1024, 640]]) {
    await resizeAppWindow(browser, w, h);
    for (const theme of ["light", "dark"]) {
      await selectTheme(browser, theme);
      for (const [index, title] of sections.entries()) {
        await openSection(browser, title);
        await browser.executeAsync(done => {
          const transitions = document.getAnimations().filter(a =>
            a.playState === "running" && a.effect?.getComputedTiming().endTime <= 1500);
          Promise.allSettled(transitions.map(a => a.finished)).then(() => requestAnimationFrame(() => done(true)));
        });
        const result = await browser.execute(geometry);
        const label = title + " " + theme + " " + result.width + "×" + result.height;
        if (WIN) {
          // На дробном масштабе окна WebView2 допустимо округление на один пиксель.
          assert.ok(Math.abs(result.width - w) <= 1 && Math.abs(result.height - h) <= 1, label + " вместо " + w + "×" + h);
        }
        await capture(browser, prefix + theme + "-" + index);
        assert.equal(result.theme, theme, label);
        assert.deepEqual(result.issues, [], label);
      }
    }
  }
});
