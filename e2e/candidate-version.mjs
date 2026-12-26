import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// Версия сборки из репозитория служит независимым образцом для EXE и канала проверки.
export const candidateVersion = JSON.parse(readFileSync(new URL("../package.json", import.meta.url))).version;

export function sourceSchemaForUpgrade(version) {
  if (candidateVersion === "0.65.0" && version === "0.64.0") return 48;
  if (["0.64.0", "0.65.0"].includes(candidateVersion)) {
    if (version === "0.63.0") return 46;
    if (["0.57.0", "0.58.0"].includes(version)) return 45;
    if (version === "0.55.0") return 44;
  }
  if (version === "0.55.0" && ["0.56.0", "0.57.0", "0.58.0", "0.62.0", "0.62.1", "0.63.0"].includes(candidateVersion)) return 44;
  if (version === "0.57.0" && ["0.58.0", "0.62.0", "0.62.1", "0.63.0"].includes(candidateVersion)) return 45;
  if (version === "0.58.0" && ["0.62.0", "0.62.1", "0.63.0"].includes(candidateVersion)) return 45;
  if (["0.62.0", "0.62.1"].includes(version) && candidateVersion === "0.63.0") return 46;
  assert.fail(`Неизвестный переход ${version} → ${candidateVersion}`);
}

export async function checkCandidateNavigation(browser, version) {
  if (!["0.57.0", "0.58.0", "0.62.0", "0.62.1", "0.63.0", "0.64.0", "0.65.0"].includes(version)) return;
  await browser.$('.pulse-nav [data-testid="nav-more"]').waitForDisplayed({ timeout: 10000 });
  const sections = await browser.$$('.pulse-nav [data-testid="nav-list"] .pulse-tab[data-section]');
  assert.equal(sections.length, 5, "В «Пульсе 2.0» ожидаются пять основных вкладок");
}
