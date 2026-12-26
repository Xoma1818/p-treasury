import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, TXN_TYPES, type Account, type ImportRow, type StatementInput, type StatementRow } from "../lib/api";
import { formatDate, today } from "../lib/dates";
import { useFine } from "../lib/fine";
import { ImportSaveGuard } from "../lib/importSaveGuard";
import { formatMoney, HIDDEN_AMOUNT, parseAmount } from "../lib/money";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { AmountInput, Field } from "./Fields";
import { FormAmountsToggle, useFormAmounts } from "./FormAmounts";
import { ErrorText, Modal } from "./Modal";
import { TxnOperationLink } from "./TxnOperationLink";
import "./statementReconciliation.css";

type Source = { account: Account; date: string };
type Draft = Source & { text: string; fullHistory?: boolean; openingRevision?: string; saved?: boolean };
type Quote = StatementInput["rows"][number];

export function statementDates(rows: Pick<ImportRow, "accountId" | "date" | "error">[]) {
  // У повторной выписки нет новой записи импорта. Берём только источник
  // каждой строки, без автоматически добавленной стороны округления.
  const dates = new Map<string, string>();
  for (const { accountId, date, error } of rows) {
    if (!accountId || error) continue;
    if (!dates.has(accountId) || date > dates.get(accountId)!) dates.set(accountId, date);
  }
  return Array.from(dates, ([accountId, date]) => ({ accountId, date }));
}

function validDate(date: string) {
  return /^\d{4}-\d{2}-\d{2}$/.test(date) && date <= today();
}

function request({ account, date, text }: Draft): Quote {
  return { accountId: account.id, date, actualBalance: parseAmount(text, account.minorUnits) };
}

function safeRow(row: StatementRow) {
  return [row.balance, row.difference, row.openingBalance, row.suggestedOpening, row.credited, row.debited, row.transfersIn,
    row.transfersOut, row.refunds, row.roundings, row.adjustments].every(n => n === null || Number.isSafeInteger(n));
}

/** Подтверждение относится к конкретной дате, введённой сумме и версии операций. */
export function statementApproval(draft: Draft, row?: StatementRow): Quote | null {
  const input = request(draft);
  if (!row || draft.saved || !safeRow(row) || !validDate(input.date) || input.actualBalance === null ||
    row.accountId !== input.accountId || row.date !== input.date || row.actualBalance !== input.actualBalance) return null;
  if (row.difference === 0) return { ...input, action: "confirm", revision: row.revision };
  if (row.difference !== null && row.suggestedOpening !== null && draft.fullHistory && row.revision === draft.openingRevision) {
    return { ...input, action: "setOpening", fullHistory: true, revision: row.revision };
  }
  return null;
}

export function StatementReconciliation({ sources, importId, fromStatement, skippedErrors, saveGuard, onClose }: {
  sources: Source[];
  importId: string | null;
  fromStatement?: boolean;
  skippedErrors?: number;
  saveGuard?: ImportSaveGuard;
  onClose: () => void;
}) {
  const [generation] = useState(currentBudgetGeneration);
  const [guard] = useState(() => saveGuard ?? new ImportSaveGuard());
  const privacy = useFormAmounts("statement");
  const [drafts, setDrafts] = useState<Draft[]>(() => sources.map(({ account, date }) => ({
    account, date: validDate(date) ? date : today(), text: "",
  })));
  const [settled, setSettled] = useState(drafts);
  useEffect(() => {
    if (drafts === settled) return;
    const timer = window.setTimeout(() => setSettled(drafts), 180);
    return () => window.clearTimeout(timer);
  }, [drafts, settled]);

  const input = useMemo(() => ({
    importId, rows: settled.filter(d => !d.saved && validDate(d.date)).map(request),
  }), [importId, settled]);
  const preview = useQuery({
    queryKey: ["statementPreview", generation, input],
    queryFn: () => api.statementPreview(input),
    enabled: !!input.rows.length, retry: false, gcTime: 0, placeholderData: keepPreviousData,
  });
  const save = useAction((data: StatementInput) => withBudgetWrite(generation, () => api.completeStatement(data)),
    undefined, { singleSubmit: true, networkMode: "always" });
  const calculating = preview.isFetching || drafts.some((draft, index) => {
    const previous = settled[index];
    return draft.date !== previous.date || draft.text !== previous.text || draft.saved !== previous.saved;
  });
  const quotes = new Map(preview.data?.map(row => [row.accountId, row]));
  const approved = drafts.flatMap(d => {
    const row = statementApproval(d, quotes.get(d.account.id));
    return row ? [row] : [];
  });
  const saved = drafts.filter(d => d.saved).length;
  const changes = approved.filter(d => d.action === "setOpening").length;
  const error = save.error ?? (preview.error && String(preview.error));
  const status = useRef<HTMLSpanElement>(null);
  const problem = useRef<HTMLDivElement>(null);
  useEffect(() => { if (saved > 0) status.current?.focus(); }, [saved]);
  useEffect(() => { if (error) problem.current?.focus(); }, [error]);
  const blocked = calculating || !!error || save.busy || privacy.concealed || !approved.length;
  const update = (index: number, patch: Partial<Draft>) => {
    if (guard.busy) return;
    save.setError(null);
    setDrafts(prev => prev.map((d, i) => i === index ? { ...d, openingRevision: undefined, ...patch } : d));
  };
  const submit = () => {
    if (blocked) return;
    void guard.run(async () => {
      try {
        await save.runAsync({ importId, rows: approved });
        const completed = new Set(approved.map(d => d.accountId));
        setDrafts(prev => prev.map(d => completed.has(d.account.id) ? { ...d, saved: true } : d));
      } catch {
        // Суммы оставляем в форме, но новое предложение нужно принять заново.
        setDrafts(prev => prev.map(d => ({ ...d, openingRevision: undefined })));
      }
    });
  };

  return <Modal title="Сверить счета" wide onClose={onClose} dismissDisabled={save.busy}
    guardUnsaved={drafts.some(d => !d.saved && d.text.trim())}>
    <div className="statement-check">
      <p>Укажите остаток на конец дня для каждого счёта. Пустое поле можно пропустить. Если денег нет, введите 0.</p>
      {fromStatement && <p className="hint">Проверьте даты. Для каждого счёта выбрана дата последней операции в выписке.</p>}
      {!!skippedErrors && <p className="warn">Строки с ошибками не вошли в расчёт · {skippedErrors}.</p>}
      <FormAmountsToggle privacy={privacy} />
      {drafts.map((d, i) => {
        const row = quotes.get(d.account.id);
        const current = row?.date === d.date ? row : undefined;
        return <StatementAccount key={d.account.id} draft={d} row={current} concealed={privacy.concealed}
          update={patch => update(i, patch)} busy={save.busy} />;
      })}
      {error && <div tabIndex={-1} ref={problem}>
        <ErrorText error={privacy.concealed ? "Не удалось сверить счета." : error} />
        <button className="link" disabled={save.busy || calculating} onClick={() => {
          save.setError(null);
          void preview.refetch();
        }}>Обновить расчёт</button>
      </div>}
    </div>
    <div className="actions statement-check-actions">
      <span role="status" tabIndex={-1} ref={status}>{save.busy ? "Сохраняем…" : calculating ? "Считаем остатки…" :
        saved > 0 ? `Сверено счетов · ${saved} из ${drafts.length}` : "Без автоматических исправлений"}</span>
      <span className="spacer" />
      <button type="button" className="btn" disabled={save.busy} onClick={onClose}>
        {saved === drafts.length ? "Готово" : "Закрыть"}
      </button>
      {saved < drafts.length && <button type="button" className="btn primary" data-testid="statement-complete"
        disabled={blocked} onClick={submit} aria-busy={save.busy}>
        {changes ? "Применить и сверить" : "Сохранить сверку"}{approved.length > 0 && ` · ${approved.length}`}
      </button>}
    </div>
  </Modal>;
}

function StatementAccount({ draft, row, update, concealed, busy }: {
  draft: Draft;
  row?: StatementRow;
  update: (patch: Partial<Draft>) => void;
  concealed: boolean;
  busy: boolean;
}) {
  const { account, date, text, saved } = draft;
  const [showRows, setShowRows] = useState(false);
  const label = useFine().code ? account.currencyCode : account.currencySymbol;
  // Даже при выключенных копейках различие в одну копейку должно быть понятно.
  const money = (amount: number, signed = false) => concealed ? HIDDEN_AMOUNT :
    (signed && amount > 0 ? "+" : "") + formatMoney(amount, label, account.minorUnits, false);
  const quote = row && safeRow(row) ? row : null;
  const valid = validDate(date);
  const { actualBalance } = request(draft);
  const invalid = !!text.trim() && actualBalance === null;
  const diff = quote?.actualBalance === actualBalance ? quote.difference : null;
  const mismatch = diff !== null && diff !== 0;
  return <fieldset className="statement-account" disabled={busy || saved} data-testid="statement-account">
    <legend>{account.name} · {account.currencyCode}</legend>
    {saved && actualBalance !== null ? <p className="ok">Сверено на {formatDate(date)} · {money(actualBalance)}</p> : <>
      {account.type === "credit" && <p className="hint">Укажите остаток без кредитного лимита.</p>}
      {account.type === "investment" && <p className="hint">Сверяем движение денег без переоценки портфеля.</p>}
      <div className="statement-inputs">
        <Field label="На конец дня">{id => <input id={id} type="date" name="statementDate" value={date}
          max={today()} onChange={e => update({ date: e.target.value, fullHistory: false })} />}</Field>
        <Field label="Остаток в банке">{id => <AmountInput id={id} name="statementBalance" value={text}
          allowNegative minorUnits={account.minorUnits} concealed={concealed} onChange={value => update({ text: value })} />}</Field>
        <div><span className="hint">В Kazna</span><strong>{quote ? money(quote.balance) : "—"}</strong></div>
        <div aria-live="polite"><span className="hint">Банк минус Kazna</span>
          {invalid ? <strong className="warn">Проверьте сумму</strong> :
            diff === null ? <strong>{text.trim() ? "—" : "Нужен остаток"}</strong> :
            mismatch ? <strong className="warn">{money(diff, true)}</strong> : <strong className="ok">Совпадает</strong>}
        </div>
      </div>
      {!valid && <p role="alert" className="warn">Укажите сегодняшнюю или прошлую дату.</p>}
      {row && !quote && <p role="alert" className="warn">Сумма выходит за допустимые пределы.</p>}
      {quote && <>
        {date < quote.openingDate && <p className="warn">Дата раньше начала учёта. Включён начальный остаток на {formatDate(quote.openingDate)}.</p>}
        {mismatch && quote.reason && <p className="hint">{quote.reason}</p>}
        {mismatch && quote.suggestedOpening !== null && <div className="statement-opening">
          <label className="check"><input type="checkbox" checked={!!draft.fullHistory} disabled={concealed}
            onChange={e => update({ fullHistory: e.target.checked })} />
            В выписке есть все операции с {formatDate(quote.openingDate)} по {formatDate(date)}
          </label>
          {draft.fullHistory && <label className="check">
            <input type="checkbox" checked={draft.openingRevision === quote.revision} disabled={concealed}
              onChange={e => update({ openingRevision: e.target.checked ? quote.revision : undefined })} />
            Изменить начальный остаток с {money(quote.openingBalance)} на {money(quote.suggestedOpening)}
          </label>}
        </div>}
        <details className="statement-math">
          <summary>{mismatch ? "Разобрать расхождение" : "Как рассчитан остаток"}</summary>
          <dl>
            <div><dt>Начальный остаток</dt><dd>{money(quote.openingBalance)}</dd></div>
            <div><dt>Зачисления</dt><dd>{money(quote.credited, true)}</dd></div>
            <div><dt>Списания</dt><dd>{money(-quote.debited, true)}</dd></div>
            <div><dt>Переводы на счёт</dt><dd>{money(quote.transfersIn, true)}</dd></div>
            <div><dt>Переводы со счёта</dt><dd>{money(-quote.transfersOut, true)}</dd></div>
            {!!quote.roundings && <div className="hint"><dt>из них округления</dt><dd>{money(quote.roundings)}</dd></div>}
            <div><dt>Возвраты</dt><dd>{money(quote.refunds, true)}</dd></div>
            {!!quote.adjustments && <div><dt>Корректировки</dt><dd>{money(quote.adjustments, true)}</dd></div>}
          </dl>
          <p className="hint">В остаток входят все проведённые операции, включая переводы и исключённые из аналитики суммы.</p>
          {quote.afterDate > 0 && <p className="hint">После выбранной даты осталось операций · {quote.afterDate}. В расчёт они не входят.</p>}
          {mismatch && <p>Проверьте дату, начальный остаток и пропущенные операции.</p>}
          <button type="button" className="link" aria-expanded={showRows} onClick={() => setShowRows(!showRows)}>
            {showRows ? "Скрыть операции" : "Посмотреть операции"}
          </button>
          {showRows && <StatementOperations key={date} account={account} date={date} money={money} />}
        </details>
      </>}
    </>}
  </fieldset>;
}

function StatementOperations({ account, date, money }: { account: Account; date: string; money: (n: number, signed: boolean) => string }) {
  // На границе страницы ядро возвращает чек со всеми частями.
  const [pages, setPages] = useState([0]);
  const offset = pages[pages.length - 1];
  const filter = { accountId: account.id, dateTo: date, offset, limit: 10 };
  const rows = useQuery({
    queryKey: ["statementOperations", currentBudgetGeneration(), filter], queryFn: () => api.listTransactions(filter), gcTime: 0,
    retry: false,
  });
  if (rows.isError) return <p role="alert">Не удалось загрузить операции. <button className="link"
    type="button" onClick={() => void rows.refetch()}>Повторить</button></p>;
  if (!rows.data) return <p role="status">Загружаем операции…</p>;
  const { items, total } = rows.data;
  if (!total) return <p className="hint">До этой даты операций нет.</p>;
  return <div className="statement-movements">
    {items.map(item => {
      const amount = item.toAccountId === account.id ? item.toAmount :
        item.type === "expense" || item.type === "transfer" ? -item.amount : item.amount;
      return <div key={item.id}>
        <span>{formatDate(item.date)}</span>
          <TxnOperationLink id={item.id}>{item.payee || item.categoryName || TXN_TYPES[item.type]}</TxnOperationLink>
          {item.refundOf && <TxnOperationLink id={item.refundOf}>К покупке</TxnOperationLink>}
        <strong>{amount !== null && Number.isSafeInteger(amount) ? money(amount, true) : "—"}</strong>
      </div>;
    })}
    {total > items.length && <div>
      <button className="link" type="button" disabled={!offset} onClick={() => setPages(pages.slice(0, -1))}>Назад</button>
      <span>{offset + 1}–{offset + items.length} из {total}</span>
      <button className="link" type="button" disabled={offset + items.length >= total}
        onClick={() => setPages([...pages, offset + items.length])}>Далее</button>
    </div>}
  </div>;
}
