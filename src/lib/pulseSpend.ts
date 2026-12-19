import type { BankSums, CalendarDay, CalendarMonth, CategoryReport, Period, ReportFilter, Sums, TxnFilter } from "./api";
import { addDays, formatDate, monthBounds, monthGenitive, shiftMonth } from "./dates";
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
  if (!from || !to) return from ? "С " + formatDate(from) : to ? "По " + formatDate(to) : "Всё время";
  if (from.slice(0, 4) !== to.slice(0, 4) && Date.parse(to) - Date.parse(from) > 31 * 86_400_000)
    return formatDate(from) + " – " + formatDate(to);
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
    dateFrom: range.from || undefined, dateTo: range.to || undefined, accountId: mode.accountId,
    ...(mode.bank ? { bankMode: true } : { counted: true }),
  };
}

/** В банке тип проводки и направление аналитики могут не совпадать.
 * Открываем всю банковскую выборку дня, включая видимые исключённые строки. */
export function spendJump(day: string, mode: SpendMode, last = day): TxnJump {
  return {
    ...spendFilter({ from: day, to: last }, mode),
    ...(mode.bank ? { bankWithoutTransfers: mode.bankWithoutTransfers }
      : mode.includeOwnTransfers ? { includeOwnTransfers: true } : { types: ["expense" as const] }),
  };
}

// Внутренние ключи нужны только для выбора сектора. Категорию банка нельзя
// подменять категорией Kazna с похожим названием или типом проводки.
export const transferSlice = "pulse:outgoing-transfers";
export function categoryJump(range: SpendRange, mode: SpendMode, key: string): TxnJump {
  const scope = spendFilter(range, mode);
  if (mode.bank) return { ...scope, bankCategory: key, bankWithoutTransfers: mode.bankWithoutTransfers };
  if (key === transferSlice) return { ...scope, includeOwnTransfers: true, types: ["transfer"] };
  return { ...scope, categoryId: key, types: ["expense"], includeOwnTransfers: mode.includeOwnTransfers };
}

/** Суммы категорий, включая валюты и возвраты, уже посчитаны ядром. */
export function spendCategories(sums: Sums | BankSums, regular?: CategoryReport, transfers?: Sums): CategoryReport | null {
  const total = sums.expense;
  const percent = (value: number) => total > 0 ? Math.round(value * 100 / total) : 0;
  const item = (categoryId: string, name: string, amount: number) =>
    ({ categoryId, name, amount, percent: percent(amount), children: [] });
  if (sums.missingRates.length) return null;
  let items: CategoryReport["items"];
  if ("sourceRows" in sums) {
    if (!sums.expenseByCategory) return null;
    items = Object.entries(sums.expenseByCategory).map(([key, amount]) => item(key, key || "Без категории", amount));
  } else {
    if (!regular || regular.baseCurrency !== sums.baseCurrency || regular.missingRates.length ||
      (transfers && (transfers.baseCurrency !== sums.baseCurrency || transfers.missingRates.length))) return null;
    items = regular.items.map(c => ({ ...c, percent: percent(c.amount) }));
    if (transfers?.expense) items.push(item(transferSlice, "Свои переводы", transfers.expense));
  }
  // После правки операции один из запросов может обновиться раньше другого.
  if (items.reduce((sum, i) => sum + i.amount, 0) !== total) return null;
  items.sort((a, b) => b.amount - a.amount || a.name.localeCompare(b.name, "ru"));
  return { total, baseCurrency: sums.baseCurrency, missingRates: [], items };
}

export type SpendPoint = { date: string; to?: string; value: number; missing: boolean };

/** Обе крайние колонки входят в выборку, в том числе неполные месяцы выписки. */
export function spendSelection(points: SpendPoint[], anchor: number, cursor: number): SpendRange | null {
  const first = points[Math.min(anchor, cursor)];
  const last = points[Math.max(anchor, cursor)];
  return first && last ? { from: first.date, to: last.to ?? last.date } : null;
}

export function spendColumn(x: number, left: number, width: number, count: number) {
  if (width <= 0 || count <= 0) return -1;
  return Math.max(0, Math.min(count - 1, Math.floor((x - left) * count / width)));
}

export function spendDates({ from, to }: SpendRange, sums: Sums) {
  const points: SpendPoint[] = [];
  if (!from || !to) {
    const dates = Object.keys(sums.daily ?? {}).sort();
    if (!dates.length) return points;
    from ||= dates[0];
    to ||= dates[dates.length - 1];
  }
  const length = 1 + (Date.parse(to) - Date.parse(from)) / 86_400_000;
  if (length > 31) {
    // Длинная выписка и «Всё время» не создают тысячи кнопок. Показываем
    // месяцы или группы месяцев, сохраняя точные границы для журнала.
    const ordinal = (s: string) => Number(s.slice(0, 4)) * 12 + Number(s.slice(5, 7));
    const months = ordinal(to) - ordinal(from) + 1;
    const stride = Math.ceil(months / 31);
    for (let i = 0; i < months; i += stride) {
      const date = i ? shiftMonth(from, i) + "-01" : from;
      const end = i + stride >= months ? to : monthBounds(shiftMonth(from, i + stride - 1))[1];
      points.push({ date, to: end, value: 0, missing: false });
    }
    for (const [date, day] of Object.entries(sums.daily ?? {})) {
      if (date < from || date > to) continue;
      const point = points[Math.floor((ordinal(date) - ordinal(from)) / stride)];
      point.value += day.expense;
      point.missing ||= day.missingRate;
    }
    return points;
  }
  for (let i = 0; i < length; i++) {
    const date = addDays(from, i);
    const day = sums.daily?.[date];
    points.push({ date, value: day?.expense ?? 0, missing: !!day?.missingRate });
  }
  return points;
}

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
