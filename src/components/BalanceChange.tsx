import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { ArrowUpRight } from "lucide-react";
import { api } from "../lib/api";
import { changeSelection, type AccountChange, type BalanceOrigin } from "../lib/balanceChange";
import { formatDate, today } from "../lib/dates";
import { useAccounts } from "../lib/queries";
import { useUi } from "../lib/store";
import { currentBudgetGeneration, watchBudgetGeneration } from "../lib/uiPrefs";
import { ErrorText, Modal } from "./Modal";
import { Money } from "./Money";
import "./balanceChange.css";

type Source = Pick<BalanceOrigin, "from" | "to" | "reviewMonth" | "reviewNote" | "bank" | "view">;

export function restoredBalance() {
  const { section, balanceOrigin: origin } = useUi.getState();
  return origin?.section === section && origin.generation === currentBudgetGeneration() ? origin : null;
}

export function BalanceChangeLink(props: Source) {
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration);
  const [restored] = useState(() => {
    const origin = restoredBalance();
    return origin?.reviewMonth === props.reviewMonth ? origin : null;
  });
  const [open, setOpen] = useState<Source | null>(restored);
  useEffect(() => {
    if (restored && useUi.getState().balanceOrigin === restored) useUi.setState({ balanceOrigin: null });
  }, [restored]);
  useEffect(() => { if (generation === null) setOpen(null); }, [generation]);
  return <>
    <button type="button" className="link balance-change-link" aria-haspopup="dialog"
      data-testid={props.reviewMonth ? "review-balance-change" : "home-balance-change"}
      disabled={generation === null} onClick={() => setOpen(props)}>Как изменился остаток</button>
    {open && generation !== null && createPortal(
      <ChangeDialog initial={open} restored={open === restored ? restored : null} generation={generation}
        onClose={() => setOpen(null)} />, document.body,
    )}
  </>;
}

function ChangeDialog({ initial, restored, generation, onClose }: {
  initial: Source; restored: BalanceOrigin | null; generation: number; onClose: () => void;
}) {
  const [from, setFrom] = useState(initial.from);
  const [to, setTo] = useState(initial.to);
  const [ids, setIds] = useState<string[] | null>(restored?.accountIds ?? (initial.bank?.accountId ? [initial.bank.accountId] : null));
  const [expanded, setExpanded] = useState(restored?.expanded ?? []);
  const focusKey = useRef(restored?.source);
  const content = useRef<HTMLDivElement>(null);
  const accounts = useAccounts(true);
  const invalid = !!from && !!to && from > to;
  const empty = ids?.length === 0;
  const query = useQuery({
    queryKey: ["balanceChange", generation, from, to, ids, initial.view, today()],
    queryFn: () => api.balanceChange(from, to, ids, initial.view),
    enabled: !invalid && !empty,
    retry: false,
  });
  const result = invalid || empty || query.isError ? undefined : query.data;
  const comparison = result?.comparison;
  const modeName = initial.view === "turnover" ? "Kazna · со своими переводами" :
    initial.view === "bankWithoutTransfers" ? "Как в банке · без переводов" : "Как в банке · с переводами";
  const selected = ids ?? result?.accounts.map(a => a.accountId) ?? [];
  const byId = new Map(result?.accounts.map(a => [a.accountId, a]));
  const showTransactions = useUi(s => s.showTransactions);

  useEffect(() => {
    if (!result || query.isFetching || !focusKey.current || !content.current) return;
    const target = Array.from(content.current.querySelectorAll<HTMLButtonElement>("[data-change-source]"))
      .find(node => node.dataset.changeSource === focusKey.current);
    focusKey.current = undefined;
    (target ?? content.current).focus();
  }, [result, query.isFetching]);

  const drill = (key: string, rows: string[], label: string) => {
    if (!rows.length) return null;
    const go = () => {
      const section = useUi.getState().section;
      if ((section !== "home" && section !== "budget") || generation !== currentBudgetGeneration()) return;
      // В журнале нужны исходные даты возвратов и разнесённых по месяцам покупок.
      showTransactions({ paymentIds: rows }, undefined, {
        ...initial, section, from, to, accountIds: selected, expanded, source: key, generation,
      });
    };
    return <button type="button" className="link change-drill" data-change-source={key} disabled={query.isFetching}
      onClick={go}><span>{label} ({rows.length})</span><ArrowUpRight size={14} aria-hidden="true" /></button>;
  };
  const money = (amount: number, signed = false, account?: AccountChange) =>
    !account && result?.missingRates.length ? <span title="Нет полного набора курсов">—</span> :
      <Money amount={amount} signed={signed} wholeUnits={false} minorUnits={account?.minorUnits ?? result?.minorUnits}
        currencyCode={account?.currencyCode ?? result?.baseCurrency} symbol={account?.currencySymbol ?? result?.currencySymbol} />;
  return (
    <Modal title="Как изменился остаток" wide onClose={onClose}>
      <div className="balance-change" data-testid="balance-change" ref={content} tabIndex={-1}>
        <div className="change-dates">
          <label>С даты<input type="date" name="changeFrom" value={from} onChange={e => setFrom(e.target.value)} /></label>
          <label>По дату<input type="date" name="changeTo" value={to} aria-invalid={invalid} onChange={e => setTo(e.target.value)} /></label>
          <button type="button" className="link" onClick={() => { setFrom(today().slice(0, 4) + "-01-01"); setTo(today()); }}>С начала года</button>
          <button type="button" className="link" onClick={() => { setFrom(""); setTo(""); }}>Всё время</button>
        </div>
        <div className="change-scope" role="group" aria-label="Счета для расчёта">
          {accounts.data?.map(a => <button key={a.id} type="button" data-testid="change-account"
            className={selected.includes(a.id) ? "chip-btn active" : "chip-btn"}
            aria-pressed={selected.includes(a.id)} onClick={() => setIds(changeSelection(selected, a.id))}>
            {a.name} · {a.currencyCode}{a.archived && " · архив"}
          </button>)}
          <button type="button" className="link" onClick={() => setIds(null)}>Счета из прогноза</button>
        </div>
        {ids === null && <small className="hint">По умолчанию выбраны счета из расчёта свободных денег. Здесь можно изменить выбор только для этой сверки.</small>}
        {invalid && <p className="error">Конец периода раньше начала.</p>}
        {(empty || result?.accounts.length === 0) && <p className="hint">Выберите хотя бы один счёт для сверки.</p>}
        {query.isFetching && <p role="status">Сверяем операции и остатки…</p>}
        <ErrorText error={accounts.error || query.error ? String(accounts.error ?? query.error) : null} />
        {result && result.accounts.length > 0 && <>
          <div className="hint">{formatDate(result.from)} – {formatDate(result.to)} · {result.baseCurrency} · счетов {result.accounts.length}</div>
          {result.to > today() && <p className="hint">Период включает будущие даты. В остаток входят только проведённые операции, включая проведённые будущим числом.</p>}
          {result.missingRates.length > 0 && <p role="status" className="hint warn">Нет курса для {result.missingRates.join(", ")}. Общий итог недоступен. Ниже показаны остатки в валюте каждого счёта.</p>}
          {comparison && (comparison.missingRates.length > 0 ?
            <p className="hint warn">Для сравнения с режимом «{modeName}» нужны курсы {comparison.missingRates.join(", ")}.</p> :
            <div className="change-item" data-testid="change-comparison">
              <button type="button" aria-expanded={expanded.includes("mode")}
                onClick={() => setExpanded(values => changeSelection(values, "mode"))}>
                <span>{modeName}</span>{money(comparison.net, true)}
              </button>
              <p className="hint">За этот период по выбранным счетам. Поправка до отчёта Kazna {money(comparison.toReport, true)}</p>
              {expanded.includes("mode") && <div className="change-details">
                <div><span>Доходы</span>{money(comparison.income)}</div>
                <div><span>Расходы</span>{money(comparison.expense)}</div>
                {comparison.reasons.map(r => <div key={r.reason}>
                  {drill("mode:" + r.reason, r.paymentIds, r.reason)}{money(r.amount, true)}
                </div>)}
                {!comparison.reasons.length && !result.missingRates.length && <p>Оба способа учёта дают одинаковые суммы.</p>}
              </div>}
            </div>)}
          <div className="change-totals">
            <section><span>{comparison ? "Отчёт Kazna · " : ""}Доходы минус расходы</span>
              <strong data-testid="change-net">{money(result.net, true)}</strong>
              <div>{drill("income", result.incomeIds, "Доходы") ?? "Доходы"} {money(result.income)}</div>
              <div>{drill("expense", result.expenseIds, "Расходы") ?? "Расходы"} {money(result.expense)}</div>
            </section>
            <section><span>Изменение остатка</span>
              <strong data-testid="change-actual">{money(result.change, true)}</strong>
              <div>Было {money(result.opening)}</div>
              <div>Стало {money(result.closing)}</div>
            </section>
          </div>
          {result.groups.length > 0 ? <>
            <h3>Как одно связано с другим</h3>
            <p className="hint">К разнице доходов и расходов прибавляем изменения ниже. Нажмите на строку, чтобы увидеть причину.</p>
            {result.groups.map(g => {
              const active = expanded.includes(g.key);
              return <div key={g.key} className="change-item">
                <button type="button" aria-expanded={active} data-testid="change-group"
                  onClick={() => setExpanded(values => changeSelection(values, g.key))}>
                  <span>{g.title}</span>{money(g.amount, true)}
                </button>
                {active && <div className="change-details">
                  <p>{g.hint}</p>
                  {g.parts.map(part => {
                    const account = byId.get(part.accountId);
                    return account && <div key={part.accountId}><span>{account.name}</span>{money(part.amount, true, account)}</div>;
                  })}
                  {drill(g.key, g.paymentIds, "Открыть операции")}
                </div>}
              </div>;
            })}
          </> : !result.missingRates.length && <p className="hint">Изменение остатка совпадает с разницей доходов и расходов.</p>}
          {result.bankDateIds.length > 0 && <div className="hint warn">
            Банк провёл стороны перевода в разные даты. Для остатка Kazna учитывает обе стороны в дату перевода. {drill("dates", result.bankDateIds, "Посмотреть переводы")}
          </div>}
          <h3>По счетам</h3>
          <div className="change-accounts">
            {result.accounts.map(a => <section key={a.accountId}>
              <b>{a.name} · {a.currencyCode}</b>
              <div>Было {money(a.opening, false, a)}</div>
              <div>Стало {money(a.closing, false, a)}</div>
              <div>Изменение {money(a.change, true, a)}</div>
              <div>Доходы минус расходы {money(a.net, true, a)}</div>
              {a.investment && <small className="hint">Движение денег без переоценки портфеля.</small>}
            </section>)}
          </div>
          <p className="hint">В журнале суммы и даты исходные. Исключения из аналитики и настройка «Без переводов» не меняют остатки.</p>
        </>}
        <div className="actions"><button type="button" className="btn" onClick={onClose}>Закрыть</button></div>
      </div>
    </Modal>
  );
}
