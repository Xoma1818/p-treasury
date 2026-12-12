export interface MonthAmounts {
  income: number;
  expense: number;
  incomplete: boolean;
}

export interface MonthTotals {
  start: string;
  end: string;
  startDay: number;
  accountIds: string[];
  baseCurrency: string;
  currencySymbol: string;
  minorUnits: number;
  withoutTransfers: boolean;
  transferSettings: Record<string, boolean>;
  report: MonthAmounts;
  bank: MonthAmounts;
  bankRows: number;
  reportMissing: string[];
  bankMissing: string[];
}

export interface MonthChange {
  ids: string[];
  reasons: string[];
  date: string;
  previousDate: string | null;
  countedDate: string | null;
  bankDate: string | null;
  refundDates: string[];
  reportBefore: MonthAmounts;
  reportNow: MonthAmounts;
  bankBefore: MonthAmounts;
  bankNow: MonthAmounts;
}

export interface MonthComparison {
  before: MonthTotals | null;
  now: MonthTotals;
  changes: MonthChange[];
}
