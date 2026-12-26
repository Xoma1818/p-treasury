import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, type Txn } from "../lib/api";
import { formatDate } from "../lib/dates";
import { useUi } from "../lib/store";
import { Money } from "./Money";

/** Р4: в панели операции — последние похожие (тот же получатель, а без него — та же категория).
 *  Щелчок или Enter открывает похожую операцию, «Все» — список в «Операциях» с тем же отбором.
 *  Если в форме есть несохранённые правки, сначала спрашиваем. */
export function SimilarTxns({ txn, dirty, canNavigate }: { txn: Txn; dirty: boolean; canNavigate: boolean }) {
  const { openTxnForm, showTransactions } = useUi();
  const [pending, setPending] = useState<(() => void) | null>(null);
  // Получатель сравнивается целиком (фильтр payee в ядре), а не общим поиском с комментариями.
  const by = txn.payee ? { payee: txn.payee } : txn.categoryId ? { categoryId: txn.categoryId } : null;
  const q = useQuery({
    queryKey: ["transactions", "similar", txn.id, by],
    queryFn: () => api.listTransactions({ ...by, limit: 6 }),
    enabled: !!by,
  });
  const items = (q.data?.items ?? []).filter((t) => t.id !== txn.id).slice(0, 5);
  if (!by || items.length === 0) return null;
  const guard = (act: () => void) => (dirty ? setPending(() => act) : act());
  return (
    <div className="similar" data-testid="similar-txns">
      <h3>
        {txn.payee ? `Ещё с «${txn.payee}»` : `Ещё в «${txn.categoryName ?? "категории"}»`}
        {canNavigate && <button
          type="button"
          className="link"
          onClick={() =>
            guard(() => {
              openTxnForm(null);
              showTransactions(by);
            })
          }
        >
          Все →
        </button>}
      </h3>
      {pending && (
        <div className="hint warn similar-confirm" role="alert" data-testid="similar-confirm">
          Изменения в этой операции не сохранены.{" "}
          <button
            type="button"
            className="link"
            onClick={() => {
              const act = pending;
              setPending(null);
              act();
            }}
          >
            Перейти без сохранения
          </button>
          <button type="button" className="link" autoFocus onClick={() => setPending(null)}>
            Остаться
          </button>
        </div>
      )}
      <ul>
        {items.map((t) => (
          <li key={t.id}>
            <button type="button" className="similar-row" onClick={() => guard(() => openTxnForm({ mode: "edit", txn: t }))}>
              <span>
                <span className="when">{formatDate(t.date)}</span>
                {t.payee || t.categoryName || t.note || "Без названия"}
              </span>
              <Money amount={t.type === "expense" ? -t.amount : t.amount} symbol={t.currencySymbol} minorUnits={t.minorUnits} signed={t.type !== "transfer"} />
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
