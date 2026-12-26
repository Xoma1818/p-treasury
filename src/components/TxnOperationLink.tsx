import { useQueryClient } from "@tanstack/react-query";
import { useRef, useState, type ReactNode } from "react";
import { api } from "../lib/api";
import { useUi } from "../lib/store";
import { currentBudgetGeneration } from "../lib/uiPrefs";

/** Из расшифровки открываем актуальную операцию. Сам расчёт остаётся под панелью. */
export function TxnOperationLink({ id, children, label }: { id: string; children: ReactNode; label?: string }) {
  const client = useQueryClient();
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [failed, fail] = useState(false);
  const open = async (target: HTMLButtonElement) => {
    const generation = currentBudgetGeneration();
    if (generation === null || pending.current || useUi.getState().txnForm) return;
    pending.current = true;
    target.focus({ preventScroll: true });
    setBusy(true);
    fail(false);
    try {
      const txn = await client.fetchQuery({
        queryKey: ["transactions", "detail", generation, id],
        queryFn: () => api.getTransaction(id), staleTime: 0,
      });
      if (!target.isConnected || document.activeElement !== target || target.dataset.txnId !== id ||
          target.matches(":disabled") || generation !== currentBudgetGeneration()) return;
      const ui = useUi.getState();
      if (!ui.txnForm) ui.openTxnForm({ mode: "edit", txn });
    } catch {
      if (target.isConnected && generation === currentBudgetGeneration()) fail(true);
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  return <>
    <button type="button" className="link" data-txn-id={id} aria-haspopup="dialog" aria-label={label}
      aria-busy={busy || undefined} aria-disabled={busy || undefined}
      onClick={e => { if (e.detail <= 1) void open(e.currentTarget); }}>{children}</button>
    {failed && <span role="alert">Не удалось открыть операцию. Обновите данные.</span>}
  </>;
}
