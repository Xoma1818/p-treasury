import type { CalendarDay, CalendarMonth, CategoryReport, Period, ReportFilter, Sums, TxnFilter } from "./api";
import { addDays, formatDate, monthGenitive } from "./dates";
import { formatMoney, HIDDEN_AMOUNT } from "./money";
import type { TxnJump } from "./store";

export type SpendPeriod = "month" | "week";
export type SpendRange = { from: string; to: string };

/** Нулевая сумма после возврата ещё не означает, что покупок за день не было. */
export function heatDayLabel(day: Pick<CalendarDay, "date" | "expense" | "noSpend">,
  calendar: Pick<CalendarMonth, "currencySymbol" | "minorUnits">, today: string, hidden: boolean) {
  const date = formatDate(day.date);
  if (day.date > today) return date;
  const amount = hidden ? HIDDEN_AMOUNT : formatMoney(Math.abs(day.expense), calendar.currencySymbol, calendar.minorUnits);
  const description = day.expense < 0 ? "возвраты превысили расходы на " + amount
    : day.noSpend ? "без трат" : "расходы за вычетом возвратов " + amount;
  return date + " · " + description;
}

/** Сравниваем равные отрезки. Лишние дни длинного месяца не заимствуем из текущего. */
export function spendRanges(day: string, period: SpendPeriod, month: Period, previous: Period) {
  if (period === "week") {
    return {
      current: { from: addDays(day, -6), to: day },
      previous: { from: addDays(day, -13), to: addDays(day, -7) },
    };
  }
  const elapsed = (Date.parse(day) - Date.parse(month.start)) / 86_400_000;
  const to = addDays(previous.start, elapsed);
  return {
    current: { from: month.start, to: day },
    previous: { from: previous.start, to: to < previous.end ? to : previous.end },
  };
}

/** Для произвольного отчёта сравниваем непосредственно предшествующий отрезок той же длины. */
export function reportSpendRanges(period: Period) {
  const days = 1 + (Date.parse(period.end) - Date.parse(period.start)) / 86_400_000;
  if (!Number.isInteger(days) || days < 1 || days > 31) return null;
  return {
    current: { from: period.start, to: period.end },
    previous: { from: addDays(period.start, -days), to: addDays(period.start, -1) },
  };
}

export function reportExpenseFilter({ from, to }: SpendRange, filter: ReportFilter): TxnFilter {
  return { ...filter, dateFrom: from, dateTo: to, counted: true, types: ["expense"] };
}

/** После правки операции один из двух запросов может обновиться раньше другого. */
export function sameExpense(data: Sums, report: CategoryReport) {
  return data.expense === report.total && data.baseCurrency === report.baseCurrency
    && data.missingRates.length === 0 && report.missingRates.length === 0 && !!data.daily;
}

export function spendLabel({ from, to }: SpendRange) {
  const short = (date: string) => Number(date.slice(8)) + " " + monthGenitive(date).slice(0, 3);
  if (from === to) return short(from);
  return (from.slice(0, 7) === to.slice(0, 7) ? Number(from.slice(8)) : short(from)) + "–" + short(to);
}

export interface SpendMode {
  bank: boolean;
  accountId?: string;
  bankWithoutTransfers: boolean;
  includeOwnTransfers: boolean;
}

export function spendFilter(range: SpendRange, mode: SpendMode): TxnFilter {
  return {
    dateFrom: range.from, dateTo: range.to,
    ...(mode.bank ? { bankMode: true, accountId: mode.accountId } : { counted: true }),
  };
}

/** В банке тип проводки и направление аналитики могут не совпадать.
 * Открываем всю банковскую выборку дня, включая видимые исключённые строки. */
export function spendJump(day: string, mode: SpendMode): TxnJump {
  return {
    ...spendFilter({ from: day, to: day }, mode),
    ...(mode.bank ? { bankWithoutTransfers: mode.bankWithoutTransfers }
      : mode.includeOwnTransfers ? { includeOwnTransfers: true } : { types: ["expense" as const] }),
  };
}

export function spendDates({ from, to }: SpendRange, sums: Sums) {
  const points = [];
  const length = 1 + (Date.parse(to) - Date.parse(from)) / 86_400_000;
  for (let i = 0; i < length; i++) {
    const date = addDays(from, i);
    const day = sums.daily?.[date];
    points.push({ date, value: day?.expense ?? 0, missing: !!day?.missingRate });
  }
  return points;
}

export type SpendPoint = ReturnType<typeof spendDates>[number];

/** Ноль остаётся на шкале и при возврате, превышающем траты за день. */
export function spendPlot(current: SpendPoint[], previous: SpendPoint[]) {
  const data = [...current, ...previous].map(d => d.value);
  const max = Math.max(0, ...data);
  const min = Math.min(0, ...data);
  const step = 320 / current.length;
  const x = (i: number) => step * (i + 0.5);
  const y = (v: number) => 117 - ((v - min) / (max - min || 1)) * 109;
  const line = (points: SpendPoint[]) => points.map((point, i) => {
    if (!i) return "M" + x(i) + " " + y(point.value);
    const mid = i * step;
    return "C" + mid + " " + y(points[i - 1].value) + " " + mid + " " + y(point.value) + " " + x(i) + " " + y(point.value);
  }).join(" ");
  return { x, y, line, step, zero: y(0) };
}
