/** Суммы в прогнозе счёта — всегда в его собственной валюте. */
export interface TransferTrial {
  fromAccountId: string;
  toAccountId: string;
  currencyCode: string;
  amount: number;
}

export interface ForecastRisk {
  date: string;
  gap: number;
  payments: { title: string; amount: number }[];
}

export interface Projection {
  start: number;
  closing: number;
  minimum: number;
  minimumDate: string;
  freeMinimum?: number;
  freeMinimumDate?: string;
  freeClosing?: number;
  firstGap?: ForecastRisk | null;
  /** До зачислений сегодня, в валюте этого счёта или общего прогноза. */
  pendingGap: number;
  needed: number;
  /** Учитывает и нехватку к концу дня, и риск до зачисления. */
  transferNeeded: number;
  available: number;
  shortfall: ForecastRisk | null;
  reserveRisk: ForecastRisk | null;
}

export interface AccountLine {
  id: string;
  name: string;
  currencyCode: string;
  symbol: string;
  minorUnits: number;
  open: boolean;
  outsidePeriod?: boolean;
  canPay?: boolean;
  lastEntryOn?: string | null;
  reconciledOn?: string | null;
  reconciliationStale?: boolean;
  reserved: number;
  before: Projection;
}

export interface AccountForecast {
  today: string;
  until: string;
  baseCurrency: string;
  free: number;
  accounts: AccountLine[];
  unassigned: { date: string; title: string; amount: number; currencyCode: string }[];
  missingRates: string[];
  trial: { from: Projection; to: Projection } | null;
}

export const incompleteForecast = (plan: AccountForecast) =>
  !!(plan.unassigned.length || plan.missingRates.length || plan.accounts.some(a => (!a.open && !a.outsidePeriod) || a.reconciliationStale));

export function firstRisk(accounts: AccountLine[]) {
  // В первую очередь показываем опасность реальной нехватки, затем риск затронуть резерв.
  for (const kind of ["shortfall", "reserveRisk"] as const) {
    const account = accounts.filter(a => a.before[kind])
      .sort((a, b) => a.before[kind]!.date.localeCompare(b.before[kind]!.date))[0];
    if (account) return { account, kind, risk: account.before[kind]! };
  }
  const pending = accounts.find(a => a.before.pendingGap > 0);
  return pending ? { account: pending, kind: "pendingGap" as const, risk: { gap: pending.before.pendingGap } } : null;
}

export const sourcesFor = (plan: AccountForecast, to: AccountLine) =>
  plan.accounts.filter(a => a.open && to.open && a.id !== to.id && a.currencyCode === to.currencyCode);

/** Не выбираем источник автоматически, если после перевода есть риск для него. */
export function suggestedSource(plan: AccountForecast, to: AccountLine) {
  if (incompleteForecast(plan) || to.before.transferNeeded <= 0) return undefined;
  return sourcesFor(plan, to).find(a => a.before.available >= to.before.transferNeeded);
}

export function sameForecast(a: AccountForecast, b: AccountForecast) {
  return JSON.stringify({ ...a, trial: null }) === JSON.stringify({ ...b, trial: null });
}
