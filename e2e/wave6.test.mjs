// 0.12: выписки Сбера и Т-Банка, напоминание накануне регулярного платежа и картинка «Итоги года».
// Системные окна выбора файла тест не нажимает: ответы подкладываются в window.__ptPick.
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { start, stop, openSection, openSettings, onboard, click, choose, waitText, waitContent } from "./app.mjs";
// Получатель в таблице обрезается многоточием, а WebKit не отдаёт такой текст через getText.
const previewHas = (re) => waitContent(browser, '[data-testid="import-preview"]', re);

const fixtures = join(import.meta.dirname, "..", "crates/core/testdata");
const out = mkdtempSync(join(tmpdir(), "p-treasury-wave6-"));
const pad = (n) => String(n).padStart(2, "0");
const ru = (d) => `${pad(d.getDate())}.${pad(d.getMonth() + 1)}.${d.getFullYear()}`;
function calendarDay() {
  const d = new Date();
  return [d.getFullYear(), d.getMonth(), d.getDate()];
}
const offsetDay = ([y, m, d], offset) => ru(new Date(y, m, d + offset, 12));
const dialog = '//*[@role="dialog"]';

let browser;
const pick = (...paths) => browser.execute((p) => (window.__ptPick = p), paths);
before(async () => {
  ({ browser } = await start());
  await onboard(browser, [
    { name: "Наличные", balance: "5000" },
    { name: "Карта", balance: "100000" },
  ]);
});
after(async () => {
  await stop(browser);
});

test("выписка Т-Банка: счёт выбирается и запоминается, повторная загрузка ничего не дублирует", async () => {
  await openSettings(browser, "data");
  await click(browser, "Импорт выписки или CSV");
  await pick(join(fixtures, "tbank.csv"));
  await click(browser, "Выбрать файл", dialog);
  await waitText(browser, '[data-testid="import-bank"]', /Выписка Т-Банк/);
  // Отклонённая операция (FAILED) в список не попала; без счёта грузить нельзя.
  await waitText(browser, '[data-testid="import-summary"]', /строк 4, без ошибок 0, с ошибками 4/);
  await choose(browser, "importAccount", "Карта (₽)");
  await waitText(browser, '[data-testid="import-summary"]', /строк 4, без ошибок 4$/);
  await previewHas(/Магазины[\s\S]*Пятерочка[\s\S]*Зарплата/);
  await click(browser, "Загрузить 4", dialog);
  await waitText(browser, '[data-testid="import-done"]', /Загружено операций: 4/);

  // Тот же файл ещё раз: счёт подставился сам, все строки — повторы.
  await pick(join(fixtures, "tbank.csv"));
  await click(browser, "Выбрать файл", dialog);
  await waitText(browser, '[data-testid="import-summary"]', /строк 4, без ошибок 4, уже загружено раньше 4$/);
  assert.equal(await (await browser.$('select[name="importAccount"]')).getValue() !== "", true);
  await waitText(browser, "#import-preview-title", /Все строки уже учтены/);
  assert.equal(await browser.$('[data-testid="statement-save"]').isExisting(), false);
  const close = browser.$(`${dialog}//button[normalize-space()="Закрыть"]`);
  assert.match(await close.getAttribute("class"), /\bprimary\b/);
  await close.click();
  await browser.$('[role="dialog"]').waitForExist({ reverse: true });
});

test("выписка Сбера (PDF): пять операций с переносом описания на счёт «Наличные»", async () => {
  await click(browser, "Импорт выписки или CSV");
  await pick(join(fixtures, "sber-card.pdf"));
  await click(browser, "Выбрать файл", dialog);
  await waitText(browser, '[data-testid="import-bank"]', /Выписка Сбер/);
  await choose(browser, "importAccount", "Наличные (₽)");
  await waitText(browser, '[data-testid="import-summary"]', /строк 5, без ошибок 5$/);
  await previewHas(/МТС мобильная связь, оплата по номеру \+7 916/);
  await click(browser, "Загрузить 5", dialog);
  await waitText(browser, '[data-testid="import-done"]', /Загружено операций: 5/);
  await browser.keys("Escape");
});

test("регулярный платёж: накануне списания — плашка «спишется завтра», напоминание можно выключить", async () => {
  // Две недельные серии: даже если во время импорта наступит полночь, одна спишется завтра.
  const baseDay = await browser.execute(calendarDay);
  const path = join(out, "литрес.csv");
  const rows = [1, 2].flatMap((due) => {
    const payee = `Литрес ${offsetDay(baseDay, due)}`;
    return [28, 21, 14, 7].map((daysBeforeDue) =>
      `${offsetDay(baseDay, due - daysBeforeDue)};Расход;Карта;Образование;${payee};;399`);
  });
  writeFileSync(path, "﻿Дата;Тип;Счёт;Категория;Получатель;Комментарий;Сумма\n" + rows.join("\n") + "\n");
  await click(browser, "Импорт выписки или CSV");
  await pick(path);
  await click(browser, "Выбрать файл", dialog);
  await click(browser, "Загрузить 8", dialog);
  await waitText(browser, '[data-testid="import-done"]', /Загружено операций: 8/);
  await browser.keys("Escape");

  const beforeHome = await browser.execute(calendarDay);
  await openSection(browser, "Главная");
  await waitContent(browser, '[data-testid="home-subs"]', /спишется завтра/);
  const marked = await browser.execute(() => Array.from(
    document.querySelectorAll('[data-testid="home-subs"] [data-testid="sub-soon"]'),
  ).filter(badge => badge.textContent.trim() === "спишется завтра").map(badge => badge.closest("[data-key]").dataset.key));
  const afterHome = await browser.execute(calendarDay);
  const expected = [beforeHome, afterHome].map(day => `литрес ${offsetDay(day, 1)}`);
  assert.equal(marked.length, 1);
  assert.ok(expected.includes(marked[0]), `На завтра отмечена подписка ${marked[0]}, ожидалась ${expected.join(" или ")}`);
  await waitText(browser, `[data-testid="home-subs"] [data-key="${marked[0]}"] [data-testid="sub-soon"]`, /^спишется завтра$/);

  await openSettings(browser, "notifications");
  assert.equal(await (await browser.$('select[name="subsRemind"]')).getValue(), "1");
  await choose(browser, "subsRemind", "не напоминать");
  await openSection(browser, "Главная");
  await openSettings(browser, "notifications");
  assert.equal(await (await browser.$('select[name="subsRemind"]')).getValue(), "0");
  await choose(browser, "subsRemind", "за день");
});

test("итоги года: картинка 1080×1350, «Без сумм» и сохранение в PNG", async () => {
  await openSection(browser, "Отчёты");
  await click(browser, "Итоги года");
  await click(browser, "Картинка для друзей");
  const canvas = await browser.$('[data-testid="year-card"]');
  await canvas.waitForDisplayed({ timeout: 5000 });
  const size = await browser.execute(() => {
    const c = document.querySelector('[data-testid="year-card"]');
    return [c.width, c.height];
  });
  assert.deepEqual(size, [1080, 1350]);
  const hide = await browser.$('input[name="shareHide"]');
  // Вырезаем каждую сумму отдельно, без заголовков и соседних карточек.
  const amountPixels = (png = null) => browser.execute(async (url) => {
    let source = document.querySelector('[data-testid="year-card"]');
    if (url) {
      source = new Image();
      source.src = url;
      await source.decode();
    }
    const crop = (x) => {
      const tile = document.createElement("canvas");
      tile.width = 250;
      tile.height = 80;
      tile.getContext("2d").drawImage(source, x, 406, 250, 80, 0, 0, 250, 80);
      return tile.toDataURL();
    };
    return { income: crop(96), expense: crop(416) };
  }, png);
  assert.equal(await hide.isSelected(), false);
  const visible = await amountPixels();
  await hide.click();
  assert.equal(await hide.isSelected(), true);
  const masked = await amountPixels();
  assert.notEqual(masked.income, visible.income, "личная галочка скрыла доход");
  assert.notEqual(masked.expense, visible.expense, "личная галочка скрыла расход");
  await browser.keys(["Control", "h"]);
  await browser.waitUntil(async () => await hide.getAttribute("aria-disabled") === "true");
  await browser.keys(["Control", "h"]);
  await browser.waitUntil(async () => await hide.getAttribute("aria-disabled") !== "true");
  assert.ok(await hide.isSelected(), "при возврате общего показа сохранился выбор для картинки");
  await hide.click();
  assert.deepEqual(await amountPixels(), visible);
  await browser.execute((el) => el.focus(), hide);
  await browser.keys(["Control", "h"]);
  await waitText(browser, "#share-privacy-hint", /скрыты во всём приложении/);
  assert.ok(await hide.isFocused());
  await browser.keys(" ");
  assert.ok(await hide.isSelected(), "клавиша пробела не открывает суммы при общей приватности");
  assert.deepEqual(await amountPixels(), masked);
  const file = join(out, "итоги.png");
  await pick(file);
  await click(browser, "Сохранить PNG", dialog);
  let outcome;
  // WebView2 кодирует canvas.toBlob в фоне и может отложить PNG дольше 5 секунд.
  await browser.waitUntil(async () => {
    outcome = await browser.execute(() => {
      const box = document.querySelector('[role="dialog"]');
      return {
        status: box?.querySelector('[data-testid="share-status"]')?.textContent?.trim(),
        error: box?.querySelector('[role="alert"]')?.textContent?.trim(),
        pendingPicks: window.__ptPick?.length,
      };
    });
    return Boolean(outcome.error || outcome.status === "Сохранено: итоги.png");
  }, { timeout: 20_000, interval: 200 }).catch((error) => {
    throw new Error(`Нет результата сохранения PNG: ${JSON.stringify(outcome)}, файл существует: ${existsSync(file)}`, { cause: error });
  });
  assert.ok(!outcome.error, outcome.error);
  assert.equal(outcome.pendingPicks, 0, "в диалоге использован выбранный путь");
  const png = readFileSync(file);
  assert.ok(png.length > 20_000, "картинка не пустая");
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], "это PNG");
  assert.equal(png.toString("ascii", 12, 16), "IHDR");
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [1080, 1350]);
  const saved = await amountPixels(`data:image/png;base64,${png.toString("base64")}`);
  assert.equal(saved.income, masked.income, "в сохранённом PNG доход скрыт");
  assert.equal(saved.expense, masked.expense, "в сохранённом PNG расход скрыт");
  await browser.keys(["Control", "h"]);
  await browser.waitUntil(async () => await hide.getAttribute("aria-disabled") !== "true");
  assert.equal(await hide.isSelected(), false);
  await browser.keys("Escape");
});
