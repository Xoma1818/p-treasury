import type { FreeMoney } from "./api";

export type VisiblePlan = Pick<FreeMoney, "today" | "until" | "baseCurrency" | "free" | "liquid" |
  "paymentsTotal" | "inflowTotal" | "reservedTotal" | "missingRates">;

export interface FreeOperation {
  id: string | null;
  date: string;
  payee: string | null;
  currency: string;
  /** Движения в валюте счёта. null означает отсутствие движения на эту дату. */
  before: number | null;
  after: number | null;
  /** Вклад в изменение свободных денег в основной валюте. */
  amount: number;
}

export interface FreeDetail {
  name: string;
  amount: number;
  operations: FreeOperation[];
  remainder: number | null;
}

export interface Comparison {
  previousDate: string | null;
  previousAmount: number | null;
  previousUntil: string | null;
  current: number;
  delta: number | null;
  changes: { title: string; amount: number; details: FreeDetail[] }[];
  reset: boolean;
  limited: boolean;
}

// Передаём только то, что нужно для защиты от устаревшего расчёта.
// Ядро само читает и проверяет все составляющие в одной транзакции.
export function expectedView({ today, until, baseCurrency, free, liquid, paymentsTotal, inflowTotal, reservedTotal }: VisiblePlan) {
  return { today, until, baseCurrency, free, liquid, paymentsTotal, inflowTotal, reservedTotal };
}
