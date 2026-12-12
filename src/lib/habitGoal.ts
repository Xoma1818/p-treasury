import type { HabitSpending } from "./habits";
import type { TxnJump } from "./store";

export interface HabitScope {
  kind: "category" | "tag" | "payee";
  key: string;
}

export interface GoalDraft {
  scope: HabitScope;
  target?: number;
  replaceId?: string;
  historyId?: string;
}

export interface HabitCheckpoint {
  days: number;
  prevTo: string;
  through: string;
  previous: HabitSpending;
  current: HabitSpending;
  covered: boolean;
  missingRates: string[];
  frequencyEffect: number | null;
  averageEffect: number | null;
  expenseChange: number | null;
}

export interface HabitGoal {
  scope: HabitScope;
  id: string | null;
  categoryId: string | null;
  categoryName: string;
  available: boolean;
  baseCurrency: string;
  state: "preview" | "active" | "paused" | "stopped" | "finished";
  from: string;
  to: string;
  through: string | null;
  prevFrom: string;
  prevTo: string;
  days: number;
  target: number | null;
  repeatTarget: number | null;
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
  frequencyEffect: number | null;
  remaining: number | null;
  projectedCount: number | null;
  projectedPurchases: number | null;
  checkpoints: HabitCheckpoint[];
  pauses: { pausedOn: string; resumedOn: string | null; reason: string | null }[];
  previousPaymentIds: string[] | null;
  currentPaymentIds: string[] | null;
  countedDates?: string[] | null;
}

export function targetCount(draft: string, previous: number, repeatTarget?: number | null) {
  const parsed = Number(draft);
  return /^\d+$/.test(draft) && Number.isSafeInteger(parsed) && (parsed < previous || parsed === repeatTarget) ? parsed : null;
}

/** Успех определяет ядро только для законченных и сопоставимых периодов. */
export function goalStatus(goal: Pick<HabitGoal, "available" | "state" | "met"> & { scope?: HabitScope }) {
  if (!goal.available) return goal.scope?.kind === "tag" ? "Тег недоступен" : "Категория недоступна";
  if (goal.state === "stopped") return "Цель завершена досрочно";
  if (goal.state === "paused") return "Цель на паузе";
  if (goal.state === "active") return "Цель на 4 недели";
  if (goal.met == null) return "Итог пока неизвестен";
  return goal.met ? "Цель по числу покупок достигнута" : "Покупок больше, чем планировали";
}

export function goalOperations(goal: HabitGoal, before: boolean): TxnJump {
  const { scope } = goal;
  const paymentIds = before ? goal.previousPaymentIds : goal.currentPaymentIds;
  return {
    dateFrom: before ? goal.prevFrom : goal.from,
    dateTo: before ? goal.prevTo : goal.through ?? goal.from,
    counted: true, types: ["expense"],
    ...(!before && goal.countedDates ? { countedDates: goal.countedDates } : {}),
    ...(paymentIds !== null ? { paymentIds } : scope.kind === "category" ? { categoryId: scope.key } : { tagId: scope.key }),
  };
}
