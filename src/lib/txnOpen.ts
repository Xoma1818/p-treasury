/** Р4: как открывается существующая операция — панелью справа (по умолчанию) или окном.
 *  Настройка интерфейса этого компьютера, хранится в localStorage. */
import { pushPref } from "./uiPrefs";

export type TxnOpen = "panel" | "dialog";
const KEY = "kazna.txnOpen";

export function savedTxnOpen(): TxnOpen {
  try {
    return localStorage.getItem(KEY) === "dialog" ? "dialog" : "panel";
  } catch {
    return "panel";
  }
}

export function saveTxnOpen(v: TxnOpen) {
  pushPref(KEY, v);
  try {
    localStorage.setItem(KEY, v);
  } catch {
    /* без запоминания */
  }
}

/** Нужна исходная строка, даже если между ней и закрытием открывали похожую
 * операцию или возврат. Группа, порядок и состав строк могут измениться. */
export function captureTxnFocus(): () => HTMLElement | null {
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const scope = opener?.closest<HTMLElement>('[role="dialog"], .card, .screen');
  const anchor = opener?.closest<HTMLElement>("[data-txn-id]");
  const id = anchor?.dataset.txnId;
  const row = opener?.closest<HTMLTableRowElement>("tr");
  const index = row?.rowIndex;
  const table = row?.closest("table");
  return () => {
    if (opener?.isConnected && !opener.matches(":disabled") && opener.getClientRects().length) return opener;
    if (!scope?.isConnected) return null;
    if (id) {
      const current = scope.querySelector<HTMLElement>(`:is(button, tr, [tabindex])[data-txn-id="${CSS.escape(id)}"]:not(:disabled)`);
      if (current) return current;
    }
    if (table?.isConnected && index != null) {
      for (let i = index; i < table.rows.length; i++) {
        if (table.rows[i].dataset.txnId) return table.rows[i];
      }
      for (let i = Math.min(index - 1, table.rows.length - 1); i >= 0; i--) {
        if (table.rows[i].dataset.txnId) return table.rows[i];
      }
    }
    return scope.querySelector<HTMLElement>("[data-txn-focus]");
  };
}
