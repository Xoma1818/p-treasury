import type { Txn } from "./api";

type InclusionTxn = Pick<Txn, "accountId" | "toAccountId" | "inclusionOverride" | "toInclusionOverride" | "effectiveIncluded" | "bankLegs">;

/** Состояние отметки строки. Отбор по дате и «Без переводов» меняют итоги,
 * но не решение пользователя об операции. У чека и перевода правила могут различаться. */
export function operationInclusion(items: InclusionTxn[], bankMode: boolean, accountId?: string): {
  pressed: boolean | "mixed"; hasOverride: boolean; available: boolean;
} {
  const sides: { inclusionOverride: boolean | null; effectiveIncluded: boolean }[] = [];
  for (const txn of items) {
    if (bankMode) {
      for (const leg of txn.bankLegs ?? []) {
        if (!accountId || leg.accountId === accountId) sides.push(leg);
      }
    } else {
      if (!accountId || accountId === txn.accountId) sides.push(txn);
      if (txn.toAccountId && (!accountId || accountId === txn.toAccountId)) {
        sides.push({ inclusionOverride: txn.toInclusionOverride, effectiveIncluded: txn.toInclusionOverride ?? true });
      }
    }
  }
  const included = sides.filter(s => s.inclusionOverride ?? s.effectiveIncluded).length;
  return {
    pressed: included === 0 ? false : included === sides.length ? true : "mixed",
    hasOverride: sides.some(s => s.inclusionOverride != null),
    available: sides.length > 0,
  };
}
