import { api } from "./api";
import { useLook } from "./look";
import { currentBudgetGeneration, watchBudgetGeneration } from "./uiPrefs";

/** Главное окно передаёт цвет уже отрисованной темы, включая «Как в системе». */
export function installAppearanceIcon() {
  let applied: string | null = null;
  let running = false;
  let requested = false;

  async function sync() {
    requested = true;
    if (running) return;
    running = true;
    while (requested) {
      requested = false;
      const generation = currentBudgetGeneration();
      const { palette } = useLook.getState();
      const { theme } = document.documentElement.dataset;
      if (generation === null || (theme !== "light" && theme !== "dark")) continue;
      const key = `${generation}:${palette}:${theme}`;
      if (key === applied) continue;
      try {
        await api.syncAppearanceIcon(palette, theme);
        applied = key;
      } catch (error) {
        applied = null;
        console.warn("Не удалось обновить значок Kazna.", error);
      }
    }
    running = false;
  }

  // Восстановление ui_prefs меняет оба атрибута за один проход.
  const observer = new MutationObserver(sync);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-palette", "data-theme"] });
  const unwatch = watchBudgetGeneration(sync);
  void sync();
  return () => {
    observer.disconnect();
    unwatch();
    requested = false;
  };
}
