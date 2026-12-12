import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, type ImportBatch, type ImportSuggestion, type MatchSide } from "../lib/api";
import { formatDate } from "../lib/dates";
import type { ImportSaveGuard } from "../lib/importSaveGuard";
import { useCurrencies } from "../lib/queries";
import { useUi } from "../lib/store";
import { useAction } from "../lib/useAction";
import { ErrorText, Modal } from "./Modal";
import { Money } from "./Money";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { ReviewTransfers } from "./StatementReview";
import { ImportRefundChoices } from "./ImportRefundChoices";

/** «19.10.2026, 14:05» из времени UTC в записи истории. */
function when(utc: string): string {
  const d = new Date(utc.endsWith("Z") ? utc : `${utc}Z`);
  if (Number.isNaN(d.getTime())) return utc;
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getDate())}.${p(d.getMonth() + 1)}.${d.getFullYear()}, ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** Совпадения, ждущие подтверждения: их число для кнопок и карточки «Проверьте». */
export function useSuggestions() {
  return useQuery({ queryKey: ["importSuggestions"], queryFn: api.importSuggestions });
}

/** История импорта: что и когда загружено, отмена импорта целиком. */
export function ImportHistoryDialog({ onClose, saveGuard }: { onClose: () => void; saveGuard?: ImportSaveGuard }) {
  const history = useQuery({ queryKey: ["importHistory"], queryFn: api.importHistory }).data;
  const [importId, setImportId] = useState("");
  const [transfers, setTransfers] = useState(false);
  const generation = currentBudgetGeneration();
  const suggestions = useSuggestions();
  const refunds = useQuery({ queryKey: ["importRefundChoices", generation], queryFn: api.importRefundChoices, gcTime: 0 });
  const questions = useQuery({ queryKey: ["transferQuestions", generation, {}], queryFn: () => api.unclearTransfers({}), gcTime: 0 });
  const inBatch = (q: { importId: string | null }) => !importId || q.importId === importId;
  const pending = suggestions.data?.filter(inBatch).length ?? 0;
  const unanswered = questions.data?.filter(q => inBatch(q) && q.decision === null).length ?? 0;
  const credits = refunds.data?.filter(inBatch).length ?? 0;
  const [matches, setMatches] = useState(false);
  const [resolvingRefund, setResolvingRefund] = useState(false);
  const [confirm, setConfirm] = useState<ImportBatch | null>(null);
  const undo = useAction(api.importUndo, () => { setConfirm(null); setImportId(""); });
  const showTransactions = useUi((s) => s.showTransactions);

  if (transfers) return <ReviewTransfers scope={{}} importId={importId} onClose={() => setTransfers(false)} />;
  if (matches) return <MatchesDialog importId={importId} onClose={() => setMatches(false)} />;
  return (
    <Modal title="История импорта" onClose={onClose} dismissDisabled={resolvingRefund} wide>
      <section className="sub-watch" aria-label="Вопросы по загрузке">
        <label>Вопросы по загрузке{" "}
          <select aria-label="Загрузка" disabled={resolvingRefund || undo.busy || !!confirm} value={importId} onChange={e => setImportId(e.target.value)}>
            <option value="">Все файлы</option>
            {history?.filter(b => !b.undoneAt).map(b => <option value={b.id} key={b.id}>{b.fileName} · {when(b.createdAt)}</option>)}
          </select>
        </label>
        {questions.isError || suggestions.isError || refunds.isError
          ? <span role="alert">Часть вопросов недоступна. Откройте историю повторно.</span>
          : questions.isPending || suggestions.isPending || refunds.isPending ? <span role="status">Ищем вопросы…</span>
            : <span role="status">Совпадения · {pending} · Возвраты · {credits} · Переводы · {unanswered}</span>}
        {unanswered > 0 && <button className="link" disabled={resolvingRefund || undo.busy || !!confirm}
          onClick={() => setTransfers(true)}>Уточнить переводы</button>}
      </section>
      <ImportRefundChoices key={importId} importId={importId} saveGuard={saveGuard} onBusyChange={setResolvingRefund} disabled={!!confirm || undo.busy} />
      <p className="muted">Каждая загрузка выписки или CSV — вручную или из папки. Отмена импорта удаляет добавленные им операции; ваши записи, с которыми связались строки выписки, остаются как есть.</p>
      {pending > 0 && (
        <p className="warn" data-testid="history-pending">
          Ждут подтверждения совпадений: {pending}.{" "}
          <button className="link" disabled={resolvingRefund || !!confirm || undo.busy} onClick={() => setMatches(true)}>
            Разобрать
          </button>
        </p>
      )}
      {history && history.length === 0 && <p className="muted" data-testid="history-empty">Импортов пока не было.</p>}
      {history && history.length > 0 && (
        <div className="import-table">
          <table className="table" data-testid="import-history">
            <thead>
              <tr>
                <th>Когда</th>
                <th>Файл</th>
                <th className="num">Добавлено</th>
                <th className="num">Связано</th>
                <th className="num">Повторы</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {history.filter(inHistory => !importId || inHistory.id === importId).map((b) => (
                <tr key={b.id} data-testid="history-row" className={b.undoneAt ? "dup" : undefined}>
                  <td>
                    {when(b.createdAt)}
                    <div className="hint">{b.origin === "folder" ? "из папки" : "вручную"}</div>
                  </td>
                  <td>
                    {b.fileName}
                    {b.bank && <div className="hint">выписка {b.bank}</div>}
                  </td>
                  <td className="num">{b.added}</td>
                  <td className="num">{b.linked}</td>
                  <td className="num">{b.skipped}</td>
                  <td className="history-actions">
                    {b.undoneAt ? (
                      <span className="muted">отменён {when(b.undoneAt)}</span>
                    ) : (
                      <>
                        {b.present > 0 && (
                          <button className="link" disabled={resolvingRefund} onClick={() => (showTransactions({ importId: b.id }), onClose())}>
                            Операции
                          </button>
                        )}
                        <button className="link danger" data-testid="history-undo" disabled={resolvingRefund} onClick={() => setConfirm(b)}>
                          Отменить импорт
                        </button>
                      </>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {confirm && (
        <div className="confirm-box" data-testid="history-confirm">
          <p>
            Удалить из учёта все операции этого импорта: {confirm.present}? Балансы и итоги месяца изменятся.
            {confirm.edited > 0 && ` Из них вы меняли после загрузки: ${confirm.edited} — они тоже удалятся.`} Вернуть: сразу — кнопкой «Отменить» (Ctrl+Z), позже — загрузив эту же выписку ещё раз (ничего не задвоится, но ваши правки придётся повторить).
          </p>
          <ErrorText error={undo.error} />
          <div className="actions">
            <span className="spacer" />
            <button className="btn" onClick={() => setConfirm(null)}>
              Не отменять
            </button>
            <button className="btn danger" aria-busy={undo.busy} data-testid="history-undo-yes" onClick={() => undo.run(confirm.id)}>
              Отменить импорт
            </button>
          </div>
        </div>
      )}
      <div className="actions">
        <span className="spacer" />
        <button className="btn" disabled={resolvingRefund} onClick={onClose}>
          Закрыть
        </button>
      </div>
    </Modal>
  );
}

export function StatementMatchSide({ s, label }: { s: MatchSide; label: string }) {
  const currency = useCurrencies().data?.find((c) => c.code === s.currency);
  const what = s.unpairedOwnTransfer ? "Свой перевод без второго счёта"
    : s.type === "transfer" ? `Перевод → ${s.toAccount ?? ""}` : s.parts > 0 ? `Чек из ${s.parts} частей` : (s.category ?? "");
  return (
    <div className="match-side">
      <div className="hint">{label}</div>
      <div>
        <b>
          <Money amount={s.type === "income" ? s.amount : -s.amount} symbol={currency?.symbol ?? s.currency} minorUnits={currency?.minorUnits} signed />
        </b>{" "}
        · {formatDate(s.date)} · {s.account}
      </div>
      <div>
        {what}
        {s.payee && <span className="muted"> · {s.payee}</span>}
      </div>
      {(s.note || s.tags > 0) && (
        <div className="hint">
          {s.note}
          {s.tags > 0 && ` · тегов: ${s.tags}`}
        </div>
      )}
    </div>
  );
}

/** Сомнительные совпадения: связать с записью, объединить в перевод или оставить отдельно. */
export function MatchesDialog({ onClose, importId }: { onClose: () => void; importId?: string }) {
  const suggestions = useSuggestions();
  const list = suggestions.data?.filter(s => !importId || s.importId === importId);
  const accept = useAction(api.importAccept);
  const reject = useAction(api.importReject);
  const busy = accept.busy || reject.busy;
  return (
    <Modal title="Совпадения с выпиской" onClose={onClose} dismissDisabled={busy} wide>
      <p className="muted">Сами связываются только однозначные совпадения. Здесь — строки, где вариантов несколько или это, возможно, две стороны перевода между вашими счетами.</p>
      {list && list.length === 0 && (
        <p className="ok" data-testid="matches-empty">
          Всё разобрано.
        </p>
      )}
      <div className="match-list">
        {list?.map((m: ImportSuggestion) => (
          <div className="card match" key={m.id} data-testid="match" data-kind={m.kind}>
            <div className="match-pair">
              <StatementMatchSide s={m.new} label="Строка выписки" />
              <StatementMatchSide s={m.old} label={m.kind === "same" ? "Ваша запись" : m.old.imported ? "Другая выписка" : "Ваша запись"} />
            </div>
            <p className="hint">{m.kind === "same"
              ? "Строку выписки свяжем с вашей записью. В журнале останется ваша запись и одно движение по счёту."
              : "При объединении деньги переместятся между счетами. В режиме без своих переводов сумма не войдёт в доходы и расходы."}</p>
            <div className="actions">
              <span className="muted">{m.kind === "same" ? "Это одна и та же покупка?" : "Это перевод между своими счетами?"}</span>
              <span className="spacer" />
              <button className="btn" data-testid="match-reject" disabled={busy} onClick={() => reject.run(m.id)}>
                Разные операции
              </button>
              <button className="btn primary" data-testid="match-accept" disabled={busy} onClick={() => accept.run(m.id)}>
                {m.kind === "same" ? "Связать, оставить мою запись" : "Объединить в перевод"}
              </button>
            </div>
          </div>
        ))}
      </div>
      <ErrorText error={accept.error ?? reject.error ?? (suggestions.error ? String(suggestions.error) : null)} />
      <div className="actions">
        <span className="spacer" />
        <button className="btn" onClick={onClose} disabled={busy}>
          Закрыть
        </button>
      </div>
    </Modal>
  );
}
