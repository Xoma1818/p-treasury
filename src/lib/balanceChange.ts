export interface AccountChange {
  accountId: string;
  name: string;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  opening: number;
  closing: number;
  change: number;
  net: number;
  investment: boolean;
}

export interface ChangeGroup {
  key: string;
  title: string;
  hint: string;
  amount: number;
  paymentIds: string[];
  parts: { accountId: string; amount: number }[];
}

export type BalanceView = "bank" | "bankWithoutTransfers" | "turnover";

export interface BalanceChange {
  comparison: {
    income: number;
    expense: number;
    net: number;
    toReport: number;
    missingRates: string[];
    reasons: { reason: string; amount: number; paymentIds: string[] }[];
  } | null;
  from: string;
  to: string;
  baseCurrency: string;
  currencySymbol: string;
  minorUnits: number;
  opening: number;
  closing: number;
  change: number;
  income: number;
  expense: number;
  net: number;
  groups: ChangeGroup[];
  accounts: AccountChange[];
  missingRates: string[];
  bankDateIds: string[];
  incomeIds: string[];
  expenseIds: string[];
}

/** Временное состояние перехода в журнал. Суммы всегда перечитываем. */
export interface BalanceOrigin {
  section: "home" | "budget";
  reviewMonth?: string;
  reviewNote?: string | null;
  bank?: { accountId: string; from: string; to: string };
  view?: BalanceView;
  from: string;
  to: string;
  accountIds: string[];
  source: string;
  expanded: string[];
  generation: number;
}

export function changeSelection(selected: string[], id: string): string[] {
  return selected.includes(id) ? selected.filter(value => value !== id) : [...selected, id];
}
