import assert from "node:assert/strict";
import { test } from "node:test";
import { waitText, money } from "./app.mjs";
import { byTest, capture, moneyBudget, press } from "./money-budget.mjs";

test("Главная сравнивает только видимые суммы и отделяет поздние правки после перезапуска", async t => {
  const { day, ids, invoke, record, ledger, home } = await moneyBudget(t, { Карта: 4_500_000 });
  await invoke("set_setting", { key: "home_layout", value: JSON.stringify({ v: 3, preset: "overview" }) });
  const categories = await invoke("list_categories", { includeArchived: false });
  const categoryId = categories.find(c => c.kind === "expense").id;
  const selector = byTest("free-change");
  let b = await home();
  await waitText(b, selector, /следующем просмотре/);
  await invoke("set_setting", { key: "hide_amounts", value: "1" });
  await record({ type: "expense", accountId: ids.Карта, categoryId, amount: 10_001, date: day(-7), payee: "Кофе" });
  b = await home();
  await b.$(byTest("home-free")).waitForDisplayed();
  assert.equal((await b.$$(selector)).length, 0);
  await record({ type: "expense", accountId: ids.Карта, categoryId, amount: 240_000, payee: "Супермаркет" });
  await invoke("set_setting", { key: "hide_amounts", value: "0" });
  b = await home(true);
  await waitText(b, selector, /С прошлого просмотра/);
  await press(b, selector + " > details > summary");
  await waitText(b, selector, /Поздние правки/);
  await waitText(b, selector, /Покупки/);
  await waitText(b, selector + " .free-change-total", money("42 499,99"));
  await capture(b, "pulse24-free-change");
  assert.equal((await ledger()).items.length, 2);
});
