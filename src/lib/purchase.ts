import { queryOptions } from "@tanstack/react-query";
import { api, type ForecastItem, type FreeMoney } from "./api";
import { addDays, formatDate } from "./dates";
import { AGGREGATE_STALE_MS } from "./queryPolicy";
import { currentBudgetGeneration } from "./uiPrefs";

export interface PurchasePreview {
  before: FreeMoney;
  salaryTitle: string | null;
  inflows: ForecastItem[];
  amount: number | null;
  afterFree: number;
  afterPerDay: number;
  shortfall: number;
  shortfallDate: string | null;
  beforeShortfall: number;
  beforeShortfallDate: string | null;
}

/** Главная и расшифровка используют один снимок. Введённую цену здесь не храним. */
export const freeBalanceQuery = (date: string) => queryOptions({
  queryKey: ["previewPurchase", currentBudgetGeneration(), date],
  queryFn: () => api.previewPurchase(),
  staleTime: AGGREGATE_STALE_MS,
});

export function freePeriod({ before, salaryTitle }: PurchasePreview) {
  return salaryTitle !== null
    ? `до зарплаты ${formatDate(before.until)}`
    : `до конца бюджетного месяца · по ${formatDate(addDays(before.until, -1))}`;
}
