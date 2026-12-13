import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { APP_BIN, WIN, appPid, onboard, openSettings, selectTheme, start, stop } from "./app.mjs";

test("значок заголовка окна и ярлык Windows повторяют логотип во всех темах и после перезапуска", { skip: !WIN }, async t => {
  const dir = mkdtempSync(join(tmpdir(), "kazna-theme-icons-"));
  const bin = resolve(APP_BIN);
  const version = JSON.parse(readFileSync(new URL("../package.json", import.meta.url))).version;
  const launch = () => start(dir, { bin, homeDefaults: true, env: {
    PTREASURY_DATA_DIR: dir, WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), PTREASURY_VAULT_DIR: join(dir, "vault"),
  } });
  function probe(...args) {
    return execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "RemoteSigned", "-File",
      join(import.meta.dirname, "windows-theme-icons.ps1"), "-DataDir", dir, "-AppPath", bin, ...args],
    { encoding: "utf8", timeout: 30000, windowsHide: true });
  }
  probe("-CreateLinks");
  const customPath = join(dir, "Programs", "Kazna.lnk");
  const customBytes = readFileSync(customPath);
  t.diagnostic("PNG и учебная база: " + dir);
  let { browser } = await launch();
  t.after(() => stop(browser));
  let pid = appPid(dir);

  async function ledger() {
    return browser.executeAsync(done => {
      const call = (name, args = {}) => window.__TAURI_INTERNALS__.invoke(name, args);
      (async () => {
        const info = await call("app_info");
        const accounts = await call("list_accounts", { includeArchived: true });
        const journal = await call("list_transactions", { filter: { limit: 1 } });
        const period = await call("period_summary", { from: info.today, to: info.today });
        return { version: info.version, dir: info.dataDir, balances: accounts.map(a => a.balance),
          count: journal.total, income: period.income, expense: period.expense };
      })().then(done, error => done({ error: String(error) }));
    });
  }
  async function observe(palette, theme, label = palette + "-" + theme) {
    await browser.waitUntil(() => browser.execute((p, m) => {
      const { dataset } = document.documentElement;
      return dataset.palette === p && dataset.theme === m;
    }, palette, theme));
    const fills = await browser.execute(() => Array.from(document.querySelectorAll(".app-nav .brand-logo path"),
      path => getComputedStyle(path).fill));
    assert.equal(fills.length, 2);
    const [tile, mark] = fills.map(color => {
      assert.match(color, /^rgb\(\d+, \d+, \d+\)$/);
      return color.match(/\d+/g).map(n => Number(n).toString(16).padStart(2, "0")).join("");
    });
    assert.ok(pid, "Не найден процесс учебной базы");
    const observed = JSON.parse(probe("-AppPid", String(pid), "-Variant", palette + "-" + theme, "-Label", label,
      "-TileColor", tile, "-MarkColor", mark));
    t.diagnostic(JSON.stringify({ label, tile, mark, ...observed }));
    assert.deepEqual(readFileSync(customPath), customBytes, "Изменились свойства ярлыка с личным значком");
    return tile;
  }

  await onboard(browser, [{ name: "Учебная карта", balance: "1000" }]);
  const before = await ledger();
  assert.deepEqual(before, { version, dir, balances: [100000], count: 0, income: 0, expense: 0 });
  await openSettings(browser, "appearance");
  await observe("pulse", "dark", "initial");
  const distinct = new Set();
  for (const palette of ["pulse", "petrol", "plum", "cobalt"]) {
    await browser.$('[name="uiPalette"]').selectByAttribute("value", palette);
    for (const mode of ["light", "dark"]) {
      await selectTheme(browser, mode);
      distinct.add(await observe(palette, mode));
    }
  }
  assert.equal(distinct.size, 8);
  await browser.$('[data-testid="accent-pick"] [data-accent="mint"]').click();
  await observe("cobalt", "dark", "custom-accent");

  // Exercise a system setting change delivered by WebView2, scoped to this session.
  await browser.$('[name="uiTheme"]').selectByAttribute("value", "system");
  for (const mode of ["light", "dark"]) {
    const result = await fetch("http://127.0.0.1:4444/session/" + browser.sessionId + "/ms/cdp/execute", {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ cmd: "Emulation.setEmulatedMedia", params: { features: [{ name: "prefers-color-scheme", value: mode }] } }),
    });
    assert.ok(result.ok, await result.text());
    await observe("cobalt", mode, "system-" + mode);
  }
  await browser.$('[name="uiPalette"]').selectByAttribute("value", "plum");
  await selectTheme(browser, "light");
  await observe("plum", "light", "return");
  assert.deepEqual(await ledger(), before);

  await stop(browser);
  browser = null;
  probe("-SetLegacyIcon");
  ({ browser } = await launch());
  pid = appPid(dir);
  await browser.$('//main//h1[normalize-space()="Главная"]').waitForDisplayed({ timeout: 15000 });
  await observe("plum", "light", "restart");
  assert.deepEqual(await ledger(), before);
});
