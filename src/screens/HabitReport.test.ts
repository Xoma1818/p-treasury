import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { today } from "../lib/dates";
import { afterUiPrefsSaved, currentBudgetGeneration } from "../lib/uiPrefs";
import { HabitReport } from "./HabitReport";

const period = { month: "2020-01", start: "2020-01-01", end: "2020-01-31" };
function setup() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const generation = currentBudgetGeneration();
  const goal = ["habits", generation, "goal", today()];
  const report = ["habits", generation, "report", "month", period.start, period.end, today(), 2, undefined];
  client.setQueryData(goal, { id: "goal", categoryName: "Старая цель", available: false });
  client.setQueryData(report, { categories: [], hasHistory: false, missingRates: ["XXX"] });
  const render = () => renderToStaticMarkup(createElement(QueryClientProvider, { client },
    createElement(HabitReport, {
      period, kind: "month", showSubscriptions: false, openOperations: () => {}, update: () => {},
    })));
  expect(render()).toContain("Старая цель");
  expect(render()).toContain("XXX");
  return { client, goal, report, render };
}

it("при восстановлении копии закрывает прежнюю цель и не показывает старый отчёт", async () => {
  const { render } = setup();
  await afterUiPrefsSaved(async () => {
    expect(render()).toContain('aria-busy="true"');
  });
  expect(render()).not.toMatch(/Старая цель|XXX/);
});

it("при ошибке обновления прячет устаревшие данные цели и отчёта", async () => {
  const { client, goal, report, render } = setup();
  for (const queryKey of [goal, report]) {
    await expect(client.fetchQuery({ queryKey, queryFn: async () => { throw new Error("Сбой"); } })).rejects.toThrow("Сбой");
  }
  const html = render();
  expect(html).toContain("Не удалось загрузить цель");
  expect(html).toContain("Не удалось загрузить данные");
  expect(html).not.toMatch(/Старая цель|XXX|Показан предыдущий/);
});
