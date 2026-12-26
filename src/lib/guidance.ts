import type { Check, WeekSummary } from "./api";

export interface SpendingPace {
  average: number;
  projected: number;
  firstGap: string | null;
  firstGapAmount: number;
  reduceBy: number;
}
export interface PaceReceipt {
  id: string;
  date: string;
  title: string;
  account: string;
  amount: number;
  returned: number;
}
export interface Outlook {
  currency: string;
  from: string;
  until: string;
  reason: string | null;
  pace: SpendingPace | null;
  candidates: PaceReceipt[];
  comparison: { pace: SpendingPace | null; reason: string | null; removed: number } | null;
}
export interface Coverage {
  accountId: string; name: string; checked: string | null; lastDate: string | null; stale: boolean; recent: boolean;
}
interface Trend {
  name: string; diff: number; saving: number | null; frequencyEffect: number | null; checkEffect: number | null;
  otherEffect: number; current: { count: number }; previous: { count: number };
}
export interface Digest {
  currency: string; week: WeekSummary; growth: Trend | null; suggested: Trend | null;
  payments: { date: string; amount: number; title: string }[]; unusual: (Check & { paymentIds: string[] })[];
  truncated: boolean; contributions: number; missing: string[]; comparable: boolean; nextEnd: string;
}
export interface BankCard {
  expense: number; income: number; whole: boolean;
}
export interface BankScreen extends BankCard {
  accounts: string[]; currency: string; from: string; to: string;
  withoutTransfers: boolean;
  other?: BankCard;
}
export interface BankMatch {
  sourceRows: number; unknown: number; missing: string[]; expense: number; income: number; expenseGap: number; incomeGap: number;
  hints: { label: string; matches: boolean; ids: string[]; expense: number; income: number }[];
}

export function coverageStatus(rows: Coverage[]) {
  if (rows.some(row => row.stale)) return { kind: "danger", text: "Сверенные операции изменились" };
  if (!rows.length || rows.every(row => !row.checked)) return { kind: "unknown", text: "Остатки ещё не сверены" };
  if (rows.every(row => row.recent)) return { kind: "good", text: "Все счета сверены сегодня" };
  return { kind: "pending", text: "Сверено сегодня · " + rows.filter(row => row.recent).length + " из " + rows.length };
}
