import { useQuery } from "@tanstack/react-query";
import { ArrowLeftRight, ListFilter } from "lucide-react";
import { useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { api, type ReviewScope, type TransferRule, type TxnFilter, type UnclearTransfer } from "../lib/api";
import { formatDate, formatDateTime } from "../lib/dates";
import { useAccounts } from "../lib/queries";
import { currentBudgetGeneration, watchBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useUi, type TxnJump } from "../lib/store";
import { useAction } from "../lib/useAction";
import { BaseMoney } from "./Money";
import { ErrorText, Modal } from "./Modal";
import { TotalsComparisonDialog } from "./TotalsComparison";
import { BankScreenDialog } from "./BankScreenDialog";
import "./statementReview.css";

// Сравнение должно объяснять ту же выборку, которая видна на экране.
export function simpleScope(filter: TxnFilter) {
  const allowed = ["accountId", "dateFrom", "dateTo", "counted", "bankMode", "sort", "limit", "offset"];
  return !Object.entries(filter).some(([key, value]) => !allowed.includes(key)
    && value != null && (key === "comparePayee" || key === "bankCategory" || value !== "")
    && (!Array.isArray(value) || key === "paymentIds" || value.length > 0));
}

export function StatementReview({ filter, withoutTransfers, screen, journal }: {
  filter: TxnFilter;
  journal?: TxnJump;
  withoutTransfers: boolean;
  screen: "home" | "txn";
}) {
  const [dialog, open] = useState<"comparison" | "questions" | "bank" | null>(null);
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration, currentBudgetGeneration);
  const origin = useUi(s => s.bankOrigin);
  const restored = origin?.returning && origin.generation === generation
    && origin.section === (screen === "home" ? "home" : "transactions") ? origin : null;
  const scope = { accountId: filter.accountId, from: filter.dateFrom, to: filter.dateTo };
  const input = { ...scope, withoutTransfers, counted: screen === "home" || !!filter.counted };
  const close = () => {
    if (restored && useUi.getState().bankOrigin === restored) useUi.setState({ bankOrigin: null });
    open(null);
  };
  if (!simpleScope(filter)) return <div className="hint statement-review-actions">
    Для сравнения итогов и уточнения переводов оставьте в фильтрах только период и счёт.
  </div>;
  return <div className="statement-review-actions">
    <button type="button" className="link" data-testid={screen + "-compare-totals"} aria-haspopup="dialog"
      onClick={() => open("comparison")}><ListFilter aria-hidden size={15} /> Почему отличаются итоги?</button>
    <button type="button" className="link" data-testid={screen + "-review-transfers"} aria-haspopup="dialog"
      onClick={() => open("questions")}><ArrowLeftRight aria-hidden size={15} /> Уточнить переводы</button>
    <button type="button" className="link" data-testid={screen + "-bank-screen"} aria-haspopup="dialog"
      onClick={() => open("bank")}>Сравнить с банком</button>
    {(dialog === "bank" || restored) && generation !== null && createPortal(
      <BankScreenDialog scope={scope} withoutTransfers={withoutTransfers} journal={journal}
        restored={restored} onClose={close} />, document.body)}
    {dialog === "comparison" && createPortal(<TotalsComparisonDialog input={input} onClose={close} />, document.body)}
    {dialog === "questions" && createPortal(<ReviewTransfers scope={scope} onClose={close} />, document.body)}
  </div>;
}

export function nextTransfer(rows: UnclearTransfer[], id: string, reviewed: boolean) {
  const at = rows.findIndex(row => row.id === id);
  return [...rows.slice(at + 1), ...rows.slice(0, at)].find(row =>
    row.id !== id && (row.decision !== null) === reviewed);
}

interface TransferChoice {
  revision: string;
  own: boolean | null;
  remember: boolean;
  showSimilar: boolean;
  selection: { id: string; revision: string }[];
}

export function transferDraft(item: UnclearTransfer, choice?: TransferChoice): TransferChoice {
  if (choice?.revision === item.revision) return choice;
  return { revision: item.revision, own: item.decision, remember: false, showSimilar: false, selection: [] };
}

function ownerName(income: boolean, own: boolean) {
  return income ? own ? "С моего счёта" : "От другого человека" : own ? "На свой счёт" : "Другому человеку";
}

function SimilarTransfers({ rows, draft, choose, busy }: {
  rows: UnclearTransfer[];
  draft: TransferChoice;
  choose: (value: TransferChoice) => void;
  busy: boolean;
}) {
  if (!rows.length) return <p role="status">Других переводов с такой подписью без ответа нет.</p>;
  return <fieldset disabled={busy}>
    <legend>Похожие переводы за всё время · выбрано {draft.selection.length} из {rows.length}</legend>
    <p className="hint">Тот же счёт, валюта, направление, категория и описание. Отметьте только те переводы, где подходит ваш ответ.</p>
    <div className="transfer-rule-list">
      {rows.map(row => {
        const checked = draft.selection.some(s => s.id === row.id);
        return <label key={row.id} className="transfer-rule-match">
          <input type="checkbox" checked={checked} disabled={!checked && draft.selection.length >= 100}
            onChange={() => choose({ ...draft, selection: checked ? draft.selection.filter(s => s.id !== row.id)
              : [...draft.selection, { id: row.id, revision: row.revision }] })} />
          <span>{row.sourceStamp ? formatDateTime(row.sourceStamp.replace(" ", "T")) : formatDate(row.date)}
            <span className="hint">{row.payee}</span></span>
          <BaseMoney amount={row.amount} currencyCode={row.currencyCode} wholeUnits={false} signed />
        </label>;
      })}
    </div>
    {draft.selection.length >= 100 && <p className="hint">За один раз можно выбрать до 100 похожих переводов.</p>}
  </fieldset>;
}

function TransferRules({ items, busy, account, change }: {
  items: TransferRule[];
  busy: boolean;
  account: (id: string) => string;
  change: (item: TransferRule, own: boolean | null) => void;
}) {
  const [edit, setEdit] = useState<{ revision: string; own: boolean | null }>();
  if (!items.length) return <p role="status">Правил пока нет. При уточнении перевода выберите «Запомнить».</p>;
  return <>
    <p className="hint">Правила всех счетов действуют при загрузке новых операций. Правка и отмена сохраняют уже записанные ответы.</p>
    {items.map(item => <section key={item.id}>
      <div className="hint">{account(item.accountId)} · {item.currencyCode} · {item.income ? "Поступление" : "Списание"} · {item.category || "Без категории"}</div>
      <h3>{item.payee}</h3>
      <p>{ownerName(item.income, item.own)}</p>
      <p className="hint">{item.askOnly ? "Каждый раз спрашивать" : "Применять при точном совпадении реквизитов второй стороны"}</p>
      {edit?.revision === item.revision ? <>
        <p>{edit.own === null ? "Отменить это правило?" : "Сохранить ответ «" + ownerName(item.income, edit.own) + "»?"}</p>
        <div className="transfer-rule-options">
          <button type="button" className="btn" disabled={busy} onClick={() => setEdit(undefined)}>Назад</button>
          <button type="button" className="btn primary" disabled={busy} onClick={() => change(item, edit.own)}>
            {edit.own === null ? "Да, отменить" : "Сохранить"}
          </button>
        </div>
      </> : <div className="transfer-rule-options">
        <button type="button" className="link" disabled={busy} onClick={() => setEdit({ revision: item.revision, own: !item.own })}>Изменить ответ</button>
        <button type="button" className="link" disabled={busy} onClick={() => setEdit({ revision: item.revision, own: null })}>Отменить правило</button>
      </div>}
    </section>)}
  </>;
}

export function ReviewTransfers({ scope, onClose, importId }: { importId?: string; scope: ReviewScope; onClose: () => void }) {
  const [generation] = useState(currentBudgetGeneration);
  const [selected, select] = useState<string>();
  const [tab, show] = useState<"pending" | "reviewed" | "rules">("pending");
  const reviewed = tab === "reviewed";
  const [choice, choose] = useState<TransferChoice>();
  const accounts = useAccounts(true);
  const query = useQuery({
    queryKey: ["transferQuestions", generation, scope],
    queryFn: () => api.unclearTransfers(scope),
    retry: false, gcTime: 0,
  });
  const rows = (query.data ?? []).filter(row => !importId || row.importId === importId);
  const unanswered = rows.filter(r => r.decision === null).length;
  const items = rows.filter(r => (r.decision !== null) === reviewed);
  const item = items.find(row => row.id === selected) ?? items[0];
  const draft = item && transferDraft(item, choice);
  const rules = useQuery({
    queryKey: ["transferRules", generation],
    queryFn: () => api.listTransferRules(),
    enabled: tab === "rules", retry: false, gcTime: 0,
  });
  const similar = useQuery({
    select: (data) => importId ? data.filter(row => row.importId === importId) : data,
    queryKey: ["similarTransfers", generation, item?.id, item?.revision],
    queryFn: () => api.similarTransfers(item.id, item.revision),
    enabled: !!draft?.showSimilar && tab !== "rules", retry: false, gcTime: 0,
  });
  const save = useAction(
    (write: () => Promise<void>) => withBudgetWrite(generation, write),
    undefined, { singleSubmit: true, networkMode: "always" },
  );
  const busy = save.busy || query.isFetching || rules.isFetching || similar.isFetching;
  function move(id?: string) {
    choose(undefined);
    save.setError(null);
    select(id);
  }
  const next = item && nextTransfer(rows, item.id, reviewed);
  const stale = draft?.showSimilar && (similar.isError || draft.selection.some(s =>
    !similar.data?.some(row => s.id === row.id && s.revision === row.revision)));
  const changed = draft && (draft.own !== item.decision || draft.selection.length > 0
    || (draft.remember && draft.own !== item.rule?.own));
  const submit = () => {
    if (!item || busy || stale || !draft || !changed) return;
    const { own, remember, selection } = draft;
    void save.runAsync(() => own === null || (!remember && !selection.length)
      ? api.clarifyTransfer(item.id, item.revision, own)
      : api.saveTransferChoice({ id: item.id, revision: item.revision, own, remember, selection })
    ).then(() => move(next?.id)).catch(() => {});
  };
  const account = (id: string) => accounts.data?.find(a => a.id === id)?.name ?? "Счёт";
  return <Modal title="Уточнить переводы" onClose={onClose} dismissDisabled={save.busy}>
    <div className="transfer-questions">
      {importId && <p className="hint">{tab === "rules" ? "Правила действуют во всём бюджете." : "Показаны только переводы выбранной загрузки."}</p>}
      {!importId && tab !== "rules" && <p className="hint">{scope.accountId ? account(scope.accountId) : "Все счета"} · {scope.from ? formatDate(scope.from) : "С начала учёта"} — {scope.to ? formatDate(scope.to) : "без ограничения"}</p>}
      <div className="tabs">
        {(["pending", "reviewed", "rules"] as const).map(mode => <button key={mode} type="button" aria-pressed={tab === mode}
          className={tab === mode ? "tab active" : "tab"} disabled={busy}
          onClick={() => { show(mode); move(); }}>
          {mode === "rules" ? "Правила" : mode === "reviewed" ? "Уточнены · " + (rows.length - unanswered) : "Без ответа · " + unanswered}
        </button>)}
      </div>
      {tab === "rules" ? rules.isPending ? <p role="status">Загружаем правила…</p>
        : rules.isError ? <p role="alert">Не удалось загрузить правила. <button className="link" type="button" onClick={() => void rules.refetch()}>Повторить</button></p>
        : <TransferRules items={rules.data} account={account} busy={busy} change={(rule, own) =>
          save.run(() => api.changeTransferRule(rule.id, rule.revision, own))} />
        : query.isPending ? <p role="status">Ищем переводы без указания владельца…</p>
        : query.isError ? <p role="alert">Не удалось загрузить переводы. <button className="link" type="button" onClick={() => void query.refetch()}>Повторить</button></p>
        : !item || !draft ? <p role="status">{reviewed ? "За этот период вы ещё не уточняли переводы." : "За этот период нет переводов, требующих уточнения."}</p>
        : <>
          <section aria-live="polite">
            <div className="hint">
              {item.sourceStamp ? formatDateTime(item.sourceStamp.replace(" ", "T")) : formatDate(item.date)}
              {" · "}{account(item.accountId)} · {item.category || "Без категории"} · {items.indexOf(item) + 1} из {items.length}
            </div>
            <h3>{item.payee}</h3>
            <BaseMoney amount={item.amount} currencyCode={item.currencyCode} wholeUnits={false} signed />
            {item.decisionSource === "rule" && <p className="hint">Ответ при загрузке дан по правилу.</p>}
            {item.rule && <p className="hint">Сохранённый ответ для этой подписи — «{ownerName(item.amount > 0, item.rule.own)}».
              {item.askOnly && " Подписи и категории недостаточно для автоответа. Подтвердите выбор для этой операции."}</p>}
            {rows.some(r => r.id !== item.id && r.accountId === item.accountId && r.date === item.date &&
              r.amount === item.amount && r.payee === item.payee && r.sourceStamp === item.sourceStamp) &&
              <p className="warn">В выписке есть ещё одна такая же строка. Если сомневаетесь, отложите ответ.</p>}
          </section>
          <fieldset disabled={busy}>
            <legend>{item.amount > 0 ? "От кого поступили деньги?" : "Кому вы перевели деньги?"}</legend>
            {[true, false, ...(reviewed ? [null] : [])].map(own =>
              <label key={String(own)}>
                <input type="radio" name="transferOwner" data-testid={own === null ? "review-reset" : own ? "review-own" : "review-person"}
                  checked={draft.own === own}
                  onChange={() => { choose({ ...transferDraft(item), own }); save.setError(null); }} />
                {own === null ? "Вернуть в «Без ответа»" : ownerName(item.amount > 0, own)}
              </label>)}
          </fieldset>
          <TransferEffect item={item} own={draft.own} />
          {draft.own !== null && (item.canRemember ? <>
            <fieldset disabled={busy}>
              <legend>Применить ответ</legend>
              <div className="transfer-rule-options">
                {[false, true].map(remember => <label key={String(remember)}>
                  <input type="radio" name="rememberOwner" checked={remember === draft.remember}
                    data-testid={remember ? "review-remember" : "review-once"}
                    onChange={() => choose({ ...draft, remember })} />
                  {remember ? "Запомнить" : "Только сейчас"}
                </label>)}
              </div>
              <p className="hint">{draft.remember
                ? item.askOnly ? "Сохраним подсказку. Владелец второй стороны требует подтверждения для каждой операции."
                  : "Применим к новым операциям, когда точно совпадут счёт, валюта, направление, категория и описание с реквизитами второй стороны. Если в журнале уже есть похожая запись, спросим вас."
                : "Сохранённые правила останутся прежними."}</p>
              {draft.remember && item.rule && draft.own !== item.rule.own &&
                <p className="warn">Новый ответ заменит прежнее правило. Уже уточнённые переводы сохранят свои ответы.</p>}
              <button type="button" className="link" aria-expanded={draft.showSimilar} data-testid="review-similar"
                onClick={() => choose({ ...draft, showSimilar: !draft.showSimilar, selection: [] })}>
                {draft.showSimilar ? "Закрыть список и снять выбор" : "Посмотреть похожие"}
              </button>
            </fieldset>
            {draft.showSimilar && (similar.isPending ? <p role="status">Ищем похожие переводы…</p>
              : stale ? <p role="alert">Не удалось подтвердить список похожих переводов. Обновите список и проверьте выбор.</p>
              : <SimilarTransfers rows={similar.data ?? []} draft={draft} choose={choose} busy={busy} />)}
          </> : <p className="hint">Исходное описание не сохранилось. Ответ действует для этой операции.</p>)}
        </>}
      <ErrorText error={save.error} />
      {(save.error || stale) && <button className="link" type="button" disabled={busy}
        onClick={() => { move(item?.id); void (tab === "rules" ? rules : query).refetch(); }}>Обновить список</button>}
    </div>
    <div className="actions">
      <button className="btn" type="button" disabled={save.busy} onClick={onClose}>Закрыть</button>
      {tab !== "rules" && item && !query.isError && <>
        <button className="btn" type="button" data-testid="review-later" disabled={busy}
          onClick={() => next ? move(next.id) : onClose()}>{reviewed ? "Дальше" : "Решу позже"}</button>
        <button className="btn primary" type="button" data-testid="review-save"
          disabled={busy || stale || !changed} onClick={submit}>Сохранить{draft?.selection.length ? " · " + (draft.selection.length + 1) : ""}</button>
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
