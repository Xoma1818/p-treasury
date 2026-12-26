// Приёмочные тесты этапа 6 «Данные и настройки»: сценарии из product/mvp-features.md, разделы 11–12.
// Системные окна выбора файла тест не нажимает: ответы подкладываются в window.__ptPick.
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { closeSync, existsSync, mkdtempSync, openSync, readFileSync, readdirSync, readSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { start, stop, openSection, openSettings, onboard, choose, click, waitContent, waitText, money, appPid, closeLikeUser, openFilters } from "./app.mjs";

const pad = (n) => String(n).padStart(2, "0");
const now = new Date();
const ru = (d) => `${pad(d.getDate())}.${pad(d.getMonth() + 1)}.${d.getFullYear()}`;
const daysAgo = (n) => new Date(now.getFullYear(), now.getMonth(), now.getDate() - n);
const files = mkdtempSync(join(tmpdir(), "p-treasury-files-"));

let browser, dataDir;
before(async () => {
  ({ browser, dataDir } = await start());
  await onboard(browser, [
    { name: "Наличные", balance: "5000" },
    { name: "Карта", balance: "100000" },
  ]);
});
after(async () => {
  await stop(browser);
});

/** Подложить ответы для следующих окон выбора файла. */
const pick = (...paths) => browser.execute((p) => (window.__ptPick = p), paths);
const card = (name) => `//tr[@data-testid="account-row"][.//div[@class="main" and normalize-space()="${name}"]]`;

function workbookXml(path) {
  const names = readdirSync(dirname(path));
  assert.ok(names.includes(basename(path)), `Нет файла ${path}. Содержимое папки: ${JSON.stringify(names)}`);
  const entry = "xl/workbook.xml";
  if (process.platform !== "win32") return execFileSync("unzip", ["-p", path, entry], { encoding: "utf8" });

  // Штатный bsdtar получает открытый файл через stdin: путь остаётся в Unicode у Node,
  // а архиватор может перейти к оглавлению ZIP в конце файла.
  const fd = openSync(path, "r");
  try {
    const signature = Buffer.alloc(4);
    readSync(fd, signature, 0, signature.length, 0);
    assert.equal(signature.toString("hex"), "504b0304", `Ожидался ZIP-заголовок в ${path}`);
    return execFileSync(join(process.env.SystemRoot, "System32", "tar.exe"), ["-xOf", "-", entry], {
      stdio: [fd, "pipe", "pipe"], encoding: "utf8",
    });
  } finally {
    closeSync(fd);
  }
}

const csv = (rows) => "\uFEFFДата;Тип;Счёт;Категория;Получатель;Комментарий;Сумма;Счёт зачисления\n" + rows.map((r) => r.join(";")).join("\n") + "\n";
const good = [
  [ru(daysAgo(40)), "Доход", "Карта", "Заработная плата", "", "", "85 000", ""],
  [ru(daysAgo(39)), "Расход", "Карта", "Питание", "Пятёрочка", "", "2340,50", ""],
  [ru(daysAgo(38)), "Перевод", "Карта", "", "", "в кошелёк", "1000", "Наличные"],
  [ru(daysAgo(2)), "Расход", "Наличные", "Общепит", "", "", "450", ""],
];

test("импорт CSV: три строки с ошибкой в дате видны до загрузки, после исправления всё загружается", async () => {
  const path = join(files, "выписка.csv");
  const broken = [...good, ["31.09.2026", "Расход", "Карта", "Коммунальные платежи", "", "", "6230", ""], ["2026/10/07", "Расход", "Карта", "Такси", "", "", "350", ""], ["08.10.26", "Расход", "Карта", "Такси", "", "", "350", ""]];
  writeFileSync(path, csv(broken));
  await openSettings(browser, "data");
  await click(browser, "Импорт выписки или CSV");
  // «Скачать шаблон CSV» сохраняет файл и говорит об этом (раньше молчал).
  const tpl = join(files, "шаблон.csv");
  await pick(tpl);
  await click(browser, "Скачать шаблон CSV", '//*[@role="dialog"]');
  await waitText(browser, '[data-testid="template-saved"]', /Шаблон сохранён: шаблон\.csv/);
  assert.match(readFileSync(tpl, "utf8"), /Дата;Тип;Счёт/);
  await pick(path);
  await click(browser, "Выбрать файл", '//*[@role="dialog"]');
  await waitText(browser, '[data-testid="import-summary"]', /строк 7, без ошибок 4, с ошибками 3/);
  const bad = await browser.$$('[data-testid="import-row"][data-error="1"]');
  assert.equal(bad.length, 3);
  await waitContent(browser, '[data-testid="statement-save"]', /Загрузить 4.*пропустить 3 с ошибками/i);
  assert.ok(await browser.$('[data-testid="statement-save"]').isEnabled());

  // Исправили даты в файле и проверили снова.
  const fixed = [...good, [ru(daysAgo(30)), "Расход", "Карта", "Коммунальные платежи", "", "", "6230", ""], [ru(daysAgo(29)), "Расход", "Карта", "Такси", "", "", "350", ""], [ru(daysAgo(28)), "Расход", "Карта", "Такси", "", "", "350", ""]];
  writeFileSync(path, csv(fixed));
  // Снимаем координаты в момент готовности строк, до появления расчёта.
  // Даже если WebDriver ответит позже, проверим прежнее место кнопки.
  await browser.execute(() => {
    const dialog = document.querySelector('[role="dialog"]');
    const observer = new MutationObserver(() => {
      const save = dialog.querySelector('[data-testid="statement-save"]');
      if (!save || save.disabled || save.textContent.trim() !== "Загрузить 7") return;
      observer.disconnect();
      if (dialog.querySelector('[data-testid="import-impact"]')) return;
      dialog.scrollTop = dialog.scrollHeight;
      const rect = save.getBoundingClientRect();
      window.__ptImportPoint = { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
    });
    observer.observe(dialog, { subtree: true, childList: true, characterData: true, attributes: true });
  });
  await click(browser, "Проверить снова", '//*[@role="dialog"]');
  await waitText(browser, '[data-testid="import-summary"]', /строк 7, без ошибок 7$/);
  // В конце прокрутки кнопка не должна уходить из-под курсора,
  // когда предварительный расчёт заменяет короткую строку ожидания.
  const point = await browser.execute(() => {
    const result = window.__ptImportPoint;
    delete window.__ptImportPoint;
    return result;
  });
  assert.ok(point, "Нужна исходная позиция кнопки до появления сумм");
  await waitText(browser, '[data-testid="import-expense-delta"]', money("+9 720,50 ₽"));
  await waitText(browser, '[data-testid="import-income-delta"]', money("+85 000 ₽"));
  assert.equal(await browser.execute(({ x, y }) =>
    document.elementFromPoint(x, y)?.closest('[data-testid="statement-save"]')?.textContent.trim(), point), "Загрузить 7");
  await browser.action("pointer").move(point).down().up().perform();
  await waitText(browser, '[data-testid="import-done"]', /Загружено операций: 7/);
  await browser.keys("Escape");

  // Карта: 100 000 + 85 000 − 2 340,50 − 1 000 − 6 230 − 350 − 350 = 174 729,50.
  await openSection(browser, "Счета");
  await waitText(browser, card("Карта"), money("174 729,50 ₽"));
  await waitText(browser, card("Наличные"), money("5 550 ₽"));
});

/** Файл из проводника, брошенный в окно: так Tauri сообщает о нём странице. */
const dropFiles = (paths) =>
  browser.execute(
    (p) => window.__TAURI_INTERNALS__.invoke("plugin:event|emit", { event: "tauri://drag-drop", payload: { paths: p, position: { x: 400, y: 300 } } }),
    paths,
  );

test("Операции: выписку можно загрузить кнопкой или перетащить файл в окно", async () => {
  await openSection(browser, "Операции");
  await click(browser, "Загрузить выписку");
  await (await browser.$('//*[@role="dialog"]//button[normalize-space()="Выбрать файл"]')).waitForDisplayed({ timeout: 5000 });
  await browser.keys("Escape");

  // Чужой файл — понятная ошибка, а не тишина.
  await dropFiles([join(files, "заметки.docx")]);
  await waitText(browser, '//p[@role="alert"]', /не выписка/);

  // Файл выписки — сразу предпросмотр.
  const path = join(files, "перетащили.csv");
  writeFileSync(path, csv([[ru(daysAgo(5)), "Расход", "Карта", "Такси", "", "", "300", ""]]));
  await dropFiles(["/нет/такого.png", path]);
  await waitText(browser, '[data-testid="import-summary"]', /перетащили\.csv: строк 1, без ошибок 1/);
  await waitText(browser, '[data-testid="import-impact"]', /300/);
  await browser.keys("Escape");

  // На Главной перенос не открывает окно. После возврата в журнал виден один предпросмотр.
  await openSection(browser, "Главная");
  await dropFiles([path]);
  await browser.pause(200);
  assert.equal(await browser.$$('[role="dialog"]').length, 0);
  await openSection(browser, "Операции");
  await dropFiles([path]);
  await waitText(browser, '[data-testid="import-summary"]', /перетащили\.csv: строк 1, без ошибок 1/);
  assert.equal(await browser.$$('[role="dialog"]').length, 1);
  await browser.keys("Escape");
});

test("напоминание о копии: операции старше месяца, а копий не было", async () => {
  await openSection(browser, "Главная");
  await waitText(browser, '[data-testid="backup-reminder"]', /Резервной копии не было больше месяца/);
});

test("ручная копия на «флешку», после неё напоминание пропадает", async () => {
  const flash = join(files, "flash.db");
  await openSettings(browser, "data");
  await pick(flash);
  await click(browser, "Сделать копию");
  await waitText(browser, '[data-testid="backup-msg"]', /Копия сохранена и проверена: flash\.db/);
  assert.ok(existsSync(flash));
  await waitText(browser, '[data-testid="last-backup"]', /\d\d\.\d\d\.\d{4} \d\d:\d\d/);
  await openSection(browser, "Главная");
  await browser.$('[data-testid="total-balance"]').waitForDisplayed();
  assert.equal(await browser.$('[data-testid="backup-reminder"]').isExisting(), false);
});

test("сводка в Excel: файл .xlsx с шестью листами", async () => {
  const path = join(files, "сводка.xlsx");
  await openSettings(browser, "data");
  await click(browser, "Сводка в Excel");
  await click(browser, "Год", '//*[@role="dialog"]');
  await pick(path);
  await click(browser, "Скачать в Excel", '//*[@role="dialog"]');
  await waitText(browser, '[data-testid="export-done"]', /Сохранено: сводка\.xlsx/);
  await browser.keys("Escape");
  const workbook = workbookXml(path);
  const sheets = [...workbook.matchAll(/<sheet name="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(sheets, ["Сводка", "По категориям", "Бюджет", "По месяцам", "Долги", "Операции"]);
});

test("выгрузка операций по фильтру в CSV: русский Excel открывает без «кракозябр»", async () => {
  const path = join(files, "операции.csv");
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await openFilters(browser);
  await choose(browser, "filterAccount", "Наличные (₽)");
  await waitText(browser, '[data-testid="txn-count"]', /Показано 2 из 2/);
  await pick(path);
  await click(browser, "Выгрузить");
  await click(browser, "Скачать в CSV");
  await waitText(browser, '[data-testid="export-done"]', /Выгружено: операции\.csv/);
  const text = readFileSync(path, "utf8");
  assert.ok(text.startsWith("\uFEFFДата;Тип;Счёт"), "BOM и разделитель «;»");
  const lines = text.trim().split(/\r?\n/);
  assert.equal(lines.length, 3, text);
  assert.match(text, /Общепит/);
  assert.match(text, /-450,00|-450/);
});

test("выгрузка операций в OFX и сводки в CSV", async () => {
  const ofx = join(files, "операции.ofx");
  await openSection(browser, "Операции");
  await click(browser, "Показать все операции");
  await pick(ofx);
  await click(browser, "Выгрузить");
  await browser.$('[data-testid="export-menu"]').waitForDisplayed({ timeout: 5000 });
  const items = await browser.execute(() => [...document.querySelectorAll('[data-testid="export-menu"] [role="menuitem"]')].map((i) => i.textContent));
  assert.deepEqual(items, ["Скачать в CSV", "Скачать в Excel", "Скачать в OFX"]);
  await click(browser, "Скачать в OFX");
  await waitText(browser, '[data-testid="export-done"]', /Выгружено: операции\.ofx/);
  const text = readFileSync(ofx, "utf8");
  assert.ok(text.startsWith("<?xml"), text.slice(0, 80));
  assert.match(text, /<ACCTID>[0-9A-F]{22}<\/ACCTID>/, "номер счёта — постоянный, не название");
  assert.match(text, /<TRNAMT>-450\.00<\/TRNAMT>/);

  const csv = join(files, "сводка.csv");
  await openSettings(browser, "data");
  await click(browser, "Сводка в Excel");
  await pick(csv);
  await click(browser, "Скачать в CSV", '//*[@role="dialog"]');
  await waitText(browser, '[data-testid="export-done"]', /Сохранено: сводка\.csv/);
  await browser.keys("Escape");
  const book = readFileSync(csv, "utf8");
  assert.ok(book.startsWith("﻿"), "BOM для русского Excel");
  // Строка с названием каждого листа (перевод строки — \n или \r\n).
  const rows = book.slice(1).split(/\r?\n/);
  for (const sheet of ["Сводка", "По категориям", "Бюджет", "По месяцам", "Долги", "Операции"]) {
    assert.ok(rows.includes(sheet), `лист ${sheet}`);
  }
});

test("выгрузка отчёта «По месяцам» в Excel", async () => {
  const path = join(files, "по месяцам.xlsx");
  await openSection(browser, "Отчёты");
  await click(browser, "По месяцам");
  await pick(path);
  await click(browser, "Выгрузить");
  await click(browser, "Скачать в Excel");
  await waitText(browser, '[data-testid="export-done"]', /Выгружено: по месяцам\.xlsx/);
  const workbook = workbookXml(path);
  assert.match(workbook, /<sheet name="По месяцам"/);
});

test("формат даты ГГГГ-ММ-ДД меняет даты на экранах", async () => {
  await openSection(browser, "Настройки");
  await choose(browser, "dateFormat", "ГГГГ-ММ-ДД");
  await openSettings(browser, "data");
  await waitText(browser, '[data-testid="last-backup"]', /^\d{4}-\d\d-\d\d \d\d:\d\d$/);
  await openSettings(browser, "general");
  await choose(browser, "dateFormat", "ДД.ММ.ГГГГ");
  await openSettings(browser, "data");
  await waitText(browser, '[data-testid="last-backup"]', /^\d\d\.\d\d\.\d{4} \d\d:\d\d$/);
});

test("новый компьютер: восстановление из копии возвращает все счета и операции", async () => {
  const flash = join(files, "flash.db");
  await stop(browser);
  ({ browser, dataDir } = await start());
  await onboard(browser, [{ name: "Временный", balance: "1" }]);
  await openSettings(browser, "data");
  await pick(flash);
  await click(browser, "Восстановить из копии");
  await waitText(browser, '[role="dialog"]', /В копии: счетов 2, операций 7/);
  await click(browser, "Восстановить", '//*[@role="dialog"]');
  await waitText(browser, '[data-testid="backup-msg"]', /Данные восстановлены из копии/);
  await openSection(browser, "Счета");
  await waitText(browser, card("Карта"), money("174 729,50 ₽"));
  const names = await browser.execute(() => [...document.querySelectorAll('[data-testid="account-row"] .main')].map((e) => e.textContent));
  assert.deepEqual(names.sort(), ["Карта", "Наличные"]);
  // Прежние данные этого компьютера не потеряны: лежат отдельной копией.
  assert.ok(readdirSync(join(dataDir, "backups")).some((f) => f.startsWith("before-restore-")));
});

test("закрытие окна: по умолчанию в трей, с настройкой — выход с обновлением папки сохранности в облаке", async () => {
  const cloud = mkdtempSync(join(tmpdir(), "p-treasury-cloud-"));
  const vault = join(cloud, "Kazna");
  await openSettings(browser, "data");
  await click(browser, "Сменить папку");
  await pick(cloud);
  await click(browser, "Другая папка или флешка…", '//*[@role="dialog"]');
  // Выбрана папка облака: файлы ложатся в её подпапку Kazna, папка сразу обновляется.
  await waitText(browser, '[data-testid="vault-dir"]', new RegExp(vault.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")));
  await browser.waitUntil(async () => !(await (await browser.$('[role="dialog"]')).isExisting()), { timeout: 5000 });
  await choose(browser, "autobackupKeep", "3");
  assert.ok(existsSync(join(vault, "Мой бюджет.ptreasury")));
  const history = join(vault, "Копии");
  const before = readdirSync(history);
  assert.equal(before.length, 1);

  // «Сворачивать в трей»: окно закрыли, приложение работает и шлёт напоминания.
  closeLikeUser(browser);
  await browser.waitUntil(async () => !(await browser.execute(() => window.__TAURI_INTERNALS__.invoke("plugin:window|is_visible", { label: "main" }))), { timeout: 5000 });
  assert.ok(appPid(), "приложение осталось в трее");
  assert.deepEqual(readdirSync(history), before, "в трее папку не трогаем");
  await stop(browser);

  // «Закрывать приложение»: выход и обновление папки.
  ({ browser } = await start(dataDir));
  await openSettings(browser, "controls");
  await choose(browser, "closeToTray", "Закрывать приложение");
  await new Promise((r) => setTimeout(r, 1100));
  // Скрытое окно быстрого ввода не должно удерживать процесс после закрытия главного.
  const main = await browser.getWindowHandle();
  await browser.execute(() => window.__TAURI_INTERNALS__.invoke("open_quick"));
  await browser.waitUntil(async () => (await browser.getWindowHandles()).some((h) => h !== main), { timeout: 10000 });
  const quick = (await browser.getWindowHandles()).find((h) => h !== main);
  await browser.switchToWindow(quick);
  await browser.$("main.quick-window").waitForDisplayed({ timeout: 10000 });
  await browser.execute(() => window.__TAURI_INTERNALS__.invoke("hide_quick", { saved: false }));
  await browser.switchToWindow(main);
  closeLikeUser(browser);
  await browser.waitUntil(async () => !appPid(), { timeout: 15000 });
  const copies = readdirSync(history);
  assert.equal(copies.length, 2, String(copies));
  // Хранилище различает копии, созданные за одну секунду, по девяти цифрам после точки.
  assert.ok(copies.every((f) => /^Мой бюджет - \d{4}-\d\d-\d\d \d\d-\d\d-\d\d\.\d{9}\.ptreasury$/.test(f)), String(copies));
  assert.ok(copies.includes(before[0]), "первая копия сохранилась после выхода");
  const latest = copies.find(f => f !== before[0]);
  assert.ok(readFileSync(join(history, latest)).equals(readFileSync(join(vault, "Мой бюджет.ptreasury"))),
    "новая копия в истории совпадает с полной копией бюджета");
  assert.ok(existsSync(join(vault, "Excel", "Все данные.xlsx")));
  await stop(browser).catch(() => {});
  browser = null;
});

// Для release-сборки Tauri запрещает HTTP ещё до обращения к учебному серверу.
const releaseHttpsOnly = process.env.PTREASURY_E2E_RELEASE_HTTPS_ONLY === "1";
test(releaseHttpsOnly ? "обновление: релизная сборка отклоняет учебный HTTP-адрес и сообщает об ошибке" : "обновление: при запуске приложение сообщает о новой версии, «Позже» закрывает окно", async () => {
  if (browser) {
    await stop(browser);
    browser = null;
  }
  let available = true;
  let requests = 0;
  let offerReady;
  const waitForSearch = new Promise((resolve) => { offerReady = resolve; });
  const server = createServer(async (req, res) => {
    requests++;
    await waitForSearch;
    if (!available) {
      res.writeHead(503).end();
      return;
    }
    res.setHeader("Content-Type", "application/json");
    res.end(
      JSON.stringify({
        version: "9.9.9",
        notes: "- Новые отчёты",
        pub_date: new Date().toISOString(),
        platforms: {
          "linux-x86_64": { signature: "test", url: "http://127.0.0.1/p-treasury.AppImage.tar.gz" },
          "windows-x86_64": { signature: "test", url: "http://127.0.0.1/Kazna_9.9.9_x64-setup.exe" },
        },
      }),
    );
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  try {
    ({ browser, dataDir } = await start(undefined, { env: { PTREASURY_UPDATE_URL: `http://127.0.0.1:${server.address().port}/latest.json` } }));
    await onboard(browser, [{ name: "Карта", balance: "0" }]);
    await (await browser.$('[data-testid="open-palette"]')).click();
    const search = await browser.$('[data-testid="palette"] input');
    await search.waitForDisplayed();
    offerReady();
    await search.setValue("Счета");
    assert.equal(await search.isFocused(), true);
    assert.equal(await browser.$('[data-testid="update-version"]').isExisting(), false);
    await browser.keys("Escape");
    if (releaseHttpsOnly) {
      await openSettings(browser, "about");
      await click(browser, "Проверить обновления");
      await waitText(browser, '[data-testid="updates-card"] [role="alert"]', /Не удалось/);
      assert.equal(await browser.$('[data-testid="update-version"]').isExisting(), false);
      assert.equal(requests, 0, "Релиз не отправляет запросы на учебный HTTP-адрес");
      return;
    }
    await waitText(browser, '[data-testid="update-version"]', /Доступна версия 9\.9\.9 \(у вас \d+\.\d+\.\d+\)/, 15000);
    await waitText(browser, '[role="dialog"] li', /Новые отчёты/);
    await click(browser, "Позже", '//*[@role="dialog"]');
    await openSettings(browser, "about");
    const preference = await browser.$('input[name="updateCheck"]');
    assert.equal(await preference.isSelected(), true);
    await (await preference.parentElement()).click();
    await browser.waitUntil(async () => !(await preference.isSelected()));
    await click(browser, "Проверить обновления");
    await waitText(browser, '[data-testid="update-version"]', /9\.9\.9/);
    available = false;
    await browser.execute(() => window.dispatchEvent(new Event("offline")));
    try {
      await click(browser, "Обновить", '//*[@role="dialog"]');
      await waitText(browser, '[role="dialog"] [role="alert"]', /\S/u);
      await click(browser, "Позже", '//*[@role="dialog"]');
      await click(browser, "Проверить обновления");
      await waitText(browser, '[data-testid="updates-card"] [role="alert"]', /\S/u, 20000);
    } finally {
      await browser.execute(() => window.dispatchEvent(new Event("online")));
    }
  } finally {
    offerReady();
    server.close();
  }
});

test("без адреса обновлений кнопка честно говорит, что проверять пока негде", async () => {
  await stop(browser);
  ({ browser, dataDir } = await start());
  await onboard(browser, [{ name: "Карта", balance: "0" }]);
  await openSettings(browser, "about");
  await click(browser, "Проверить обновления");
  await waitText(browser, '[data-testid="update-result"]', /Для этой сборки проверка обновлений недоступна/);
});
