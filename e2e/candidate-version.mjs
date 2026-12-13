import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// Версия сборки из репозитория служит независимым образцом для EXE и канала проверки.
export const candidateVersion = JSON.parse(readFileSync(new URL("../package.json", import.meta.url))).version;

export async function checkCandidateNavigation(browser, version) {
  if (version !== "0.57.0") return;
  await browser.$('.pulse-nav [data-testid="nav-more"]').waitForDisplayed({ timeout: 10000 });
  const sections = await browser.$$('.pulse-nav [data-testid="nav-list"] .pulse-tab[data-section]');
  assert.equal(sections.length, 5, "В «Пульсе 2.0» ожидаются пять основных вкладок");
}
