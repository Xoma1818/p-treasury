import { test } from "node:test";
import assert from "node:assert/strict";
import { WIN, click, openSection, resizeAppWindow, selectTheme, start, stop } from "./app.mjs";
import { byTest, capture, moneyBudget, press } from "./money-budget.mjs";

const sections = [
  "Главная", "Операции", "Календарь", "Счета", "Отчёты", "Бюджет",
  "Взгляд вперёд", "Займы и долги", "Категории", "Заметки", "Настройки",
];

test("Главная и примерка остаются доступны при 100, 125 и 150 процентах", async t => {
  const { home, invoke } = await moneyBudget(t, { "Учебная карта": 345_678 });
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 3, preset: "overview" }) });
  const browser = await home();
  await resizeAppWindow(browser, 1280, 800);
  const width = await browser.execute(() => innerWidth);
  const zoom = value => invoke("plugin:webview|set_webview_zoom", { label: "main", value });
  try {
    for (const factor of [1, 1.25, 1.5]) {
      await zoom(factor);
      await browser.waitUntil(() => browser.execute(w => Math.abs(innerWidth - w) < 8, width / factor));
      await browser.$(byTest("home-today")).waitForDisplayed();
      const current = await browser.execute(geometry);
      assert.deepEqual(current.issues, [], "Главная " + factor);
      await press(browser, byTest("home-purchase"));
      await browser.$('[name="purchaseDate"]').waitForDisplayed();
      const fits = await browser.execute(() => {
        const modal = document.querySelector('[role="dialog"]');
        const date = modal.querySelector('[name="purchaseDate"]');
        date.focus();
        date.scrollIntoView({ block: "nearest" });
        const rect = date.getBoundingClientRect();
        const area = modal.getBoundingClientRect();
        return modal.scrollWidth <= modal.clientWidth + 1 && rect.left >= area.left &&
          rect.right <= area.right && rect.top >= area.top && rect.bottom <= area.bottom;
      });
      assert.equal(fits, true, "Примерка " + factor);
      await capture(browser, "purchase-scale-" + factor * 100);
      await browser.keys("Escape");
      await browser.$('[role="dialog"]').waitForExist({ reverse: true });
    }
  } finally { await zoom(1); }
});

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
