// Только для одноразовой Windows в scripts/windows-installed-candidate.ps1.
// Раздаём подписанный NSIS локально. Проверку подписи выполняет установленная Kazna.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:https";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { json } from "node:stream/consumers";
import { setTimeout as sleep } from "node:timers/promises";
import { remote } from "webdriverio";
import { openSettings, waitText } from "./app.mjs";
import { candidateVersion, sourceSchemaForUpgrade } from "./candidate-version.mjs";

const [exe, installer, scratch, evidence, sourceVersion] = process.argv.slice(2);
assert(process.platform === "win32" && process.env.GITHUB_ACTIONS === "true" &&
  process.env.RUNNER_ENVIRONMENT === "github-hosted" && process.env.KAZNA_INSTALLER_QA === "1");
assert([exe, installer, scratch, evidence].every(isAbsolute));
const sourceSchema = sourceSchemaForUpgrade(sourceVersion);
// 0.55.0 создаёт копию перед каждой загрузкой, 0.57.0 — после проверки подписи.
const backsUpBeforeDownload = sourceVersion === "0.55.0";
function checkInstallCopies(attempts) {
  const dir = join(dirname(exe), "backups", "system");
  let names;
  try {
    names = readdirSync(dir);
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
    names = [];
  }
  const count = names.filter(name => /^before-app-update-.*\.db$/i.test(name)).length;
  assert.equal(count, backsUpBeforeDownload ? attempts : 0,
    `Страховочные копии после ${attempts} неуспешных попыток, версия ${sourceVersion}`);
}
assert.equal(basename(installer), `Kazna_${candidateVersion}_x64-setup.exe`);
assert(!process.env.PTREASURY_DATA_DIR && !process.env.PTREASURY_UPDATE_URL);
const setup = readFileSync(installer);
const signature = readFileSync(installer + ".sig", "utf8").trim();
assert(signature && setup.length > 0);
const tls = await json(process.stdin);
let manifestChecks = 0, interrupted = 0, damaged = 0, delivered = 0, mode = "interrupt";
const server = createServer(tls, (req, res) => {
  if (req.method === "GET" && req.url === "/latest.json") {
    manifestChecks++;
    const target = { signature, url: base + "/setup.exe" };
    res.writeHead(200, { "Content-Type": "application/json", "Cache-Control": "no-store" });
    res.end(JSON.stringify({
      version: candidateVersion, notes: "Учебная проверка кандидата Kazna",
      platforms: { "windows-x86_64": target, "windows-x86_64-nsis": target },
    }));
  } else if (req.method === "GET" && req.url === "/setup.exe") {
    if (mode === "interrupt") {
      interrupted++;
      req.socket.destroy();
      return;
    }
    res.writeHead(200, { "Content-Type": "application/octet-stream", "Content-Length": setup.length });
    if (mode === "damage") {
      // Нарушаем заголовок только у ответа в памяти. Оригинальные EXE и .sig не меняются.
      const copy = Buffer.from(setup);
      copy[0] = 0;
      res.end(copy, () => { damaged++; });
    } else res.end(setup, () => { delivered++; });
  } else res.writeHead(404).end();
});
await new Promise((ok, fail) => server.once("error", fail).listen(0, "127.0.0.1", ok));
const base = "https://127.0.0.1:" + server.address().port;

function livePids() {
  const cmd = "Get-Process -Name Kazna -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:KAZNA_TEST_EXE } | ForEach-Object { $_.Id }; exit 0";
  const list = execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", cmd], {
    windowsHide: true, encoding: "utf8", env: { ...process.env, KAZNA_TEST_EXE: exe },
  }).trim();
  return list ? list.split(/\s+/).map(Number) : [];
}

// Собственный порт и detach нужны, чтобы WebDriver не закрыл NSIS и окно после перезапуска.
const port = 4452;
const driver = spawn("msedgedriver.exe", ["--port=" + port], {
  env: {
    ...process.env, PTREASURY_UPDATE_URL: base + "/latest.json", NO_PROXY: "127.0.0.1,localhost",
    WEBVIEW2_USER_DATA_FOLDER: join(scratch, "webview"), PTREASURY_VAULT_DIR: join(scratch, "vault"),
  },
  windowsHide: true, stdio: "ignore",
});
let browser, installing = false;
try {
  assert.deepEqual(livePids(), [], "Перед обновлением старое окно ещё открыто");
  const readyBy = Date.now() + 15000;
  for (;;) {
    const status = await fetch("http://127.0.0.1:" + port + "/status", { signal: AbortSignal.timeout(1000) }).catch(() => null);
    if (status?.ok) break;
    assert(Date.now() < readyBy && driver.exitCode === null, "Не запустился EdgeDriver");
    await sleep(250);
  }
  browser = await remote({
    hostname: "127.0.0.1", port, path: "/", connectionRetryCount: 0, connectionRetryTimeout: 45000, logLevel: "error",
    capabilities: { browserName: "webview2", "wdio:enforceWebDriverClassic": true,
      "ms:edgeOptions": { binary: exe, detach: true, args: [] } },
  });
  await browser.$("main h1").waitForDisplayed({ timeout: 30000 });
  const app = await browser.executeAsync(done => window.__TAURI_INTERNALS__.invoke("app_info").then(done));
  assert.equal(app.version, sourceVersion);
  assert.equal(app.schemaVersion, sourceSchema);
  assert.equal(resolve(app.dbPath).toLowerCase(), join(dirname(exe), "saves", "budget.db").toLowerCase());
  const [oldPid] = livePids();
  assert(oldPid && livePids().length === 1);
  await openSettings(browser, "about");
  const sourcePattern = sourceVersion.replaceAll(".", "\\.");
  await waitText(browser, ".updates-installed", new RegExp(sourcePattern));
  const dialog = '[role="dialog"] [data-testid="update-version"]';
  async function press(text, scope = '//*[@role="dialog"]') {
    const button = browser.$(scope + '//button[normalize-space()="' + text + '"]');
    await button.waitForClickable({ timeout: 15000 });
    await button.click();
  }
  async function offer() {
    await press("Проверить обновления", '//*[@data-testid="updates-card"]');
    const expected = new RegExp(candidateVersion.replaceAll(".", "\\.") + "[\\s\\S]*" + sourcePattern);
    await waitText(browser, dialog, expected, 30000);
  }
  await offer();
  await browser.saveScreenshot(join(evidence, "before-offer.png"));
  await press("Позже");
  await browser.$(dialog).waitForExist({ reverse: true, timeout: 10000 });
  assert.deepEqual(livePids(), [oldPid]);
  assert.equal(delivered, 0);
  checkInstallCopies(0);
  await offer();
  await press("Обновить");
  await waitText(browser, '[role="dialog"] [role="alert"]', /\S/, 35000);
  assert(interrupted > 0 && delivered === 0);
  checkInstallCopies(1);
  assert.deepEqual(livePids(), [oldPid]);
  await browser.saveScreenshot(join(evidence, "interrupted.png"));
  // В 0.55.0 имя копии зависит от секунд.
  if (backsUpBeforeDownload) await sleep(1200);
  mode = "damage";
  await press("Обновить");
  await waitText(browser, '[role="dialog"] [role="alert"]', /Подпись обновления не прошла проверку/, 35000);
  assert(damaged === 1 && delivered === 0);
  checkInstallCopies(2);
  assert.deepEqual(livePids(), [oldPid]);
  await browser.saveScreenshot(join(evidence, "signature-rejected.png"));
  if (backsUpBeforeDownload) await sleep(1200);
  mode = "signed";
  await press("Обновить");
  installing = true;
  const deadline = Date.now() + 120000;
  while (livePids().includes(oldPid)) {
    assert(Date.now() < deadline, "Старая Kazna не закрылась после повторной загрузки");
    await sleep(750);
    const error = await browser.execute(() => document.querySelector('[role="dialog"] [role="alert"]')?.textContent?.trim()).catch(() => "");
    if (error) throw new Error(error);
  }
  assert(manifestChecks >= 5 && delivered === 1);
  writeFileSync(join(evidence, "settings-update.json"), JSON.stringify({
    oldPid, postponed: true, manifestChecks, interrupted, signatureRejected: true, damaged, delivered, receivedBytes: setup.length,
  }, null, 2), { flag: "wx" });
} catch (error) {
  if (browser) await browser.saveScreenshot(join(evidence, "failure.png")).catch(() => {});
  throw error;
} finally {
  server.close();
  server.closeAllConnections();
  if (installing) driver.unref();
  else {
    await browser?.deleteSession().catch(() => {});
    driver.kill();
  }
}
