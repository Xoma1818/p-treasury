import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { TrendCard } from "./Dashboard";
import { RingDividers } from "./RingDividers";
import { homeShares, shareUnavailable } from "../lib/categoryShares";
import type { Category, CategoryItem, CategoryReport } from "../lib/api";

const period = { month: "2026-05", start: "2026-04-15", end: "2026-05-14" };
const queryKey = ["byCategory", "expense", period.start, period.end];
const item = (id: string, amount: number, children: CategoryItem[] = []): CategoryItem => ({
  categoryId: id, name: "Остальное", amount, percent: 0, children,
});
const report = (items: CategoryItem[], missingRates: string[] = []): CategoryReport => ({
  items, missingRates, baseCurrency: "RUB", total: items.reduce((s, c) => s + c.amount, 0),
});
function render(client: QueryClient) {
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(TrendCard, { period })));
}

it("различает загрузку, ошибку, отсутствие операций, неизвестный курс и нулевой итог", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, retryOnMount: false } } });
  expect(render(client)).toContain("Загружаем расходы по категориям");
  expect(render(client)).not.toContain("расходов пока нет");
  const fail = () => client.fetchQuery({ queryKey, queryFn: async () => { throw Error("SQLite занят"); } });
  await expect(fail()).rejects.toThrow("SQLite занят");
  expect(render(client)).toContain("SQLite занят");
  expect(render(client)).not.toContain("расходов пока нет");
  client.setQueryData(queryKey, report([]));
  expect(render(client)).toContain("расходов пока нет");
  client.setQueryData(queryKey, report([], ["USD"]));
  expect(render(client)).toContain("Нет расходов с известным курсом");
  expect(render(client)).not.toContain("расходов пока нет");
  client.setQueryData(queryKey, report([item("a", 0)]));
  expect(render(client)).toContain("Итог равен нулю");
  expect(render(client)).not.toContain("donut-seg");
  await expect(fail()).rejects.toThrow("SQLite занят");
  expect(render(client)).toContain("Показан предыдущий результат");
  expect(render(client)).toContain("Итог равен нулю");
});

it("показывает суммы с учётом возврата без фиктивной доли, в том числе при отрицательной подкатегории", () => {
  const client = new QueryClient();
  client.setQueryData(["currencies"], [{ code: "RUB", symbol: "₽", minorUnits: 2 }]);
  const signed = report([item("p", 12_000), item("q", -2_000)]);
  client.setQueryData(queryKey, signed);
  expect(render(client)).toContain("•••"); // Настройки ещё не получены.
  client.setQueryData(["settings"], { settings: { hide_amounts: "0" }, prefsRevision: 1 });
  const html = render(client);
  expect(html).toContain("отрицательные суммы");
  expect(html).toMatch(/120\s*₽/);
  expect(html).toMatch(/−20\s*₽/);
  expect(html).toMatch(/100\s*₽/);
  expect(html).not.toContain("donut-seg");
  expect(shareUnavailable(report([item("p", 100, [item("q", -30), item("r", 130)])]))).toContain("отрицательные суммы");
});

it("сохраняет разные ID при совпадении имён и собирает остаток без потери целых единиц", () => {
  const r = report([item("1", 100), item("2", 80), item("3", 60), item("4", 40), item("5", 19), item("rest", 1)]);
  expect(shareUnavailable(r)).toBeNull();
  const parts = homeShares(r);
  expect(new Set(parts.map(p => p.id)).size).toEqual(parts.length);
  expect(parts.at(-1)).toEqual({ id: "rest", name: "Остальное", amount: 20 });
  expect(parts.reduce((s, p) => s + p.amount, 0)).toBe(r.total);
});

it("показывает выбранный цвет категории в кольце и легенде, даже при одинаковых названиях", () => {
  const client = new QueryClient();
  const category: Category = {
    id: "second", name: "Остальное", kind: "expense", parentId: null, sortOrder: 1,
    icon: "coffee", color: "rose", archived: true, transactionCount: 1, spendingExcluded: false, spendingExcludedEffective: false,
  };
  client.setQueryData(["categories", true], [category]);
  client.setQueryData(queryKey, report([item("first", 1200), item("second", 600), item("3", 300), item("4", 200), item("5", 100)]));
  const html = render(client);
  expect(html).toContain('stroke="var(--cat-rose)"');
  expect(html).toMatch(/<span(?=[^>]*data-testid="category-badge")(?=[^>]*data-color="rose")[^>]*>/);
  expect(html).toContain('data-icon="coffee"');
  expect(html).toContain('stroke="var(--muted)"');
});

it("разделяет одинаковые цвета на границах реальных долей, включая стык начала и конца кольца", () => {
  const client = new QueryClient();
  client.setQueryData(["categories", true], [
    { id: "a", name: "Жильё", kind: "expense", color: "mint" },
    { id: "b", name: "Медицина", kind: "expense", color: "mint" },
  ]);
  client.setQueryData(queryKey, report([item("a", 90), item("b", 10)]));
  const html = render(client);
  expect(html.match(/stroke="var\(--cat-mint\)"/g)).toHaveLength(2);
  expect(html).toContain('stroke-dasharray="90 10"');
  expect(html).toContain('stroke-dasharray="10 90"');
  expect(html).toContain('transform="rotate(0 70 70)"');
  expect(html).toContain('transform="rotate(324 70 70)"');
});

it("границы пропускают клики и оставляют цвет даже у доли в одну миллионную", () => {
  const dividers = (amounts: number[]) => renderToStaticMarkup(createElement(RingDividers, {
    amounts, total: amounts.reduce((sum, n) => sum + n, 0), center: 90, inner: 44, outer: 70, startAngle: -90,
  }));
  expect(dividers([0, 100, 0])).toBe("");
  const html = dividers([999999, 0, 1]);
  expect(html).toContain('pointer-events="none"');
  expect(html).toContain('transform="rotate(-90 90 90)"');
  const widths = [...html.matchAll(/stroke-width="([^"]+)"/g)].map(match => Number(match[1]));
  expect(widths).toHaveLength(2);
  for (const width of widths) {
    expect(width).toBeGreaterThan(0);
    expect(width).toBeLessThan(2 * Math.PI * 44 / 1_000_000);
  }
});
