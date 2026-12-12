// PL-1. Только учебные папки.
import assert from "node:assert/strict";
import { copyFile, mkdir, mkdtemp, readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { test } from "node:test";
import { click, start, stop, waitText } from "./app.mjs";
import { moneyBudget } from "./money-budget.mjs";

test("Первый запуск с найденной копией и просмотр примера", async t => {
  const fresh = await mkdtemp(join(tmpdir(), "kazna-vault-audit-"));
  const vault = join(fresh, "Kazna");
  await mkdir(vault);
  const name = "Мой бюджет.ptreasury";
  const target = join(vault, name);
  await t.test("У нового профиля одна копия с одной операцией", async child => {
    const { ids, record, invoke } = await moneyBudget(child, { Карта: 100_000 });
    const categoryId = await invoke("create_category", {
      input: { name: "Учебная покупка", kind: "expense", parentId: null },
    });
    await record({ type: "expense", accountId: ids.Карта, amount: 1250, categoryId });
    const saved = await invoke("vault_sync");
    assert.ok(saved.on && !saved.error);
    await copyFile(join(saved.dir, name), target);
  });
  const before = await readFile(target);
  const { browser } = await start(fresh, { env: {
    PTREASURY_VAULT_DIR: vault, WEBVIEW2_USER_DATA_FOLDER: join(fresh, "webview"),
    PTREASURY_UPDATE_URL: "http://127.0.0.1:9",
  } });
  t.after(() => stop(browser));
  await waitText(browser, '[data-testid="transfer-offer"]', /Найдены сохранённые данные[\s\S]*операций\s*1\b/);
  await click(browser, "Посмотреть на примере");
  await browser.$('//main//h1[normalize-space()="Главная"]').waitForDisplayed({ timeout: 10000 });
  // Дождаться реальной записи, иначе выключенный планировщик дал бы ложный успех.
  await browser.waitUntil(() => existsSync(join(vault, "Пример", name)), { timeout: 45000 });
  const after = await readFile(target);
  assert.ok(after.equals(before), "Демо изменило найденную копию без согласия на замену");
});
