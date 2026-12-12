import { queryOptions } from "@tanstack/react-query";
import { api, type ForecastItem, type FreeMoney } from "./api";
import { addDays, formatDate } from "./dates";
import { AGGREGATE_STALE_MS } from "./queryPolicy";
import { currentBudgetGeneration } from "./uiPrefs";

type PurchaseItem = Omit<ForecastItem, "kind"> & { kind: ForecastItem["kind"] | "cleared" | "opening" };

export interface PurchasePreview {
  before: Omit<FreeMoney, "income" | "payments"> & { income: PurchaseItem | null; payments: PurchaseItem[] };
  accountForecast?: import("./accountForecast").AccountForecast;
  salaryTitle: string | null;
  inflows: PurchaseItem[];
  amount: number | null;
  afterFree: number;
  afterPerDay: number;
  shortfall: number;
  shortfallDate: string | null;
  beforeShortfall: number;
  beforeShortfallDate: string | null;
}

/** Учитываем и даты отдельных платежей. Перенос может изменить дефицит
 * при той же итоговой сумме. Настройки отображения в сравнение не входят. */
export function samePurchasePlan(a: PurchasePreview, b: PurchasePreview) {
  return a.salaryTitle === b.salaryTitle
    && a.beforeShortfall === b.beforeShortfall
    && a.beforeShortfallDate === b.beforeShortfallDate
    && JSON.stringify(a.accountForecast) === JSON.stringify(b.accountForecast)
    && JSON.stringify(a.before) === JSON.stringify(b.before)
    && JSON.stringify(a.inflows) === JSON.stringify(b.inflows);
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
