// Запускается только из scripts/windows-portable-acceptance.ps1 на учебной флешке.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { choose, click, fill, money, onboard, openSection, openSettings, save, start, stop, waitText } from "./app.mjs";
import { candidateVersion, checkCandidateNavigation, sourceSchemaForUpgrade } from "./candidate-version.mjs";

const [phase, bin, scratch, evidence, sourceVersion] = process.argv.slice(2);
assert.ok(process.platform === "win32" && process.env.GITHUB_ACTIONS === "true" &&
  process.env.RUNNER_ENVIRONMENT === "github-hosted" && process.env.KAZNA_PORTABLE_QA === "1");
assert.equal(process.env.PTREASURY_DATA_DIR, undefined);
assert.equal(process.env.PTREASURY_VAULT_DIR, undefined);
assert.ok(["seed", "upgrade", "reopen"].includes(phase));
const canonical = path => realpathSync.native(path).toLowerCase();
assert.equal(canonical(dirname(scratch)), canonical(process.env.RUNNER_TEMP));
assert.equal(canonical(dirname(evidence)), canonical(process.env.RUNNER_TEMP));
const sourceSchema = sourceSchemaForUpgrade(sourceVersion);
const folder = join(scratch, "Учебная флешка", `Kazna_${sourceVersion}_portable`);
assert.equal(resolve(bin), join(folder, "Kazna.exe"));
const seed = phase === "seed";
const marker = join(folder, "portable");
const db = join(folder, "saves", "budget.db");
const copies = join(folder, "backups");
const backup = join(copies, "Учебная копия.ptreasury");
const digest = path => createHash("sha256").update(readFileSync(path)).digest("hex");
assert.equal(existsSync(db), !seed);
assert.equal(existsSync(backup), !seed);
assert.equal(statSync(marker).size, 0);

let browser;
async function command(name, args = {}) {
  const result = await browser.executeAsync((name, args, done) => {
    window.__TAURI_INTERNALS__.invoke(name, args).then(value => done({ value }), error => done({ error: String(error) }));
  }, name, args);
  assert.equal(result.error, undefined, name + ": " + result.error);
  return result.value;
}

async function inspect(path) {
  const copy = await command("inspect_backup", { path });
  assert.deepEqual([copy.schemaVersion, copy.accounts, copy.transactions], [sourceSchema, 1, 1]);
}

try {
  ({ browser } = await start(scratch, {
    bin, args: [], homeDefaults: true,
    env: { WEBVIEW2_USER_DATA_FOLDER: join(scratch, "webview"), PTREASURY_UPDATE_URL: "" },
  }));
  await browser.$(seed ? "//h1[normalize-space()='Основная валюта']" : "//main//h1[normalize-space()='Главная']")
    .waitForDisplayed({ timeout: 30000 });
  const info = await command("app_info");
  assert.equal(info.portable, true);
  assert.equal(info.besideApp, true);
  assert.equal(info.version, seed ? sourceVersion : candidateVersion);
  const expected = ["0.64.0", "0.65.0"].includes(candidateVersion) ? 48 : ["0.62.0", "0.62.1", "0.63.0"].includes(candidateVersion) ? 46 : 45;
  assert.equal(info.schemaVersion, seed ? sourceSchema : expected);
  assert.equal(info.supportedSchemaVersion, info.schemaVersion);
  assert.equal(info.onboardingDone, !seed);
  assert.equal(canonical(info.dbPath), canonical(db));
  assert.equal(canonical(info.backupsDir), canonical(copies));
  if (!seed) await checkCandidateNavigation(browser, info.version);
  if (phase === "upgrade" && sourceSchema < info.schemaVersion) {
    assert.ok(info.preMigrationBackup && existsSync(info.preMigrationBackup));
    await inspect(info.preMigrationBackup);
  } else {
    assert.equal(info.preMigrationBackup, null);
  }
  const card = "Учебная карта";
  const payee = "Книжная лавка";
  if (seed) {
    for (const key of ["rates_auto", "update_check", "vault_on", "weekly_summary"]) {
      await command("set_setting", { key, value: "0" });
    }
    await onboard(browser, [{ name: card, type: "Карта", balance: "2700" }]);
    await click(browser, "+ Расход");
    await fill(browser, "amount", "100");
    await choose(browser, "category", "Питание");
    await fill(browser, "payee", payee);
    await save(browser);
    await command("backup_now", { path: backup });
  }
  await inspect(backup);
  const accounts = await command("list_accounts", { includeArchived: true });
  assert.equal(accounts.length, 1);
  const [account] = accounts;
  assert.deepEqual([account.name, account.currencyCode, account.openingBalance, account.balance],
    [card, "RUB", 270000, 260000]);
  const page = await command("list_transactions", { filter: { limit: 10 } });
  assert.equal(page.total, 1);
  const [row] = page.items;
  assert.deepEqual([row.accountId, row.type, row.payee, row.amount], [account.id, "expense", payee, 10000]);
  const { salary_categories: salary, ...existing } = await command("get_settings");
  assert.equal(salary, info.schemaVersion >= 46 ? "[]" : undefined);
  const keys = Object.keys(existing).sort();
  const state = {
    settingsCount: keys.length,
    settingsSha256: createHash("sha256").update(JSON.stringify(existing, keys)).digest("hex"),
    accountId: account.id, balance: account.balance, transactionId: row.id, date: row.date,
    categoryId: row.categoryId, amount: row.amount, backupSha256: digest(backup), markerSha256: digest(marker),
  };
  if (!seed) {
    const original = JSON.parse(readFileSync(join(evidence, "seed.json"), "utf8"));
    assert.deepEqual(state, original.state);
  }
  await openSection(browser, "Счета");
  await waitText(browser, `//tr[@data-testid="account-row"][.//*[normalize-space()="${card}"]]`, money("2 600 ₽"));
  await openSettings(browser, "data");
  await waitText(browser, '[data-testid="portable-note"]', /переносной версии/);
  await browser.saveScreenshot(join(evidence, phase + ".png"));
  writeFileSync(join(evidence, phase + ".json"), JSON.stringify({
    phase, version: info.version, schema: info.schemaVersion, portable: info.portable,
    migrationCopyChecked: Boolean(info.preMigrationBackup), totalSettings: keys.length + Number(salary !== undefined), state,
  }, null, 2) + "\n", { flag: "wx" });
  console.log(phase, info.version, info.schemaVersion, "1 операция, остаток 2 600 ₽, копия проверена");
} finally {
  await stop(browser);
}
