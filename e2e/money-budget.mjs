import assert from "node:assert/strict";
import { mkdtemp } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { clickControl, start, stop, waitText } from "./app.mjs";

export async function capture(browser, name) {
  if (process.env.KAZNA_QA_SCREENSHOTS) {
    await browser.executeAsync(done => {
      const entering = document.getAnimations().filter(animation =>
        animation.playState === "running" && animation.effect?.getComputedTiming().endTime <= 1500);
      Promise.allSettled(entering.map(animation => animation.finished))
        .then(() => requestAnimationFrame(() => requestAnimationFrame(() => done(true))));
    });
    await browser.saveScreenshot(join(process.env.KAZNA_QA_SCREENSHOTS, name + ".png"));
  }
}

export const byTest = name => `[data-testid="${name}"]`;
export const localDate = date => date.split("-").reverse().join(".");
export const press = async (browser, selector) => clickControl(browser, await browser.$(selector), selector);

/** У каждого сценария свои SQLite и профиль. Перезапуск открывает ту же учебную папку. */
export async function moneyBudget(t, openings) {
  const dir = await mkdtemp(join(tmpdir(), "kazna-money-"));
  const options = { homeDefaults: true, env: {
    WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), PTREASURY_VAULT_DIR: join(dir, "vault"),
    PTREASURY_UPDATE_URL: "http://127.0.0.1:9",
  } };
  let { browser } = await start(dir, options);
  t.after(() => stop(browser));
  const invoke = async (command, args = {}) => {
    const result = await browser.executeAsync((cmd, input, done) => {
      window.__TAURI_INTERNALS__.invoke(cmd, input).then(value => done({ value }), error => done({ error: String(error) }));
    }, command, args);
    assert.equal(result.error, undefined, `${command}: ${result.error}`);
    return result.value;
  };
  await browser.$('[name="baseCurrency"]').waitForDisplayed({ timeout: 15000 });
  const { today } = await invoke("app_info");
  const day = offset => new Date(Date.parse(today + "T12:00Z") + offset * 86400000).toISOString().slice(0, 10);
  const accounts = Object.entries(openings).map(([name, openingBalance]) => ({
    name, openingBalance, type: "debit", currencyCode: "RUB", openingDate: day(-65), includeInTotal: true, creditLimit: null,
  }));
  await invoke("finish_onboarding", { setup: { baseCurrency: "RUB", defaultCategories: true, accounts } });
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ order: [], hidden: [] }) });
  const list = () => invoke("list_accounts", { includeArchived: false });
  const ids = Object.fromEntries((await list()).map(a => [a.name, a.id]));
  const record = input => invoke("create_transaction", { eventId: null, input: { date: today, ...input } });
  async function ledger() {
    const page = await invoke("list_transactions", { filter: {} });
    assert.equal(page.total, page.items.length);
    return { balances: Object.fromEntries((await list()).map(a => [a.name, a.balance])), items: page.items };
  }
  async function home(restart = false) {
    if (restart) {
      await stop(browser);
      ({ browser } = await start(dir, options));
    } else await browser.refresh();
    await waitText(browser, "main h1", /Главная/, 15000);
    return browser;
  }
  return { day, today, ids, invoke, record, ledger, home };
}
