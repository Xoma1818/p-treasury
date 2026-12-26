import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { ChevronRight, History } from "lucide-react";
import { api } from "../lib/api";
import { addDays, formatDate } from "../lib/dates";
import { expectedView, type Comparison, type FreeDetail, type VisiblePlan } from "../lib/freeView";
import { currentBudgetGeneration, watchBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useSettings } from "../lib/queries";
import { BaseMoney, useTableMoney } from "./Money";
import { TxnOperationLink } from "./TxnOperationLink";
import "./freeChange.css";

export function FreeChange({ free, busy, editing }: { free: VisiblePlan; busy: boolean; editing?: boolean }) {
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration, currentBudgetGeneration);
  const visible = useSettings().data?.hide_amounts === "0";
  if (editing || !visible || generation === null || free.missingRates.length) return null;
  return <ObservedChange key={generation} free={free} busy={busy} generation={generation}/>;
}

function ObservedChange({ free, busy, generation }: { free: VisiblePlan; busy: boolean; generation: number }) {
  const root = useRef<HTMLDivElement>(null);
  const [reading, setReading] = useState<{ key: string; result: Comparison | null }>();
  const [retry, setRetry] = useState(0);
  const key = JSON.stringify(expectedView(free));
  const result = reading?.key === key ? reading.result : undefined;
  useEffect(() => {
    const button = root.current?.parentElement?.querySelector<HTMLElement>('[data-testid="home-free"]');
    if (!button || busy || result !== undefined) return;
    let active = true;
    let pending = false;
    let timer: number | undefined;
    function showing(node: HTMLElement) {
      if (!active || !document.hasFocus() || document.visibilityState !== "visible" ||
          currentBudgetGeneration() !== generation || document.querySelector('[aria-modal="true"]')) return false;
      const r = node.getBoundingClientRect();
      const center = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
      return r.width > 0 && r.height > 0 && center !== null && node.contains(center);
    }
    const check = () => {
      window.clearTimeout(timer);
      if (pending || !showing(button)) return;
      timer = window.setTimeout(() => {
        if (!showing(button)) return;
        pending = true;
        void withBudgetWrite(generation, async () => {
          if (!showing(button)) return;
          const value = await api.observeFreeMoney(expectedView(free));
          if (active) setReading({ key, result: value });
        }).catch(() => { if (active) setReading({ key, result: null }); })
          .finally(() => { pending = false; });
      }, 550);
    };
    const observer = new IntersectionObserver(check, { threshold: [0, .5, 1] });
    observer.observe(button);
    window.addEventListener("focus", check);
    window.addEventListener("focusin", check);
    window.addEventListener("scroll", check, true);
    document.addEventListener("visibilitychange", check);
    check();
    return () => {
      active = false;
      window.clearTimeout(timer);
      observer.disconnect();
      window.removeEventListener("focus", check);
      window.removeEventListener("focusin", check);
      window.removeEventListener("scroll", check, true);
      document.removeEventListener("visibilitychange", check);
    };
  }, [free, busy, key, generation, result, retry]);
  const money = (amount: number, signed = true) => <BaseMoney amount={amount} signed={signed}
    currencyCode={free.baseCurrency} wholeUnits={false}/>;
  return <div ref={root} className="free-change" data-testid="free-change">
    {result === null && <button className="link" type="button" onClick={() => { setReading(undefined); setRetry(n => n+1); }}>
      Обновить сравнение с прошлым просмотром
    </button>}
    {result && result.previousAmount == null && <span className="free-change-first">
      <History size={15} aria-hidden="true" />
      {result.reset ? "Начали новое сравнение. " : ""}При следующем просмотре покажем, что изменилось.
    </span>}
    {result && result.previousDate && result.previousAmount != null && result.delta != null &&
      <details>
        <summary><ChevronRight size={16} aria-hidden="true"/><span>С прошлого просмотра · {formatDate(result.previousDate)}</span>
          <strong>{money(result.delta)}</strong></summary>
        <div className="free-change-body">
          <div className="free-change-row"><span>Было свободно</span>{money(result.previousAmount, false)}</div>
          {result.previousUntil && result.previousUntil !== free.until &&
            <p>Срок расчёта изменился. Раньше по {formatDate(addDays(result.previousUntil, -1))}, теперь по {formatDate(addDays(free.until, -1))}.</p>}
          {result.limited && <p>Изменений много. Показываем до 100 движений. Итог учитывает все операции.</p>}
          {result.changes.length === 0 && <p>Сумма и её составляющие не изменились.</p>}
          {result.changes.map(part => part.details.length ?
            <ChangeGroup key={part.title} part={part} currency={free.baseCurrency}/>
            : <div className="free-change-row" key={part.title}><span>{part.title}</span>{money(part.amount)}</div>)}
          <div className="free-change-row free-change-total"><span>Свободно сейчас</span>{money(result.current, false)}</div>
        </div>
      </details>}
  </div>;
}

function ChangeGroup({ part, currency }: { part: Comparison["changes"][number]; currency: string }) {
  const [expanded, setExpanded] = useState(false);
  return <details onToggle={e => setExpanded(e.currentTarget.open)}>
    <summary><ChevronRight size={14} aria-hidden="true"/><span>{part.title}</span>
      <BaseMoney amount={part.amount} currencyCode={currency} wholeUnits={false} signed />
    </summary>
    {expanded && part.details.map(row =>
      <ChangeDetail key={row.name} row={row} currency={currency} />
    )}
  </details>;
}

function ChangeDetail({ row, currency }: { row: FreeDetail; currency: string }) {
  const { baseMoney } = useTableMoney();
  const show = (amount: number, currencyCode = currency) =>
    baseMoney({ amount, currencyCode, wholeUnits: false, signed: true });
  return <>
    <div className="free-change-row free-change-line">
      <span>{row.name}</span>{show(row.amount)}
    </div>
    {!!row.operations.length && <ul className="free-change-operations" aria-label={row.name}>
      {row.operations.map((op, index) => {
        const title = [op.payee, formatDate(op.date)].filter(Boolean).join(" · ");
        return <li key={op.id ?? index}>
          <div>
            {op.id
              ? <TxnOperationLink id={op.id} label={`Открыть операцию · ${title}`}>{title}</TxnOperationLink>
              : <span>{title} · Операция удалена</span>}
            {op.before != null && <div className="free-change-values">
              <span>Было {show(op.before, op.currency)}</span>
              <span>{op.after != null ? <>Стало {show(op.after, op.currency)}</> : "Уже не влияет на счёт"}</span>
            </div>}
            {op.before == null && op.after != null && op.currency !== currency &&
              <div className="free-change-values">{show(op.after, op.currency)}</div>}
          </div>
          {show(op.amount)}
        </li>;
      })}
    </ul>}
    {row.remainder != null && <div className="free-change-row free-change-line">
      <span>{row.operations.length ? "Другие изменения" : "Нет подробностей об операциях"}</span>
      {show(row.remainder)}
    </div>}
  </>;
}
