import type { Subscription } from "./api";
import type { TxnJump } from "./store";

/** Суммы отчёта в минимальных единицах. Средние по получателю и
 *  регулярные платежи — в валюте счёта, остальные — в основной. */
export interface HabitSpending {
  total: number;
  count: number;
  purchases: number;
  average: number | null;
  refunds: number;
  interest: number;
  allocationAdjustment: number;
}

export interface HabitCategory {
  categoryId: string;
  name: string;
  previous: HabitSpending;
  current: HabitSpending;
  diff: number;
  frequencyEffect: number | null;
  checkEffect: number | null;
  otherEffect: number;
  effects: ChangeEffect[];
  saving: number | null;
  annualSaving: number | null;
}

export interface ChangeEffect {
  kind: "frequency" | "average" | "purchases" | "refunds" | "interest" | "allocation";
  amount: number;
}

export interface CalendarReview {
  paymentId: string;
  status: "missing" | "similar" | "paid" | "scheduled" | "linked";
  date: string;
  repeatSource: string | null;
  plan: { id: string; active: boolean; nextAt: string | null } | null;
}

interface PurchaseSample {
  count: number;
  amount: number;
  days: number;
  paymentIds: string[];
}

export interface HabitsReport {
  baseCurrency: string;
  minorUnits: number;
  from: string;
  to: string;
  prevFrom: string;
  prevTo: string;
  hasHistory: boolean;
  statementGaps: number;
  missingRates: string[];
  change: number | null;
  categories: HabitCategory[];
  merchants: {
    payee: string;
    currencyCode: string;
    previous: number;
    current: number;
    previousCount: number;
    currentCount: number;
    paymentIds: string[];
  }[];
  smallLimit: number;
  small: PurchaseSample;
  payday: { dates: string[]; purchases: PurchaseSample } | null;
  subscriptions: Subscription[];
  calendar: CalendarReview[];
  priceRises: {
    payee: string;
    transactionId: string;
    date: string;
    period: Subscription["period"];
    oldAmount: number;
    newAmount: number;
    currencySymbol: string;
    minorUnits: number;
  }[];
}

/** Фильтр отчёта сохраняет дочерние категории, доли и даты учёта возвратов. */
export function habitExpenses(
  report: Pick<HabitsReport, "from" | "to" | "prevFrom" | "prevTo">,
  before: boolean,
  categoryId?: string,
): TxnJump {
  return {
    dateFrom: before ? report.prevFrom : report.from,
    dateTo: before ? report.prevTo : report.to,
    ...(categoryId ? { categoryId } : {}),
    counted: true,
    types: ["expense"],
  };
}
