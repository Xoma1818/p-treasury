import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { accountLook, CategoryBadge, LookMark } from "../components/CategoryMark";
import type { Category } from "./api";
import { CATEGORY_ICONS, CATEGORY_NO_ICON, categoryIconsMatching, isCategoryIcon, lookOf, resolveCategoryLook } from "./categoryLook";

const category = (name: string, fields: Partial<Category> = {}): Category => ({
  id: name, name, parentId: null, kind: "expense", icon: null, color: null, archived: false,
  sortOrder: 0, spendingExcluded: false, spendingExcludedEffective: false, transactionCount: 0, ...fields,
});
const mapOf = (...categories: Category[]) => new Map(categories.map(c => [c.id, c]));

describe("Оформление категорий", () => {
  it("находит значок по привычному названию, подписи или ключу", () => {
    const keys = (query: string) => categoryIconsMatching(query).map(([key]) => key);
    expect(keys("АПТЕК")).toContain("pill");
    expect(keys("Рестораны")).toContain("utensils");
    expect(keys("Заправки")).toContain("fuel");
    expect(keys("жилье")).toContain("house");
    expect(keys("лекарства")).toContain("pill");
    expect(keys("shopping BAG")).toContain("shopping-bag");
    expect(keys("   ")).toEqual(Object.keys(CATEGORY_ICONS));
    expect(keys("совершенно чужое слово")).toEqual([]);
  });

  it.each([
    ["Аптеки", "pill"], ["Кафе и рестораны", "utensils"], ["  МЕСТНЫЙ   ТРАНСПОРТ ", "bus"],
    ["ЖИЛЬЕ", "house"], ["Коммунальные платежи", "zap"], ["АЗС", "fuel"], ["Магазины", "shopping-cart"],
    ["Маркетплейсы", "shopping-bag"], ["Ювелирные изделия и часы", "gem"], ["Ремонт и мебель", "paint-roller"],
    ["МИКРОНАЛОГИ", "tag"], ["Подготовка к школе дома", "tag"], ["Отказ от аптек", "tag"],
    ["Необычное имя", "tag"], ["Проценты по займам", "percent"], ["Кэшбэк и бонусы", "gift"],
  ])("подбирает значок по полному названию %s", (name, icon) => {
    expect(resolveCategoryLook(category(name), mapOf()).icon).toBe(icon);
  });

  it("применяет ручной значок и цвет независимо у родителя и ребёнка", () => {
    const parent = category("Медицина", { icon: "house", color: "sky" });
    const child = category("Аптеки", { parentId: parent.id });
    const map = mapOf(parent);
    expect(resolveCategoryLook(child, map)).toMatchObject({ icon: "house", color: "sky" });
    expect(resolveCategoryLook({ ...child, icon: "pill" }, map)).toMatchObject({ icon: "pill", color: "sky" });
    expect(resolveCategoryLook({ ...child, color: "mint" }, map)).toMatchObject({ icon: "house", color: "mint" });
    expect(resolveCategoryLook(child, mapOf({ ...parent, icon: null }))).toMatchObject({ icon: "pill", color: "sky" });
  });

  it("различает явное отключение, автоматический значок и наследование", () => {
    const parent = category("Медицина", { icon: CATEGORY_NO_ICON, color: "pink" });
    const child = category("Аптеки", { parentId: parent.id });
    const map = mapOf(parent);
    expect(resolveCategoryLook(child, map)).toMatchObject({ icon: null, color: "pink" });
    expect(resolveCategoryLook({ ...child, icon: "pill" }, map).icon).toBe("pill");
    expect(resolveCategoryLook({ ...child, icon: CATEGORY_NO_ICON }, mapOf({ ...parent, icon: "pill" })).icon).toBeNull();
    const mark = renderToStaticMarkup(createElement(LookMark, { look: resolveCategoryLook(parent, map) }));
    expect(mark).toBe("");
  });

  it("показывает архивную категорию, даёт нейтральную метку неизвестной и пропускает отсутствующую", () => {
    const parent = category("Аптеки", { archived: true });
    const child = category("Моя подкатегория", { parentId: parent.id, icon: "imported-unknown", color: "magenta" });
    const map = mapOf(parent, child);
    expect(lookOf(child.id, map)).toMatchObject({ icon: "pill", color: "mint" });
    expect(lookOf(parent.id, map)).toMatchObject({ icon: "pill", color: "mint" });
    expect(resolveCategoryLook({ ...child, parentId: "нет" }, map)).toMatchObject({ icon: "tag", color: null });
    expect(lookOf("нет", map)).toMatchObject({ icon: null, color: null });
    expect(lookOf(null, map)).toMatchObject({ icon: null, color: null });
    expect(isCategoryIcon("__proto__")).toBe(false);
    expect(isCategoryIcon("constructor")).toBe(false);
    expect(isCategoryIcon(CATEGORY_NO_ICON)).toBe(false);
  });

  it("оставляет имя и скрытую сумму доступными для чтения, а подписи счетов — без автоиконки", () => {
    const c = category("Красота");
    const badge = renderToStaticMarkup(createElement(CategoryBadge, { name: c.name, look: lookOf(c.id, mapOf(c)), amount: "•••" }));
    expect(badge).toContain('data-icon="scissors"');
    expect(badge).toContain('aria-hidden="true"');
    expect(badge).toContain("Красота");
    expect(badge).toContain("•••");
    expect(accountLook({ icon: null, color: null })).toEqual({ icon: null, color: null });
    expect(accountLook({ icon: "wallet", color: "teal" })).toEqual({ icon: "wallet", color: "teal" });
    expect(accountLook({ icon: "__proto__", color: null })).toEqual({ icon: null, color: null });
  });
});
