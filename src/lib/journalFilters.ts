import type { TxnFilter, TxnType } from "./api";
import type { TxnJump } from "./store";

export const WITHOUT_TRANSFERS: TxnType[] = ["expense", "income", "adjustment"];
export type JournalFilter = TxnFilter & Pick<TxnJump, "subscription" | "includeOwnTransfers" | "bankWithoutTransfers"> & { withoutTransfers?: boolean };

/** Переходы и сохранённые виды 0.46.0 передают набор типов вместо переключателя. */
export function readJournalFilter(filter: JournalFilter): JournalFilter {
  const types = filter.types;
  return types?.length === WITHOUT_TRANSFERS.length && WITHOUT_TRANSFERS.every((type) => types.includes(type))
    ? { ...filter, types: undefined, withoutTransfers: true }
    : filter;
}

/** Сохраняем обычный вид без переводов в формате, который понимает и 0.46.0. */
export function saveJournalFilter({ search: _search, ...filter }: JournalFilter): JournalFilter {
  if (!filter.withoutTransfers || filter.types?.length) return filter;
  const { withoutTransfers: _mode, ...rest } = filter;
  return { ...rest, types: WITHOUT_TRANSFERS };
}

export function journalTransactionFilter({ subscription, withoutTransfers, includeOwnTransfers: _totals, bankWithoutTransfers: _bankTotals, ...filter }: JournalFilter, paymentIds?: string[]): TxnFilter {
  if (filter.bankMode) {
    delete filter.counted;
    delete filter.budgetMonth;
  } else {
    delete filter.bankCategory;
  }
  if (!filter.counted) delete filter.countedDates;
  if (subscription) filter.paymentIds = paymentIds ?? [];
  if (withoutTransfers) {
    filter.types = filter.types?.length ? filter.types.filter((type) => type !== "transfer") : WITHOUT_TRANSFERS;
    // Ядро трактует пустой список типов как «все типы», а пустой список платежей как пустую выборку.
    if (filter.types.length === 0) filter.paymentIds = [];
  }
  return filter;
}
