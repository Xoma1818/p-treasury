import type { AccountForecast } from "./accountForecast";
import type { DailyImpact } from "./purchase";
import { parseAmount } from "./money";

export interface Charge {
  date: string;
  accountId: string;
  amount: number;
}

export interface DuePayment {
  date: string;
  accountId: string | null;
  title: string;
  amount: number;
}

export interface PlannedDeposit extends Charge {
  goalId: string;
  title: string;
  minimum: number;
}

export interface SimulationInput {
  mode: "basket" | "scenario";
  today: string;
  baseCurrency: string;
  until?: string;
  purchases?: Charge[];
  adviceIndex?: number;
  delayDays?: number;
  incomeCutPct?: number;
  salary?: { original: DuePayment; amount: number };
  payment?: { original: DuePayment; amount: number };
  savings?: { change: Charge; original: PlannedDeposit | null };
  targetAccountId?: string;
}

export interface Gap {
  date: string;
  amount: number;
  beforeInflows: boolean;
}

export interface Outlook {
  days: { date: string; free: number; available: number }[];
  firstGap: Gap | null;
  accounts: { id: string; closing: number; free: number; firstGap: Gap | null }[];
}

export interface SalaryWindow {
  before: Outlook;
  after: Outlook;
  purchaseTotal: number;
}

export interface TransferPlan {
  targetAccountId: string;
  blockedCredits: boolean;
  needed: number;
  uncovered: number;
  uncoveredDate: string | null;
  steps: {
    date: string;
    sourceAccountId: string;
    amount: number;
    sourceClosing: number;
    sourceFree: number;
    targetClosing: number;
    targetFree: number;
  }[];
  targetClosing: number;
  targetFree: number;
}

export interface Simulation {
  forecast: AccountForecast;
  salaryDate: string | null;
  delay: { main: SalaryWindow; extra: SalaryWindow } | null;
  salaries: DuePayment[];
  shiftedDate: string | null;
  payments: DuePayment[];
  deposits: PlannedDeposit[];
  purchaseTotal: number;
  advice: {
    maxPrice: number;
    limitingDate: string;
    affordableDate: string | null;
    existingGap: Gap | null;
    gapAccountId: string | null;
  } | null;
  dailyImpact: DailyImpact | null;
  before: Outlook;
  after: Outlook;
  transfers: TransferPlan | null;
}

export interface BasketRow {
  id: number;
  enabled: boolean;
  date: string;
  accountId: string;
  text: string;
}

// Только память окна. После смены бюджета, восстановления или изменения
// основной валюты прежние суммы и идентификаторы счетов не подходят.
let draft: { generation: number; code: string; rows: BasketRow[] } | null = null;
export function readBasket(generation: number | null, code: string) {
  return draft && draft.generation === generation && draft.code === code ? draft.rows : [];
}

export function storeBasket(generation: number | null, code: string, rows: BasketRow[]) {
  draft = generation == null ? null : { generation, code, rows };
}

export function basketCharges(rows: BasketRow[], plan: AccountForecast, minorUnits: number): Charge[] | null {
  const active: Charge[] = [];
  for (const row of rows) {
    if (!row.enabled) continue;
    const amount = parseAmount(row.text, minorUnits);
    if (!amount || amount < 0 || row.date < plan.today || row.date >= plan.until ||
        !plan.accounts.some(a => a.canPay && a.id === row.accountId)) return null;
    active.push({ date: row.date, accountId: row.accountId, amount });
  }
  return active;
}
