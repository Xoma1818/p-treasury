import type { FreeMoney } from "./api";

export type VisiblePlan = Pick<FreeMoney, "today" | "until" | "baseCurrency" | "free" | "liquid" |
  "paymentsTotal" | "inflowTotal" | "reservedTotal" | "missingRates">;

export interface Comparison {
  previousDate: string | null;
  previousAmount: number | null;
  previousUntil: string | null;
  current: number;
  delta: number | null;
  changes: { title: string; amount: number; details: { name: string; amount: number }[] }[];
  reset: boolean;
}

// Передаём только то, что нужно для защиты от устаревшего расчёта.
// Ядро само читает и проверяет все составляющие в одной транзакции.
export function expectedView({ today, until, baseCurrency, free, liquid, paymentsTotal, inflowTotal, reservedTotal }: VisiblePlan) {
  return { today, until, baseCurrency, free, liquid, paymentsTotal, inflowTotal, reservedTotal };
}
