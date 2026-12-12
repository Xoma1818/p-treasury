import type { Subscription } from "./api";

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
  saving: number | null;
  annualSaving: number | null;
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
  missingRates: string[];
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
