import { afterEach, describe, expect, it, vi } from "vitest";
import { findSettings, recentSettings, rememberSavedSetting, rememberSetting, rememberViewChange, SETTINGS } from "./settingsDirectory";

afterEach(() => vi.unstubAllGlobals());

function inWindow() {
  let payload = "";
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("localStorage", {
    getItem: () => payload,
    setItem: (_: string, value: string) => { payload = value; },
  });
  return () => payload;
}

describe("Поиск по настройкам", () => {
  it("использует общий каталог и ищет по словам в любом порядке", () => {
    expect(new Set(SETTINGS.map(item => item.key)).size).toBe(SETTINGS.length);
    expect(findSettings("   ")).toEqual([]);
    expect(findSettings("  тЕМНАЯ  тема ").map(x => x.field)).toContain("uiTheme");
    expect(findSettings("плотность")[0].field).toBe("uiDensity");
    expect(findSettings("комфортный режим")[0].field).toBe("uiDensity");
    expect(findSettings("компактный")[0].field).toBe("uiDensity");
    expect(findSettings("история импорта")[0].dialog).toBe("history");
    expect(findSettings("место на диске")[0].section).toBe("storage");
  });
  it("запоминает только известные ключи, без путей и денег", () => {
    const payload = inWindow();
    rememberSetting("неизвестное поле");
    rememberSavedSetting("vault_dir");
    rememberSavedSetting("month_start_day");
    rememberViewChange("kazna.look", undefined, JSON.stringify({ palette: "plum", density: "normal", accent: "palette" }));
    expect(recentSettings()).toEqual(["uiPalette", "month"]);
    rememberSavedSetting("base_currency");
    rememberViewChange("kazna.fine", undefined, JSON.stringify({ week: "sun" }));
    rememberSavedSetting("quick_hotkey");
    rememberSavedSetting("base_currency");
    expect(payload()).toBe(JSON.stringify(["base", "hotkey", "week", "uiPalette"]));
  });
  it("учитывает оба направления переключения движения после выбора палитры", () => {
    inWindow();
    const regular = JSON.stringify({ palette: "plum", density: "normal", accent: "palette" });
    const reduced = JSON.stringify({ ...JSON.parse(regular), reducedMotion: true });
    rememberViewChange("kazna.look", undefined, regular);
    rememberViewChange("kazna.look", regular, reduced);
    expect(recentSettings()).toEqual(["uiMotion", "uiPalette"]);
    rememberSetting("week");
    rememberViewChange("kazna.look", reduced, regular);
    expect(recentSettings()).toEqual(["uiMotion", "week", "uiPalette"]);
  });
  it("работает при недоступном хранилище", () => {
    vi.stubGlobal("localStorage", { getItem() { throw Error(); }, setItem() { throw Error(); } });
    expect(() => rememberSetting("base")).not.toThrow();
    expect(recentSettings()).toEqual([]);
  });
});
