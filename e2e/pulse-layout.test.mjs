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
        date.scrollIntoView({ block: "nearest", behavior: "instant" });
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
function geometry(section) {
  const issues = [];
  const root = document.documentElement;
  if (root.scrollWidth > innerWidth + 1) issues.push("ширина страницы");
  if (document.querySelectorAll(".app-nav [aria-current=page]").length !== 1) issues.push("активный раздел");
  const box = el => el.getBoundingClientRect();
  const center = r => (r.left + r.right) / 2;
  // На коротких страницах clientWidth корня включает зарезервированную полосу прокрутки.
  const pageCenter = center(box(document.body));
  for (const selector of [".pulse-dock", "main > .screen"]) {
    const el = document.querySelector(selector);
    if (!el || Math.abs(center(box(el)) - pageCenter) > 1) issues.push("центр " + selector);
  }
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
  if (section === "Главная") {
    const main = document.querySelector('[data-testid="add-main"]');
    const toggle = document.querySelector('[data-testid="add-menu-toggle"]');
    const left = getComputedStyle(main), right = getComputedStyle(toggle);
    // У стыка может быть выемка даже при нулевом расстоянии между кнопками.
    const corners = [left.borderTopRightRadius, left.borderBottomRightRadius,
      right.borderTopLeftRadius, right.borderBottomLeftRadius];
    if (corners.some(r => parseFloat(r) !== 0) || Math.abs(box(main).right - box(toggle).left) > 1 ||
        Math.abs(box(main).top - box(toggle).top) > 1 || Math.abs(box(main).bottom - box(toggle).bottom) > 1) {
      issues.push("стык «+ Расход» и стрелки");
    }

    const list = document.querySelector(".pulse-account-rows");
    const card = list.closest(".pulse-accounts");
    const bottom = box(card).bottom - parseFloat(getComputedStyle(card).paddingBottom);
    const limit = list.nextElementSibling ? box(list.nextElementSibling).top : bottom;
    const row = box(list.firstElementChild).height;
    if (list.children.length <= 3 || !row) issues.push("нужно больше трёх счетов в примере");
    if (list.scrollHeight > list.clientHeight + 1 && limit - box(list).bottom >= row) {
      issues.push("под прокручиваемым списком помещается ещё один счёт");
    }
  }
  if (section === "Операции") {
    const table = document.querySelector(".txn-screen .txn-table");
    const title = box(table.querySelector("th.txn-inclusion-cell"));
    const button = table.querySelector('[data-testid="txn-analytics-toggle"]');
    const menu = box(button.closest("tr").querySelector('[data-testid="txn-actions"]'));
    if (Math.abs(center(title) - center(box(button))) > 1) issues.push("центр «Учёт»");
    if (menu.right > box(button).left || menu.left < box(table).left || !menu.width) issues.push("меню операции");
  }
  if (section === "Взгляд вперёд") {
    // У равных по ширине кнопок текст может смещаться внутрь правого отступа.
    const label = document.createRange();
    for (const button of document.querySelectorAll('[data-testid="fc-horizon"] button')) {
      label.selectNodeContents(button);
      const text = box(label);
      if (!text.width || text.width > box(button).width + 1 || Math.abs(center(text) - center(box(button))) > 1) {
        issues.push("подпись «" + button.textContent + "»");
      }
    }
  }
  if (section === "Отчёты") {
    const sizes = [...document.querySelectorAll(".reports-tiles .tile-value")].map(el => getComputedStyle(el).fontSize);
    if (sizes.length !== 4 || new Set(sizes).size !== 1) issues.push("размеры сумм в отчётах");
  }
  if (section === "Заметки") {
    const pin = document.querySelector('[data-testid="note-pin"]');
    if (!pin || getComputedStyle(pin).opacity !== "1") issues.push("видимость кнопки закрепления");
  }
  return { issues, pageCenter, theme: root.dataset.theme, width: innerWidth, height: innerHeight };
}

test("11 разделов в обеих темах при масштабе WebView 100, 125 и 150 процентов и в узком окне", async t => {
  const { browser } = await start(undefined, { homeDefaults: true });
  const zoom = value => browser.execute(value =>
    window.__TAURI_INTERNALS__.invoke("plugin:webview|set_webview_zoom", { label: "main", value }), value);
  t.after(async () => {
    try { await zoom(1); } finally { await stop(browser); }
  });
  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  await click(browser, "Посмотреть на примере");
  await browser.$('[data-testid="pulse-free"]').waitForDisplayed({ timeout: 15000 });
  const wide = WIN ? [1440, 900] : [1200, 720];
  for (const [prefix, w, h, factor] of [
    ["", ...wide, 1], ["zoom-125-", ...wide, 1.25], ["zoom-150-", ...wide, 1.5], ["small-", 1024, 640, 1],
  ]) {
    await zoom(1);
    await resizeAppWindow(browser, w, h);
    const baseWidth = WIN ? w : await browser.execute(() => innerWidth);
    const expectedWidth = baseWidth / factor;
    const expectedHeight = h / factor;
    await zoom(factor);
    await browser.waitUntil(() => browser.execute(expected => Math.abs(innerWidth - expected) < 3, expectedWidth), {
      timeout: 5000, timeoutMsg: "Не применился масштаб WebView " + factor * 100 + " %",
    });
    let expectedCenter;
    for (const theme of ["light", "dark"]) {
      await selectTheme(browser, theme);
      for (const [index, title] of sections.entries()) {
        await openSection(browser, title);
        if (title === "Главная") await browser.$(".pulse-account-rows li").waitForExist();
        if (title === "Операции") {
          // Первого числа в учебном бюджете за текущий месяц может не быть операций.
          await click(browser, "Всё время", '//*[@data-testid="period"]');
          await browser.$(byTest("txn-analytics-toggle")).waitForExist();
        }
        if (title === "Взгляд вперёд") await browser.$(byTest("fc-horizon-12")).waitForDisplayed();
        if (title === "Отчёты") await browser.$(byTest("savings-rate")).waitForExist();
        if (title === "Заметки") await browser.$(byTest("note-pin")).waitForExist();
        await browser.executeAsync(done => {
          const transitions = document.getAnimations().filter(a =>
            a.playState === "running" && a.effect?.getComputedTiming().endTime <= 1500);
          Promise.allSettled(transitions.map(a => a.finished)).then(() => requestAnimationFrame(() => done(true)));
        });
        const result = await browser.execute(geometry, title);
        const label = title + " " + theme + " " + factor * 100 + "% " + result.width + "×" + result.height;
        expectedCenter ??= result.pageCenter;
        assert.ok(Math.abs(result.pageCenter - expectedCenter) <= 1, label + " — сдвиг страницы при переходе");
        if (WIN) {
          // На дробном масштабе окна WebView2 допустимо округление на один пиксель.
          assert.ok(Math.abs(result.width - expectedWidth) <= 1 && Math.abs(result.height - expectedHeight) <= 1,
            label + " вместо " + expectedWidth + "×" + expectedHeight);
        }
        await capture(browser, prefix + theme + "-" + index);
        assert.equal(result.theme, theme, label);
        assert.deepEqual(result.issues, [], label);
        if (title === "Главная") {
          await press(browser, byTest("add-menu-toggle"));
          const menu = browser.$('[data-testid="add-menu"] [role="menu"]');
          await menu.waitForDisplayed();
          await browser.keys("Escape");
          await menu.waitForExist({ reverse: true });
          const last = await browser.$(".pulse-account-rows li:last-child button");
          await last.scrollIntoView({ block: "nearest", behavior: "instant" });
          await last.waitForClickable();
        }
        if (title === "Операции") {
          const actions = await browser.$(byTest("txn-actions"));
          await browser.execute(el => {
            el.scrollIntoView({ block: "center", behavior: "instant" });
            el.focus();
          }, actions);
          await actions.waitForDisplayed();
          await browser.keys("Enter");
          await browser.$(byTest("context-menu")).waitForDisplayed();
          await browser.keys("ArrowDown");
          await browser.waitUntil(() => browser.execute(() => !!document.activeElement?.closest('[data-testid="context-menu"]')));
          await browser.keys("Escape");
          await browser.$(byTest("context-menu")).waitForExist({ reverse: true });
          assert.ok(await actions.isFocused(), label + " — возврат фокуса после Esc");
        }
      }
    }
  }

  // В коротком окне при 150% не оставляем одиночную плитку в следующем ряду.
  const width = await browser.execute(() => innerWidth);
  try {
    await zoom(1.5);
    await browser.waitUntil(() => browser.execute(w => Math.abs(innerWidth - w / 1.5) < 3, width));
    await openSection(browser, "Главная");
    await press(browser, byTest("home-purchase"));
    await browser.$('[name="purchaseDate"]').waitForDisplayed();
    // Без предварительной прокрутки обе кнопки должны целиком помещаться,
    // а нажатия не должны попадать в нижнюю панель или подложку.
    await browser.$('.purchase-inputs button[type="submit"]').waitForEnabled();
    const clipped = await browser.execute(() => {
      const modal = document.querySelector('[role="dialog"]');
      const area = modal.getBoundingClientRect();
      const issues = [];
      for (const selector of ['.purchase-inputs button[type="submit"]', ".purchase-form > .actions button"]) {
        const button = modal.querySelector(selector);
        const rect = button.getBoundingClientRect();
        const atCenter = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
        if (!rect.width || !rect.height || rect.left < Math.max(area.left, 0) || rect.right > Math.min(area.right, innerWidth)
          || rect.top < Math.max(area.top, 0) || rect.bottom > Math.min(area.bottom, innerHeight) || !button.contains(atCenter)) {
          issues.push({ button: button.textContent, rect: rect.toJSON(), modal: area.toJSON(), hit: atCenter?.className });
        }
      }
      return issues;
    });
    assert.deepEqual(clipped, [], "Кнопки «Проверить» и «Закрыть» при 150%");
    await capture(browser, "small-purchase-scale-150");
    await browser.$(".purchase-form > .actions button").click();
    await browser.$('[role="dialog"]').waitForExist({ reverse: true });
    for (const [section, selector, perRow] of [
      ["Календарь", ".cal-totals > .tile", 2],
      ["Отчёты", ".reports-tiles > .tile", 2],
      ["Взгляд вперёд", ".forecast-screen .tiles > .tile", 2],
      ["Займы и долги", ".tiles > .tile", 2],
      ["Настройки", ".settings-topics > button", 3],
    ]) {
      await openSection(browser, section);
      await browser.$(selector).waitForDisplayed();
      const rows = await browser.execute(selector => {
        const counts = new Map();
        for (const tile of document.querySelectorAll(selector)) {
          counts.set(tile.offsetTop, (counts.get(tile.offsetTop) ?? 0) + 1);
        }
        return [...counts.values()];
      }, selector);
      assert.deepEqual(rows, [perRow, perRow], section + " при 150%");
    }
  } finally { await zoom(1); }
});
