import { afterEach, expect, it, vi } from "vitest";
import { api } from "./api";
import { installAppearanceIcon } from "./appearanceIcon";
import { DEFAULT_LOOK, showLook, useLook } from "./look";
import { showTheme } from "./theme";
import { afterUiPrefsSaved } from "./uiPrefs";

/** В браузере один вызов наблюдателя доставляет все изменения атрибутов за микрозадачу. */
function mainWindow() {
  const root = { dataset: { theme: "light" } };
  vi.stubGlobal("document", { documentElement: root });
  showLook(DEFAULT_LOOK);
  let changed!: () => Promise<void>;
  const observe = vi.fn();
  vi.stubGlobal("MutationObserver", class {
    constructor(callback: () => Promise<void>) { changed = callback; }
    observe = observe;
    disconnect() {}
  });
  const stop = installAppearanceIcon();
  expect(observe).toHaveBeenCalledWith(root, { attributes: true, attributeFilter: ["data-palette", "data-theme"] });
  return { root, changed, stop };
}

afterEach(() => {
  useLook.setState(DEFAULT_LOOK, true);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("после запуска отправляет только последний выбор, в том числе при восстановлении обеих настроек", async () => {
  let release!: () => void;
  const sync = vi.spyOn(api, "syncAppearanceIcon").mockResolvedValue()
    .mockImplementationOnce(() => new Promise<void>(resolve => { release = resolve; }));
  const { root, changed, stop } = mainWindow();
  try {
    expect(sync.mock.calls).toEqual([["petrol", "light"]]);
    showLook({ ...DEFAULT_LOOK, palette: "plum" });
    await changed();
    root.dataset.theme = "dark";
    showLook({ ...DEFAULT_LOOK, palette: "cobalt" });
    await changed();
    expect(sync).toHaveBeenCalledTimes(1);
    release();
    await vi.waitFor(() => expect(sync.mock.calls).toEqual([["petrol", "light"], ["cobalt", "dark"]]));
    showLook({ ...useLook.getState(), accent: "rose", density: "compact" });
    await changed();
    expect(sync).toHaveBeenCalledTimes(2);

    await afterUiPrefsSaved(async () => undefined);
    expect(sync).toHaveBeenCalledTimes(3);
    expect(sync).toHaveBeenLastCalledWith("cobalt", "dark");
  } finally { stop(); }
});

it("повторяет тот же цвет после ошибки и следует за системной темой", async () => {
  const system = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("window", Object.assign(new EventTarget(), { matchMedia: () => system }));
  const sync = vi.spyOn(api, "syncAppearanceIcon").mockRejectedValueOnce(new Error("занят")).mockResolvedValue();
  const log = vi.spyOn(console, "warn").mockImplementation(() => {});
  const { root, changed, stop } = mainWindow();
  try {
    await vi.waitFor(() => expect(log).toHaveBeenCalledOnce());
    showTheme("system");
    await changed();
    expect(sync.mock.calls).toEqual([["petrol", "light"], ["petrol", "light"]]);
    system.matches = true;
    system.dispatchEvent(new Event("change"));
    expect(root.dataset.theme).toBe("dark");
    await changed();
    expect(sync).toHaveBeenLastCalledWith("petrol", "dark");
  } finally { stop(); }
});
