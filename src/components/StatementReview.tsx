import { useQuery } from "@tanstack/react-query";
import { ArrowLeftRight, ListFilter } from "lucide-react";
import { useState } from "react";
import { createPortal } from "react-dom";
import { api, type ReviewScope, type TxnFilter, type UnclearTransfer } from "../lib/api";
import { formatDate, formatDateTime } from "../lib/dates";
import { useAccounts } from "../lib/queries";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { BaseMoney } from "./Money";
import { ErrorText, Modal } from "./Modal";
import { TotalsComparisonDialog } from "./TotalsComparison";
import "./statementReview.css";

// Сравнение должно объяснять ту же выборку, которая видна на экране.
export function simpleScope(filter: TxnFilter) {
  const allowed = ["accountId", "dateFrom", "dateTo", "counted", "bankMode", "sort", "limit", "offset"];
  return !Object.entries(filter).some(([key, value]) => !allowed.includes(key)
    && value != null && (key === "comparePayee" || value !== "") && (!Array.isArray(value) || key === "paymentIds" || value.length > 0));
}

export function StatementReview({ filter, withoutTransfers, screen }: {
  filter: TxnFilter;
  withoutTransfers: boolean;
  screen: "home" | "txn";
}) {
  const [dialog, open] = useState<"comparison" | "questions" | null>(null);
  const scope = { accountId: filter.accountId, from: filter.dateFrom, to: filter.dateTo };
  const input = { ...scope, withoutTransfers, counted: screen === "home" || !!filter.counted };
  const close = () => open(null);
  if (!simpleScope(filter)) return <div className="hint statement-review-actions">
    Для сравнения итогов и уточнения переводов оставьте в фильтрах только период и счёт.
  </div>;
  return <div className="statement-review-actions">
    <button type="button" className="link" data-testid={screen + "-compare-totals"} aria-haspopup="dialog"
      onClick={() => open("comparison")}><ListFilter aria-hidden size={15} /> Почему отличаются итоги?</button>
    <button type="button" className="link" data-testid={screen + "-review-transfers"} aria-haspopup="dialog"
      onClick={() => open("questions")}><ArrowLeftRight aria-hidden size={15} /> Уточнить переводы</button>
    {dialog === "comparison" && createPortal(<TotalsComparisonDialog input={input} onClose={close} />, document.body)}
    {dialog === "questions" && createPortal(<ReviewTransfers scope={scope} onClose={close} />, document.body)}
  </div>;
}

export function nextTransfer(rows: UnclearTransfer[], id: string, reviewed: boolean) {
  const at = rows.findIndex(row => row.id === id);
  return [...rows.slice(at + 1), ...rows.slice(0, at)].find(row =>
    row.id !== id && (row.decision !== null) === reviewed);
}

function ReviewTransfers({ scope, onClose }: { scope: ReviewScope; onClose: () => void }) {
  const [generation] = useState(currentBudgetGeneration);
  const [selected, select] = useState<string>();
  const [reviewed, showReviewed] = useState(false);
  const [choice, choose] = useState<{ revision: string; own: boolean | null }>();
  const accounts = useAccounts(true);
  const query = useQuery({
    queryKey: ["transferQuestions", generation, scope],
    queryFn: () => api.unclearTransfers(scope),
    retry: false, gcTime: 0,
  });
  const rows = query.data ?? [];
  const unanswered = rows.filter(r => r.decision === null).length;
  const items = rows.filter(r => (r.decision !== null) === reviewed);
  const item = items.find(row => row.id === selected) ?? items[0];
  const selectedOwner = choice && choice.revision === item?.revision ? choice.own : undefined;
  const save = useAction(
    (row: UnclearTransfer, own: boolean | null) =>
      withBudgetWrite(generation, () => api.clarifyTransfer(row.id, row.revision, own)),
    undefined, { singleSubmit: true, networkMode: "always" },
  );
  const busy = save.busy || query.isFetching;
  function move(id?: string) {
    choose(undefined);
    save.setError(null);
    select(id);
  }
  const next = item && nextTransfer(rows, item.id, reviewed);
  const submit = () => {
    if (!item || busy || selectedOwner === undefined || selectedOwner === item.decision) return;
    void save.runAsync(item, selectedOwner).then(() => move(next?.id)).catch(() => {});
  };
  const account = (id: string) => accounts.data?.find(a => a.id === id)?.name ?? "Счёт";
  return <Modal title="Уточнить переводы" onClose={onClose} dismissDisabled={save.busy}>
    <div className="transfer-questions">
      <p className="hint">{scope.accountId ? account(scope.accountId) : "Все счета"} · {scope.from ? formatDate(scope.from) : "С начала учёта"} — {scope.to ? formatDate(scope.to) : "без ограничения"}</p>
      <div className="tabs">
        {[false, true].map(mode => <button key={String(mode)} type="button" aria-pressed={reviewed === mode}
          className={reviewed === mode ? "tab active" : "tab"} disabled={busy}
          onClick={() => { showReviewed(mode); move(); }}>
          {mode ? "Уточнены · " + (rows.length - unanswered) : "Без ответа · " + unanswered}
        </button>)}
      </div>
      {query.isPending ? <p role="status">Ищем переводы без указания владельца…</p>
        : query.isError ? <p role="alert">Не удалось загрузить переводы. <button className="link" type="button" onClick={() => void query.refetch()}>Повторить</button></p>
        : !item ? <p role="status">{reviewed ? "За этот период вы ещё не уточняли переводы." : "За этот период нет переводов, требующих уточнения."}</p>
        : <>
          <section aria-live="polite">
            <div className="hint">
              {item.sourceStamp ? formatDateTime(item.sourceStamp.replace(" ", "T")) : formatDate(item.date)}
              {" · "}{account(item.accountId)} · {items.indexOf(item) + 1} из {items.length}
            </div>
            <h3>{item.payee}</h3>
            <BaseMoney amount={item.amount} currencyCode={item.currencyCode} wholeUnits={false} signed />
            {rows.some(r => r.id !== item.id && r.accountId === item.accountId && r.date === item.date &&
              r.amount === item.amount && r.payee === item.payee && r.sourceStamp === item.sourceStamp) &&
              <p className="warn">В выписке есть ещё одна такая же строка. Если сомневаетесь, отложите ответ.</p>}
          </section>
          <fieldset disabled={busy}>
            <legend>{item.amount > 0 ? "От кого поступили деньги?" : "Кому вы перевели деньги?"}</legend>
            {[true, false, ...(reviewed ? [null] : [])].map(own =>
              <label key={String(own)}>
                <input type="radio" name="transferOwner" data-testid={own === null ? "review-reset" : own ? "review-own" : "review-person"}
                  checked={(selectedOwner === undefined ? item.decision : selectedOwner) === own}
                  onChange={() => { choose({ revision: item.revision, own }); save.setError(null); }} />
                {own === null ? "Вернуть в «Без ответа»" : item.amount > 0
                  ? own ? "С моего счёта" : "От другого человека"
                  : own ? "На свой счёт" : "Другому человеку"}
              </label>)}
          </fieldset>
          <TransferEffect item={item} own={selectedOwner === undefined ? item.decision : selectedOwner} />
          <ErrorText error={save.error} />
          {save.error && <button className="link" type="button" disabled={busy}
            onClick={() => { move(item.id); void query.refetch(); }}>Обновить список</button>}
        </>}
    </div>
    <div className="actions">
      <button className="btn" type="button" disabled={save.busy} onClick={onClose}>Закрыть</button>
      {item && !query.isError && <>
        <button className="btn" type="button" data-testid="review-later" disabled={busy}
          onClick={() => next ? move(next.id) : onClose()}>{reviewed ? "Дальше" : "Решу позже"}</button>
        <button className="btn primary" type="button" data-testid="review-save"
          disabled={busy || selectedOwner === undefined || selectedOwner === item.decision} onClick={submit}>Сохранить</button>
      </>}
    </div>
  </Modal>;
}

function TransferEffect({ item, own }: { item: UnclearTransfer; own: boolean | null }) {
  const included = own === null ? item.bankIfUnknown : own ? item.bankIfOwn : item.bankIfPerson;
  const kind = item.amount > 0 ? "доходы" : "расходы";
  return <div className="hint" aria-live="polite">
    <p>{own === null && "Пока владелец неизвестен. "}В Kazna без своих переводов сумма {own || !item.regularIfPerson ? "не войдёт" : "войдёт"} в {kind}.</p>
    <p>В режиме «Как в банке» с переводами сумма {included ? "войдёт" : "не войдёт"} в {kind}.
      {item.bankTransfer ? " Без переводов она исключена." : " Категория выписки не относится к переводам."}</p>
    <p>Остаток счёта и исходная строка не изменятся.</p>
  </div>;
}
