import { queryOptions } from "@tanstack/react-query";
import { api, type ForecastItem, type FreeMoney } from "./api";
import type { ForecastRisk, Projection, TransferTrial } from "./accountForecast";
import { addDays, formatDate } from "./dates";
import { AGGREGATE_STALE_MS } from "./queryPolicy";
import { currentBudgetGeneration } from "./uiPrefs";

type PurchaseItem = Omit<ForecastItem, "kind"> & { kind: ForecastItem["kind"] | "cleared" | "opening" };

export interface PurchaseOptions {
  purchaseDate?: string | null;
  accountId: string | null;
  transfer: TransferTrial | null;
  includeSeries: string[];
}

export interface PossiblePayment {
  id: string;
  payee: string;
  date: string;
  period: "week" | "month" | "quarter" | "year";
  accountId: string;
  amount: number;
  baseAmount: number | null;
  scheduled: boolean;
  paidOn?: string | null;
  paidAccount?: string | null;
  similar: { title: string; date: string; accountId: string | null; accountName?: string | null; amount: number } | null;
  repeatSource: string | null;
}

export interface CardProjection extends Projection {
  freeMinimum: number;
  freeMinimumDate: string;
  freeClosing: number;
  firstGap: ForecastRisk | null;
}

export interface DailyRow {
  id: string;
  account: string;
  title: string;
  split: boolean;
  refund: boolean;
  currency: string;
  amount: number;
  /** Вклад в траты в основной валюте. У возврата отрицательный, у исключённой строки отсутствует. */
  counted: number | null;
  reason: "transfer" | "debt" | "account" | "category" | "purchase" | "excluded" | null;
}

export interface DailyImpact {
  remainingBefore: number;
  remainingAfter: number;
  excessBefore: number;
  excessAfter: number;
  tomorrowBefore: number | null;
  tomorrowAfter: number | null;
  pendingGap: number;
}

export interface CardScenario {
  earliestDate: string | null;
  dateIncomplete: boolean;
  before: CardProjection;
  after: CardProjection;
  afterPerDay: number;
  dailyImpact: DailyImpact | null;
  accounts: { id: string; before: CardProjection; after: CardProjection }[];
  alternatives: string[];
  sources: string[];
}

export interface PurchaseChoice {
  purchaseDate: string;
  accountId: string | null;
  transfer: TransferTrial | null;
  possible: PossiblePayment[];
  included: string[];
  planned: CardScenario;
  withSeries: CardScenario | null;
}

export interface PurchasePreview {
  todayAvailable: number | null;
  dailyImpact: DailyImpact | null;
  dailyPlan: {
    amount: number;
    spent: number;
    remaining: number;
    limitingDate: string;
    beforeInflows: number;
    rows: DailyRow[];
    freeByDay: number[];
  } | null;
  before: Omit<FreeMoney, "income" | "payments"> & { income: PurchaseItem | null; payments: PurchaseItem[] };
  accountForecast?: import("./accountForecast").AccountForecast;
  choice?: PurchaseChoice | null;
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
    && a.todayAvailable === b.todayAvailable
    && JSON.stringify(a.dailyPlan) === JSON.stringify(b.dailyPlan)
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
