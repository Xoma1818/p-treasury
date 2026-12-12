import type { HabitSpending } from "./habits";

export interface HabitGoal {
  id: string | null;
  categoryId: string | null;
  categoryName: string;
  available: boolean;
  baseCurrency: string;
  state: "preview" | "active" | "stopped" | "finished";
  from: string;
  to: string;
  through: string | null;
  prevFrom: string;
  prevTo: string;
  days: number;
  target: number | null;
  previous: HabitSpending;
  current: HabitSpending;
  coverage: {
    name: string;
    bank: boolean;
    first: string | null;
    last: string | null;
    previousCovered: boolean;
    currentCovered: boolean;
  }[];
  missingRates: string[];
  expected: number | null;
  expectedSaving: number | null;
  met: boolean | null;
  purchaseChange: number | null;
  expenseChange: number | null;
  averageEffect: number | null;
}

export function targetCount(draft: string, previous: number) {
  const parsed = Number(draft);
  return /^\d+$/.test(draft) && Number.isSafeInteger(parsed) && parsed < previous ? parsed : null;
}

/** Успех определяет ядро только для законченных и сопоставимых периодов. */
export function goalStatus(goal: Pick<HabitGoal, "available" | "state" | "met">) {
  if (!goal.available) return "Категория недоступна";
  if (goal.state === "stopped") return "Цель завершена досрочно";
  if (goal.state === "active") return "Цель на 4 недели";
  if (goal.met == null) return "Итог пока неизвестен";
  return goal.met ? "Цель по числу покупок достигнута" : "Покупок больше, чем планировали";
}
