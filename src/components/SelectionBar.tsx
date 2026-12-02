// Сумма выделенных операций и действия с пачкой. Изменение отменяется одним Ctrl+Z.
import { useQuery } from "@tanstack/react-query";
import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, type BulkResult, type Sums, type TxnFilter } from "../lib/api";
import { useAccounts, useCategories } from "../lib/queries";
import { plural } from "../lib/receipt";
import { useAction } from "../lib/useAction";
import { AccountSelect, CategorySelect } from "./Fields";
import { Hint } from "./Hint";
import { ErrorText } from "./Modal";
import { BaseMoney } from "./Money";

type Mode = "category" | "payee" | "account" | "tag" | "delete" | null;

/** Место рядом с глобальной отменой. Выбор строк и форма живут в текущем журнале. */
export const JournalActionsSlot = createContext<HTMLDivElement | null>(null);

/** Почему строки пропущены: зависит от действия. */
const SKIP_WHY: Record<Exclude<Mode, null>, string> = {
  category: "переводы, корректировки, платежи по долгам и операции другого вида (доход или расход) эту категорию не получают",
  payee: "платежи по долгам меняются в карточке долга",
  account: "платежи по долгам, корректировки, операции в другой валюте и переводы на этот же счёт остались как были",
  tag: "у них тег уже был или его не было",
  delete: "платежи по долгам удаляются в карточке долга",
};

const DONE: Record<Exclude<Mode, null>, string> = {
  category: "Категория поставлена",
  payee: "Получатель изменён",
  account: "Счёт изменён",
  tag: "Теги обновлены",
  delete: "Удалено",
};

export function resultText(mode: Exclude<Mode, null>, r: BulkResult) {
  const head = `${DONE[mode]}: ${r.changed} ${plural(r.changed, "операция", "операции", "операций")}`;
  if (!r.skipped) return `${head}. Отменить — Ctrl+Z.`;
  return `${head}, пропущено ${r.skipped}: ${SKIP_WHY[mode]}. Отменить — Ctrl+Z.`;
}

export function SelectionBar({ ids, countedPeriod, includeOwnTransfers, filter: scope, bankWithoutTransfers, onClear, onDone }: {
  ids: string[];
  countedPeriod: boolean;
  includeOwnTransfers: boolean;
  filter: TxnFilter;
  bankWithoutTransfers?: boolean;
  onClear: () => void;
  onDone: () => void;
}) {
  const slot = useContext(JournalActionsSlot);
  const selected = ids.length > 0;
  const key = selected ? [...ids].sort().join(",") : "";
  const filter = scope.bankMode ? { ...scope, paymentIds: ids } : { paymentIds: ids, accountId: scope.accountId };
  const sums = useQuery({
    queryKey: scope.bankMode ? ["bankSums", filter, !bankWithoutTransfers] : includeOwnTransfers ? ["sumFiltered", filter, "includeOwnTransfers"] : ["sumSelected", key],
    queryFn: () => scope.bankMode ? api.bankSums(filter, !bankWithoutTransfers) : includeOwnTransfers ? api.sumFiltered(filter, true) : api.sumSelected(ids),
    enabled: selected,
  });
  const [action, setAction] = useState<{ key: string; mode: Mode; focusDelete?: boolean }>({ key, mode: null });
  if (action.key !== key) setAction({ key, mode: null });
  const mode = action.key === key ? action.mode : null;
  const setMode = (next: Mode) => setAction({ key, mode: next });
  const activeAction = useRef(action);
  useLayoutEffect(() => { activeAction.current = action; }, [action]);
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => {
    if (!message) return;
    const t = window.setTimeout(() => setMessage(null), 10000);
    return () => window.clearTimeout(t);
  }, [message]);
  if (!slot || (!selected && !message)) return null;

  return createPortal(
    <div className={selected ? "sel-bar active" : "sel-bar"} data-testid="sel-bar" role="region" tabIndex={0} aria-label={selected ? "Выбранные операции" : "Результат изменения"}>
      {selected && <div className="sel-sum">
        {sums.isError
          ? <span className="error" role="alert">Не удалось посчитать выбранные операции. <button type="button" className="link" onClick={() => void sums.refetch()}>Повторить</button></span>
          : <SumLine s={sums.data} countedPeriod={countedPeriod} includeOwnTransfers={includeOwnTransfers && !scope.bankMode} />}
      </div>}
      {selected && (
        <div className="sel-actions">
          {mode === null && (
            <>
              <button className="btn small" onClick={() => (setMessage(null), setMode("category"))}>
                Категория
              </button>
              <button className="btn small" onClick={() => (setMessage(null), setMode("payee"))}>
                Получатель
              </button>
              <button className="btn small" onClick={() => (setMessage(null), setMode("account"))}>
                Счёт
              </button>
              <button className="btn small" onClick={() => (setMessage(null), setMode("tag"))}>
                Тег
              </button>
              <button className="btn small danger" autoFocus={action.key === key && action.focusDelete} onClick={() => (setMessage(null), setMode("delete"))} data-testid="bulk-delete">
                Удалить
              </button>
              <Hint of="txn.bulk" />
              <button className="link" onClick={onClear} title="Esc">
                Снять выделение
              </button>
            </>
          )}
          {mode && (
            <BulkForm
              mode={mode}
              ids={ids}
              onCancel={() => setAction({ key, mode: null, focusDelete: mode === "delete" })}
              onDone={(r) => {
                if (activeAction.current === action) {
                  setMessage(resultText(mode, r));
                  setMode(null);
                  onDone();
                }
              }}
            />
          )}
        </div>
      )}
      {message && (
        <div className="sel-message" data-testid="bulk-message" role="status">
          {message}
        </div>
      )}
    </div>, slot
  );
}

function SumLine({ s, countedPeriod, includeOwnTransfers }: { s: Sums | undefined; countedPeriod: boolean; includeOwnTransfers: boolean }) {
  if (!s) return <span className="muted">Считаем выбранные…</span>;
  return (
    <span data-testid="sel-sum">
      <b>
        Выбрано {s.count}
      </b>
      : {includeOwnTransfers ? "расходы + исходящие переводы" : "расходы"} <BaseMoney amount={s.expense} currencyCode={s.baseCurrency} />,{" "}
      {includeOwnTransfers ? "доходы + входящие переводы" : "доходы"} <BaseMoney amount={s.income} currencyCode={s.baseCurrency} />, итог{" "}
      <b className={s.total < 0 ? "minus" : s.total > 0 ? "plus" : undefined}>
        <BaseMoney amount={s.total} currencyCode={s.baseCurrency} signed />
      </b>
      {countedPeriod && <span className="muted"> · выбранные операции целиком</span>}
      {s.missingRates.length > 0 && <span className="warn"> · нет курса {s.missingRates.join(", ")}: такие не вошли</span>}
    </span>
  );
}

function BulkForm({ mode, ids, onCancel, onDone }: { mode: Exclude<Mode, null>; ids: string[]; onCancel: () => void; onDone: (r: BulkResult) => void }) {
  const categories = useCategories().data ?? [];
  const accounts = useAccounts().data ?? [];
  const tags = useQuery({ queryKey: ["tags"], queryFn: api.listTags, enabled: mode === "tag" }).data ?? [];
  const [value, setValue] = useState("");
  const n = ids.length;
  const word = plural(n, "операцию", "операции", "операций");
  // Удаление, счёт и получатель меняют разбитый чек целиком: говорим об этом до подтверждения.
  const wholeReceipt = mode === "delete" || mode === "account" || mode === "payee";
  const extraQ = useQuery({ queryKey: ["bulkReceiptExtra", ids], queryFn: () => api.bulkReceiptExtra(ids), enabled: wholeReceipt, retry: false });
  const extra = extraQ.data ?? 0;
  // Пока не известно, сколько частей чека заденет действие, подтвердить нельзя (ревью 184d320).
  const checking = wholeReceipt && !extraQ.isSuccess;
  const extraNote =
    wholeReceipt && extraQ.isError ? (
      <span className="warn" role="alert" data-testid="bulk-receipt-error">
        Не удалось проверить, какие части разбитых чеков изменятся: {String(extraQ.error)}{" "}
        <button className="link" onClick={() => extraQ.refetch()}>
          Проверить ещё раз
        </button>
      </span>
    ) : checking ? (
      <span className="muted" data-testid="bulk-receipt-checking">
        Проверяю разбитые чеки…
      </span>
    ) : wholeReceipt && extra > 0 ? (
      <span className="warn" data-testid="bulk-receipt-extra">
        Разбитый чек меняется целиком: {mode === "delete" ? plural(extra, "удалится", "удалятся", "удалятся") : plural(extra, "изменится", "изменятся", "изменятся")} ещё {extra} {plural(extra, "часть", "части", "частей")} чека, которых нет в выделении.
      </span>
    ) : null;
  const act = useAction(
    (run: () => Promise<BulkResult>) => run(),
    (r) => onDone(r),
  );
  const busy = act.busy;
  const cancel = (
    <button className="btn small" autoFocus={mode === "delete"} onClick={onCancel} disabled={busy}>
      Отмена
    </button>
  );

  let body: React.ReactNode;
  switch (mode) {
    case "category":
      body = (
        <>
          <CategorySelect name="bulkCategory" categories={categories} value={value} onChange={setValue} placeholder="Новая категория" />
          <button className="btn small primary" disabled={!value || busy} aria-busy={busy} onClick={() => act.run(() => api.bulkSetCategory(ids, value))}>
            Поставить
          </button>
        </>
      );
      break;
    case "payee":
      body = (
        <>
          <input
            name="bulkPayee"
            aria-label="Получатель"
            placeholder="Получатель (пусто — убрать)"
            value={value}
            autoFocus
            onChange={(e) => setValue(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && !checking && act.run(() => api.bulkSetPayee(ids, value.trim() || null))}
          />
          <button className="btn small primary" disabled={busy || checking} aria-busy={busy} onClick={() => act.run(() => api.bulkSetPayee(ids, value.trim() || null))}>
            {value.trim() ? "Поставить" : "Убрать получателя"}
          </button>
        </>
      );
      break;
    case "account":
      body = (
        <>
          <AccountSelect name="bulkAccount" accounts={accounts} value={value} onChange={setValue} placeholder="Новый счёт" />
          <button className="btn small primary" disabled={!value || busy || checking} aria-busy={busy} onClick={() => act.run(() => api.bulkSetAccount(ids, value))}>
            Перенести
          </button>
        </>
      );
      break;
    case "tag":
      body = (
        <>
          <input
            name="bulkTag"
            aria-label="Тег"
            list="bulk-tags"
            placeholder="Тег, например «ремонт»"
            value={value}
            autoFocus
            autoComplete="off"
            onChange={(e) => setValue(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && value.trim() && act.run(() => api.bulkTag(ids, value.trim(), true))}
          />
          <datalist id="bulk-tags">
            {tags.map((t) => (
              <option key={t.id} value={t.name} />
            ))}
          </datalist>
          <button className="btn small primary" disabled={!value.trim() || busy} onClick={() => act.run(() => api.bulkTag(ids, value.trim(), true))}>
            Добавить
          </button>
          <button className="btn small" disabled={!value.trim() || busy} onClick={() => act.run(() => api.bulkTag(ids, value.trim(), false))}>
            Снять
          </button>
        </>
      );
      break;
    case "delete":
      body = (
        <>
          <span className="sel-confirm">
            Удалить {n} {word}? Отменить можно через Ctrl+Z.
          </span>
          {cancel}
          <button className="btn small danger" disabled={busy || checking} aria-busy={busy} data-testid="bulk-delete-confirm" onClick={() => act.run(() => api.bulkDelete(ids))}>
            Да, удалить
          </button>
        </>
      );
      break;
  }
  return (
    <div className="sel-form" data-testid={`bulk-${mode}`} onKeyDown={(e) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      if (!busy) onCancel();
    }}>
      {mode !== "delete" && (
        <span className="muted">
          {n} {word}:
        </span>
      )}
      {body}
      {mode !== "delete" && cancel}
      {extraNote}
      <ErrorText error={act.error} />
    </div>
  );
}
