// Отдельный операторский прогон Windows 11 x64. В CI и *.test.mjs не включать.
// PTREASURY_BIN указывает на сборку текущей ветки. Нужен msedgedriver в PATH.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, relative, resolve } from "node:path";
import { promisify } from "node:util";
import { APP_BIN, WIN, appPid, click, clickControl, onboard, openSection, start, stop, waitCount, waitText } from "./app.mjs";
import { candidateVersion } from "./candidate-version.mjs";

assert.ok(WIN && process.arch === "x64", "Для этого сценария нужна Windows 11 x64");
const shell = (...args) => promisify(execFile)("powershell.exe", ["-NoProfile", "-NonInteractive", "-MTA", ...args],
  { windowsHide: true, timeout: 35000 });
await shell("-Command", `
  $ErrorActionPreference = 'Stop'
  $os = Get-CimInstance Win32_OperatingSystem
  if ($os.ProductType -ne 1 -or [int]$os.BuildNumber -lt 22000) { throw 'Windows 11 required.' }
  if (Get-Process -Name 'budget-app', 'Kazna', 'msedgedriver' -ErrorAction SilentlyContinue) {
    throw 'Another Kazna or EdgeDriver is running.'
  }
`);
const dataDir = await mkdtemp(join(tmpdir(), "kazna-picker-"));
const backups = join(dataDir, "backups");
const { browser } = await start(dataDir, {
  homeDefaults: true,
  env: { PTREASURY_VAULT_DIR: backups, WEBVIEW2_USER_DATA_FOLDER: join(dataDir, "webview") },
});
const id = name => `[data-testid="${name}"]`;
const field = name => browser.$(id(name));
const dialog = '//*[@role="dialog"]';
const close = () => click(browser, "Закрыть", dialog);

async function invoke(name, args = {}) {
  const result = await browser.executeAsync((command, data, done) => {
    window.__TAURI_INTERNALS__.invoke(command, data).then(value => done({ value }), error => done({ error: String(error) }));
  }, name, args);
  assert.equal(result.error, undefined, name);
  return result.value;
}

async function openImport() {
  if (await field("txn-import").isExisting()) await clickControl(browser, await field("txn-import"), "Загрузить выписку");
  else {
    await field("head-more").click();
    await click(browser, "Загрузить выписку");
  }
}

async function pick(cancel = false) {
  assert.ok(await browser.execute(() => window.__ptPick === undefined), "Ожидался системный выбор файла");
  const pid = appPid(dataDir);
  assert.match(pid, /^\d+$/);
  // Системный диалог может задержать завершение WebDriver.click().
  const [{ stdout }] = await Promise.all([
    shell("-ExecutionPolicy", "RemoteSigned", "-File", join(import.meta.dirname, "native-picker.ps1"),
      "-AppId", pid, "-RunnerId", String(process.pid), "-AppPath", resolve(APP_BIN), "-DataDir", dataDir,
      ...(cancel ? ["-Cancel"] : [])),
    click(browser, "Выбрать файл", dialog),
  ]);
  assert.equal(stdout.trim(), "OK");
}

async function ledger(day, expected) {
  const rows = await invoke("list_transactions", { filter: { limit: 50 } });
  const accounts = await invoke("list_accounts", { includeArchived: false });
  const { income, expense } = await invoke("period_summary", { from: day, to: day });
  assert.equal(accounts.length, 1);
  assert.deepEqual([rows.total, accounts[0].balance, income, expense], expected);
  return rows.items;
}

try {
  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  const { today, version, dbPath, backupsDir } = await invoke("app_info");
  assert.equal(version, candidateVersion);
  assert.equal(relative(join(dataDir, "budget.db"), dbPath), "");
  assert.equal(relative(backups, backupsDir), "");
  const date = today.split("-").reverse().join(".");
  // 32 покупки по 1…32 ₽ и 89 ₽ от другого человека. Все строки различны.
  await writeFile(join(dataDir, "native-preview.csv"), [
    "Имя счёта;Номер карты;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике",
    ...Array.from({ length: 32 }, (_, i) =>
      `Учебная карта;*1001;${date} 08:${String(i).padStart(2, "0")}:00;-${i + 1};RUB;Ок;Супермаркеты;Учебная покупка ${i + 1};Да`),
    `Учебная карта;*1001;${date} 09:00:00;89;RUB;Ок;Переводы;Учебный отправитель;Да`,
  ].join("\r\n"), { flag: "wx" });
  await onboard(browser, [{ name: "Учебная карта", balance: "1000" }]);
  await openSection(browser, "Операции");
  const before = [0, 100000, 0, 0];
  const after = [33, 56100, 8900, 52800];
  await ledger(today, before);
  await openImport();
  await pick(true);
  assert.equal(await field("import-summary").isExisting(), false);
  await ledger(today, before);
  console.log(version, "Отмена системного выбора сохранила исходный остаток 1 000 ₽ и пустой журнал.");

  await pick();
  await waitText(browser, id("import-summary"), /native-preview\.csv: строк 33, без ошибок 33$/, 10000);
  const transfer = await browser.$('.import-table tbody tr:last-child button[aria-label^="Уточнить перевод"]');
  await transfer.waitForExist();
  const position = () => browser.execute(b => b.closest(".import-table").scrollTop, transfer);
  assert.equal(await position(), 0);
  await transfer.scrollIntoView({ block: "center" });
  await transfer.waitForStable();
  await transfer.waitForClickable();
  const scroll = await position();
  assert.ok(scroll > 0, "Предпросмотр не прокрутился");
  await transfer.click();
  await browser.$('.import-table tbody tr:last-child select[name="transfer-row-account"]').waitForDisplayed();
  await ledger(today, before);
  await clickControl(browser, await field("statement-save"), "Загрузить 33");
  await waitText(browser, id("import-done"), /Загружено операций: 33/, 10000);
  await close();
  await waitCount(browser, id("txn-row"), 33);
  const rows = await ledger(today, after);
  const last = await browser.$('(//*[@data-testid="txn-row"])[last()]//*[@data-testid="txn-select"]');
  await clickControl(browser, last, "Выделить последнюю операцию");
  await browser.waitUntil(() => last.isSelected(), { timeout: 5000 });
  await clickControl(browser, last, "Снять выделение");
  await browser.waitUntil(async () => !(await last.isSelected()), { timeout: 5000 });
  console.log(version, `Прокрутка предпросмотра на ${scroll} px. Уточнение перевода и выбор последней операции прошли.`);

  await openImport();
  await pick();
  await waitText(browser, id("import-summary"), /уже загружено раньше 33/, 10000);
  await waitCount(browser, id("import-row") + '[data-duplicate="1"]', 33);
  await waitText(browser, id("statement-save"), /^Обновить банковскую аналитику$/);
  await clickControl(browser, await field("statement-save"), "Обновить банковскую аналитику");
  await waitText(browser, id("import-done"), /Загружено операций: 0, повторов пропущено: 33/, 10000);
  await close();
  assert.deepEqual(await ledger(today, after), rows);
  console.log(version, "Оба системных выбора CSV прошли. 33 операции, доходы 89 ₽, расходы 528 ₽, остаток 561 ₽. Повтор не изменил записи.");
} finally {
  await stop(browser);
}
