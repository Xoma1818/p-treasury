import { describe, expect, it } from "vitest";
import {
  DEFAULT_LAYOUT, LEGACY_LAYOUT, overviewLayout, pulseLayout, pulseRows, restorePulseWidth, DEFAULT_SHOWN,
  cardWidth, moveBlock, parseLayout, placeBefore, resetLayout, setCardWidth, toggleBlock, toggleHalf, toSetting, withOverspendSlot,
} from "./homeLayout";

describe("Главная по макету", () => {
  it("сохраняет треть и две трети независимо от порядка, прежней половины и второй строки", () => {
    const before = toSetting(DEFAULT_LAYOUT);
    const layout = setCardWidth(setCardWidth(DEFAULT_LAYOUT, "free", "third"), "accounts", "twoThirds");
    const saved = parseLayout(toSetting(layout));
    expect(saved).toEqual(layout);
    expect(saved.half).toBeUndefined();
    expect(cardWidth(saved, "free")).toBe("third");
    expect(cardWidth(moveBlock(saved, "accounts", 1), "accounts")).toBe("twoThirds");
    expect(pulseRows(saved, saved.order)).toMatchObject({ pair: false, trio: true });
    expect(setCardWidth(saved, "free", "third")).toBe(saved);
    const modified = setCardWidth(saved, "accounts", "full");
    expect(modified.thirds).toEqual({ free: 1 });
    expect(cardWidth(modified, "accounts")).toBe("full");
    expect(restorePulseWidth(restorePulseWidth(modified, "free"), "accounts")).toEqual(DEFAULT_LAYOUT);
    expect(toSetting(DEFAULT_LAYOUT)).toBe(before);
  });

  it("не теряет долю выключенного модуля при предпросмотре и сбросе", () => {
    const draft = setCardWidth(setCardWidth(LEGACY_LAYOUT, "invest", "twoThirds"), "recent", "third");
    const active = draft.order.filter(b => b !== "invest");
    for (const change of [pulseLayout, overviewLayout, resetLayout]) {
      const saved = parseLayout(toSetting(change(draft, active)));
      expect(saved.thirds).toEqual({ invest: 2 });
      expect(saved.order.indexOf("invest")).toBe(draft.order.indexOf("invest"));
    }
    expect(draft.groupedMain).toBeUndefined();
    expect(draft.thirds).toEqual({ invest: 2, recent: 1 });
    expect(resetLayout(draft)).toEqual(DEFAULT_LAYOUT);
  });

  it("отбрасывает неизвестные размеры и устраняет конфликт с половиной строки", () => {
    const saved = parseLayout(JSON.stringify({
      ...JSON.parse(toSetting(DEFAULT_LAYOUT)),
      thirds: { free: 1, accounts: "2", tiles: 3, days: 0, gone: 1 },
    }));
    expect(saved.thirds).toEqual({ free: 1 });
    expect(saved.manualWidths).toEqual(["free"]);
    expect(saved.half).toEqual(["accounts"]);
    expect(parseLayout(toSetting(saved))).toEqual(saved);
    expect(restorePulseWidth(saved, "free")).toEqual(DEFAULT_LAYOUT);
    expect(parseLayout(JSON.stringify({ v: 2, order: ["main"], thirds: { accounts: 1 } })).groupedMain).toBe(true);
  });

  it("использует макет для нового бюджета, сохраняя прежнюю Главную для старой пустой настройки", () => {
    const fresh = parseLayout('{"v":3,"preset":"overview"}');
    expect(fresh).toEqual(DEFAULT_LAYOUT);
    expect(fresh.order.filter(b => !fresh.hidden.includes(b)).slice(0, 6)).toEqual(["free", "accounts", "days", "recent", "actions", "tiles"]);
    expect(fresh.half).toEqual(["free", "accounts"]);
    expect(fresh.composition).toBe("pulse");
    expect(parseLayout(toSetting(fresh))).toEqual(fresh);
    expect(parseLayout("")).toEqual(LEGACY_LAYOUT);
    expect(withOverspendSlot(["tiles", "accounts", "recent", "checks"], "overview"))
      .toEqual(["tiles", "accounts", "recent", "overspend", "checks"]);
  });

  it("примеряет «Пульс 2.0» поверх личной раскладки, не меняя её и слоты отключённых модулей", () => {
    const personal = toggleHalf(toggleBlock(overviewLayout(LEGACY_LAYOUT), "quick"), "invest");
    const source = toSetting(personal);
    const model = pulseLayout(personal, personal.order.filter(block => block !== "invest"));
    expect(toSetting(personal)).toBe(source);
    expect(parseLayout(source)).toEqual(personal);
    expect(model.order.indexOf("invest")).toBe(personal.order.indexOf("invest"));
    expect(model.half).toContain("invest");
    expect(model.hidden).toContain("quick");
    expect(model.hidden).not.toContain("days");
    expect(model.order.filter(block => block !== "invest").slice(0, 5)).toEqual(["free", "accounts", "days", "recent", "actions"]);
    expect(pulseLayout(model, model.order.filter(block => block !== "invest"))).toEqual(model);
    const edited = toggleBlock(moveBlock(model, "free", 1), "actions");
    expect(parseLayout(toSetting(edited))).toEqual(edited);
    const classic = overviewLayout(edited);
    expect(classic.order).not.toContain("free");
    expect(classic.order).not.toContain("actions");
    expect(parseLayout(toSetting(classic))).toEqual(classic);
  });

  it("отличает ручную ширину графика от третьей колонки до и после сохранения", () => {
    const preset = DEFAULT_LAYOUT;
    expect(pulseRows(preset, preset.order).fitted("days")).toBe(true);
    const half = toggleHalf(preset, "days");
    expect(half.half).toContain("days");
    expect(pulseRows(half, half.order).trio).toBe(false);
    const full = parseLayout(toSetting(toggleHalf(half, "days")));
    expect(full.half).not.toContain("days");
    const rows = pulseRows(full, full.order);
    expect(rows.pair).toBe(true);
    expect(rows.fitted("days")).toBe(false);
    expect(rows.trio).toBe(false);
    expect(restorePulseWidth(full, "days")).toEqual(preset);
  });

  it("поочерёдно возвращает пропорции без потери ширины соседей", () => {
    const changed = toggleHalf(toggleHalf(DEFAULT_LAYOUT, "free"), "recent");
    const first = restorePulseWidth(changed, "free");
    expect(pulseRows(first, first.order).pair).toBe(true);
    expect(pulseRows(first, first.order).trio).toBe(false);
    expect(first.manualWidths).toEqual(["recent"]);
    expect(restorePulseWidth(first, "recent")).toEqual(DEFAULT_LAYOUT);
    expect(resetLayout(changed)).toEqual(DEFAULT_LAYOUT);
  });

  it("прямой выбор ширины не переключает её повторно и оставляет исходный макет для отмены", () => {
    const original = toSetting(DEFAULT_LAYOUT);
    const full = setCardWidth(DEFAULT_LAYOUT, "days", false);
    expect(full.manualWidths).toEqual(["days"]);
    expect(pulseRows(full, full.order).trio).toBe(false);
    expect(setCardWidth(full, "days", false)).toBe(full);
    const half = setCardWidth(full, "days", true);
    expect(half.half).toEqual(["free", "accounts", "days"]);
    expect(setCardWidth(half, "days", true)).toBe(half);
    expect(parseLayout(toSetting(half))).toEqual(half);
    expect(restorePulseWidth(half, "days")).toEqual(DEFAULT_LAYOUT);
    expect(toSetting(DEFAULT_LAYOUT)).toBe(original);
  });

  it("выделяет половину первой паре, а старую общую карточку разделяет по явному выбору", () => {
    const half = setCardWidth(DEFAULT_LAYOUT, "accounts", true);
    expect(pulseRows(half, half.order).pair).toBe(false);
    expect(pulseRows(half, half.order).trio).toBe(true);
    expect(restorePulseWidth(half, "accounts")).toEqual(DEFAULT_LAYOUT);
    const legacy = setCardWidth(LEGACY_LAYOUT, "recent", false);
    expect(legacy.groupedMain).toBeUndefined();
    expect(parseLayout(toSetting(legacy))).toEqual(legacy);
    expect(LEGACY_LAYOUT.groupedMain).toBe(true);
  });

  it("сравнение v2 не меняет свой вариант, выбранный макет сохраняет прочие карточки", () => {
    const old = parseLayout(JSON.stringify({ v: 2, order: ["invest", "main", "quick", "tiles"], hidden: ["tiles", "quick"], half: ["invest", "main"] }));
    const before = toSetting(old);
    const disabledSlot = old.order.indexOf("invest");
    const active = old.order.filter(b => b !== "invest");
    const overview = overviewLayout(old, active);
    expect(toSetting(old)).toBe(before);
    expect(old.groupedMain).toBe(true);
    expect(overview.groupedMain).toBeUndefined();
    expect(overview.order.indexOf("invest")).toBe(disabledSlot);
    expect(overview.half).toContain("invest");
    expect(overview.half).not.toContain("recent");
    expect(overview.hidden).toContain("quick");
    expect(overview.hidden).not.toContain("tiles");
    expect(overview.order.filter(b => b !== "invest").slice(0, 3)).toEqual(["tiles", "accounts", "recent"]);
    const edited = toggleHalf(moveBlock(overview, "recent", -1), "accounts");
    expect(parseLayout(toSetting(edited))).toEqual(edited);
  });
});

describe("своя Главная", () => {
  it("ставит активный перерасход сразу за сводкой или перед плитками, когда сводка скрыта", () => {
    expect(withOverspendSlot(["quick", "summary", "tiles", "checks"])).toEqual(["quick", "summary", "overspend", "tiles", "checks"]);
    expect(withOverspendSlot(["quick", "tiles", "checks"])).toEqual(["quick", "overspend", "tiles", "checks"]);
    expect(withOverspendSlot(["accounts", "recent", "checks"])).toEqual(["overspend", "accounts", "recent", "checks"]);
  });

  it("учитывает пользовательский порядок и скрытие карточки «Проверьте»", () => {
    expect(withOverspendSlot(["checks", "quick", "summary", "tiles"])).toEqual(["overspend", "checks", "quick", "summary", "tiles"]);
    expect(withOverspendSlot(["summary", "tiles", "quick"])).toEqual(["summary", "tiles", "quick"]);
  });

  it("пустая или повреждённая настройка — порядок по умолчанию", () => {
    expect(parseLayout("")).toEqual(LEGACY_LAYOUT);
    expect(parseLayout("{oops")).toEqual(LEGACY_LAYOUT);
    expect(parseLayout("null")).toEqual(LEGACY_LAYOUT);
    expect(parseLayout('{"v":3,"order":false}')).toEqual(LEGACY_LAYOUT);
  });

  it("неизвестные карточки отбрасываются, новые встают за своей соседкой", () => {
    const l = parseLayout(JSON.stringify({ order: ["main", "gone", "main", "quick"], hidden: ["tiles", "gone"] }));
    expect(l.order.slice(0, 3)).toEqual(["accounts", "recent", "plans"]);
    expect(l.order.slice(l.order.indexOf("quick"), l.order.indexOf("quick") + 3)).toEqual(["quick", "summary", "tiles"]);
    expect(l.order).toHaveLength(LEGACY_LAYOUT.order.length);
    expect(l.hidden).toEqual(["tiles"]);
  });

  it("сохранённый порядок без новых карточек 0.12 получает их на привычных местах", () => {
    const old = ["quick", "tiles", "cushion", "invest", "templates", "spend", "main", "plans", "reminders"];
    const l = parseLayout(JSON.stringify({ order: old, hidden: [] }));
    expect(l.order).toEqual(LEGACY_LAYOUT.order);
  });

  it("стрелки, перетаскивание и скрытие", () => {
    const all = { order: LEGACY_LAYOUT.order, hidden: [] };
    let l = moveBlock(all, "summary", -1);
    expect(l.order.slice(0, 2)).toEqual(["summary", "quick"]);
    l = moveBlock(l, "summary", -1);
    expect(l.order[0]).toBe("summary");
    l = placeBefore(l, "reminders", "summary");
    expect(l.order[0]).toBe("reminders");
    l = toggleBlock(toggleBlock(l, "cushion"), "spend");
    expect(l.hidden).toEqual(["cushion", "spend"]);
    expect(toggleBlock(l, "cushion").hidden).toEqual(["spend"]);
  });

  it("стрелки и перенос считают видимые позиции и сохраняют слот отключённого модуля", () => {
    const layout = { ...LEGACY_LAYOUT, order: ["quick", "invest", "recent", "spend"] as typeof LEGACY_LAYOUT.order };
    const visible = layout.order.filter((b) => b !== "invest");
    expect(placeBefore(layout, "quick", "recent", visible)).toBe(layout);
    expect(moveBlock(layout, "recent", -1, visible).order).toEqual(["recent", "invest", "quick", "spend"]);
    expect(moveBlock(layout, "quick", 1, visible).order).toEqual(["recent", "invest", "quick", "spend"]);
    expect(placeBefore(layout, "spend", "quick", visible).order).toEqual(["spend", "invest", "quick", "recent"]);
  });

  it("карточки 0.16 «Проверьте» и «Необычно» встают сразу за плитками баланса", () => {
    const old = ["quick", "summary", "tiles", "trend", "cushion", "invest", "goals", "subs", "days", "templates", "spend", "main", "plans", "reminders"];
    const l = parseLayout(JSON.stringify({ order: old, hidden: ["trend"] }));
    expect(l.order.slice(2, 5)).toEqual(["tiles", "checks", "unusual"]);
    expect(l.hidden).toEqual(["trend"]);
  });

  it("плитка 0.19 «Взгляд вперёд» встаёт сразу за подушкой", () => {
    const old = LEGACY_LAYOUT.order.filter((b) => b !== "ahead");
    const l = parseLayout(JSON.stringify({ order: old, hidden: [] }));
    expect(l.order[l.order.indexOf("cushion") + 1]).toBe("ahead");
  });

  it("по умолчанию видны пять основных блоков с общей строкой счетов и операций", () => {
    const shown = LEGACY_LAYOUT.order.filter((b) => !LEGACY_LAYOUT.hidden.includes(b));
    expect(shown).toEqual(["quick", "tiles", "checks", "accounts", "recent", "plans"]);
    expect(LEGACY_LAYOUT.groupedMain).toBe(true);
    expect(LEGACY_LAYOUT.hidden).toHaveLength(LEGACY_LAYOUT.order.length - DEFAULT_SHOWN.length);
  });

  it("0.21: уже настроенная Главная не меняется, сохранение — в новом виде", () => {
    const old = parseLayout(JSON.stringify({ order: LEGACY_LAYOUT.order, hidden: ["trend"] }));
    expect(old.hidden).toEqual(["trend"]);
    const saved = JSON.parse(toSetting(old));
    expect(saved).toEqual({ order: LEGACY_LAYOUT.order, hidden: ["trend"], v: 3, groupedMain: true });
  });

  it("0.21: в новой раскладке карточки из будущих обновлений приходят скрытыми", () => {
    const order = LEGACY_LAYOUT.order.filter((b) => b !== "ahead" && b !== "checks");
    const l = parseLayout(JSON.stringify({ order, hidden: [], v: 2 }));
    expect(l.hidden).toEqual(["ahead"]);
    expect(l.order).toContain("checks");
  });
});

describe("карточки в половину ширины (Г7)", () => {
  it("переключаются и сохраняются, неизвестные отбрасываются", async () => {
    const { toggleHalf } = await import("./homeLayout");
    const l = toggleHalf(LEGACY_LAYOUT, "tiles");
    expect(l.half).toEqual(["tiles"]);
    expect(parseLayout(toSetting(l)).half).toEqual(["tiles"]);
    expect(toggleHalf(l, "tiles").half).toBeUndefined();
    expect(parseLayout(JSON.stringify({ ...JSON.parse(toSetting(l)), half: ["tiles", "nope"] })).half).toEqual(["tiles"]);
    expect(parseLayout(toSetting(LEGACY_LAYOUT)).half).toBeUndefined();
  });
});

describe("совместимость объединённой строки и раздельных карточек", () => {
  it.each([undefined, 2])("раскрывает старый main на прежнем месте с его видимостью и шириной, v=%s", (v) => {
    const order = LEGACY_LAYOUT.order.filter((b) => b !== "accounts" && b !== "recent");
    const layout = parseLayout(JSON.stringify({ v, order: ["main", ...order], hidden: ["main", "trend"], half: ["main", "quick"] }));
    expect(layout.order).toEqual(["accounts", "recent", ...order]);
    expect(layout.hidden).toEqual(["accounts", "recent", "trend"]);
    expect(layout.half).toEqual(["accounts", "recent", "quick"]);
    expect(layout.groupedMain).toBe(true);
    expect(parseLayout(toSetting(layout))).toEqual(layout);
  });

  it("скрытие одного элемента пары и изменения остальных карточек сохраняют общую строку", () => {
    const hidden = toggleBlock(LEGACY_LAYOUT, "recent");
    const moved = moveBlock(hidden, "summary", -1);
    const resized = toggleHalf(moved, "tiles");
    expect(resized.groupedMain).toBe(true);
    expect(resized.hidden).toContain("recent");
    expect(resized.hidden).not.toContain("accounts");
    expect(parseLayout(toSetting(resized))).toEqual(resized);
    expect(placeBefore(resized, "accounts", "recent")).toBe(resized);
  });

  it("перемещение или смена ширины дочерней карточки разделяет пару вплоть до сброса", () => {
    const moved = placeBefore(LEGACY_LAYOUT, "recent", "quick");
    expect(moved.order[0]).toBe("recent");
    expect(moved.groupedMain).toBeFalsy();
    expect(placeBefore(moved, "recent", "plans").groupedMain).toBeFalsy();
    const resized = toggleHalf(LEGACY_LAYOUT, "recent");
    expect(resized.half).toEqual(["recent"]);
    expect(resized.groupedMain).toBeFalsy();
    expect(resetLayout(resized)).toEqual(DEFAULT_LAYOUT);
  });

  it("вставка третьей карточки в общую строку сохраняет выбранное место", () => {
    const layout = placeBefore(LEGACY_LAYOUT, "quick", "recent");
    expect(layout.order.slice(layout.order.indexOf("accounts"), layout.order.indexOf("recent") + 1)).toEqual(["accounts", "quick", "recent"]);
    expect(layout.groupedMain).toBeFalsy();
    expect(parseLayout(toSetting(layout))).toEqual(layout);
  });

  it("перенос мимо пары сохраняет её общей и оставляет слот выключенного модуля", () => {
    const layout = parseLayout(JSON.stringify({ v: 2, order: ["quick", "invest", "main", ...LEGACY_LAYOUT.order.filter((b) => !["quick", "invest", "accounts", "recent"].includes(b))] }));
    const visible = layout.order.filter((b) => b !== "invest");
    const moved = placeBefore(layout, "quick", "summary", visible);
    expect(moved.order.slice(0, 5)).toEqual(["accounts", "recent", "invest", "quick", "summary"]);
    expect(moved.groupedMain).toBe(true);
  });

  it("при раскрытии «Своих цифр» из v3 сохраняет позиции, ширину и разделение карточек", () => {
    const moved = placeBefore(LEGACY_LAYOUT, "accounts", "quick");
    const resized = toggleHalf(moved, "accounts");
    const saved = parseLayout(toSetting(resized));
    const revealed = parseLayout(toSetting(toggleBlock(saved, "figures")));
    expect(revealed).toEqual({ ...resized, hidden: resized.hidden.filter((b) => b !== "figures") });
  });

  it("сброс меняет только доступные модули", () => {
    const invest = placeBefore(LEGACY_LAYOUT, "invest", "summary");
    const recent = placeBefore(invest, "recent", "quick");
    const chosen = toggleHalf(toggleBlock(toggleHalf(recent, "recent"), "invest"), "invest");
    const slot = chosen.order.indexOf("invest");
    const active = chosen.order.filter((b) => b !== "invest");
    const cleared = resetLayout(chosen, active);
    expect(cleared.order.indexOf("invest")).toBe(slot);
    expect(cleared.half).toEqual(["free", "accounts", "invest"]);
    expect(cleared.hidden).not.toContain("invest");
    expect(cleared.order.filter((b) => b !== "invest")).toEqual(DEFAULT_LAYOUT.order.filter((b) => b !== "invest"));
    expect(cleared.groupedMain).toBeUndefined();
    expect(parseLayout(toSetting(cleared))).toEqual(cleared);
  });
});
