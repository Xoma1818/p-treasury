import { parseAmount } from "./money";

/** Первое поле — известная сторона операции. При разметке дохода это зачисление. */
export function transferAmounts({ amount, otherAmount, minor, otherMinor, creditFirst, crossCurrency }: {
  amount: string; otherAmount: string; minor: number; otherMinor: number; creditFirst: boolean; crossCurrency: boolean;
}) {
  const primary = parseAmount(amount, minor);
  const other = crossCurrency ? parseAmount(otherAmount, otherMinor) : primary;
  return { primary, debit: creditFirst ? other : primary, credit: creditFirst ? primary : other };
}
