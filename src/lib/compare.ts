import type { CategoryKind, CompareBy, ComparePeriods, CompareRow } from "./api";
import { addDays } from "./dates";
import type { TxnJump } from "./store";

/** ISO без времени разбирается в UTC. Переход на летнее время не меняет счёт дней. */
export function periodDays(start: string, end: string): number {
  return (Date.parse(end) - Date.parse(start)) / 86_400_000 + 1;
}

/** Границы обоих бюджетных месяцев уже получены из ядра. Не захватываем
 * следующий месяц, даже если в феврале меньше дней, чем в марте. */
export function equalDays(p: ComparePeriods, today: string): ComparePeriods {
  const count = Math.min(periodDays(p.aFrom, p.aTo), periodDays(p.bFrom, today < p.bTo ? today : p.bTo));
  return { ...p, aTo: addDays(p.aFrom, count - 1), bTo: addDays(p.bFrom, count - 1) };
}

export type CompareSide = "a" | "b";

export function periodJump(p: ComparePeriods, side: CompareSide, kind: CategoryKind | "balance"): TxnJump {
  return {
    dateFrom: side === "a" ? p.aFrom : p.bFrom, dateTo: side === "a" ? p.aTo : p.bTo,
    types: kind === "balance" ? ["expense", "income"] : [kind], counted: true,
  };
}

/** Ключ родителя встречается и в строке «без подкатегории».
 * В ней дочерние покупки уже учтены отдельно. */
export function rowJump(p: ComparePeriods, kind: CategoryKind, by: CompareBy, row: CompareRow, side: CompareSide, parent?: string): TxnJump {
  const filter = periodJump(p, side, kind);
  if (by === "payee") return { ...filter, comparePayee: row.key };
  if (by === "account") return { ...filter, accountId: row.key };
  return parent === row.key ? { ...filter, compareCategory: row.key } : { ...filter, categoryId: row.key };
}

/** Строки сравнения по группам: стало больше, стало меньше, без изменений. Порядок внутри — по силе изменения. */
export function splitRows(rows: CompareRow[]) {
  return {
    up: rows.filter((r) => r.diff > 0).sort((x, y) => y.diff - x.diff),
    down: rows.filter((r) => r.diff < 0).sort((x, y) => x.diff - y.diff),
    same: rows.filter((r) => r.diff === 0),
  };
}

/** При покупке с полным возвратом получатель может появиться без изменения суммы. */
export function hasNewAmount(row: Pick<CompareRow, "presence" | "diff">): boolean {
  return row.presence === "onlyB" && row.diff !== 0;
}

export function formatChange(percent: number | null): string {
  if (percent == null) return "—";
  if (percent > 0) return `+${percent} %`;
  if (percent < 0) return `−${Math.abs(percent)} %`;
  return "0 %";
}

/** Хорошее ли это изменение: расходы уменьшились или доходы выросли. */
export function isBetter(kind: CategoryKind, diff: number): boolean {
  return kind === "expense" ? diff < 0 : diff > 0;
}

/** Ширина полоски изменения в процентах половины шкалы (полоска растёт от середины). */
export function barWidth(diff: number, max: number): number {
  if (!max || !diff) return 0;
  return Math.max((Math.abs(diff) / max) * 100, 1.5);
}
