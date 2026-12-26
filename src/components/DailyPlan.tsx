import { useEffect, useId, useState } from "react";
import { createPortal } from "react-dom";
import { addDays, formatDate } from "../lib/dates";
import { freePeriod, type DailyRow, type PurchasePreview } from "../lib/purchase";
import { useSettings } from "../lib/queries";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { useUi } from "../lib/store";
import { Hint } from "./Hint";
import { Modal } from "./Modal";
import { BaseMoney } from "./Money";
import { TxnOperationLink } from "./TxnOperationLink";
import "./DailyPlan.css";

const labels = {
  amount: "Дневной ориентир",
  spent: "Потрачено сегодня",
  remaining: "Осталось на сегодня",
};
type View = keyof typeof labels;
const reasons = {
  account: "Счёт вне прогноза",
  transfer: "Перевод между своими счетами",
  debt: "Основной долг не входит в расходы",
  category: "Категория исключена из расходов",
  purchase: "Возврат по исключённой покупке",
  excluded: "Операция исключена из аналитики",
};

function DayRows({ rows, currency, open, focusId }: {
  focusId?: string;
  rows: DailyRow[]; currency: string; open: (id: string) => void;
}) {
  const [limit, setLimit] = useState(() => Math.max(40, rows.findIndex(row => row.id === focusId) + 1));
  return <>
    <ul className="daily-rows">
      {rows.slice(0, limit).map(row => {
        const kind = row.reason === "transfer" || row.reason === "debt" ? "Перевод" : row.refund ? "Возврат" : "Расход";
        const original = <BaseMoney amount={row.amount} currencyCode={row.currency} wholeUnits={false} />;
        return <li key={row.id} data-testid="daily-row" data-txn-id={row.id}>
          <div>
            <b>{row.title || kind}</b>
            <div className="hint">{row.title && kind + " · "}{row.account}{row.split && " · Часть чека"}</div>
            {row.reason && <span className="hint">{reasons[row.reason]}</span>}
          </div>
          <div className="daily-value">
            {row.counted === null ? original : <>
              <BaseMoney amount={row.counted} currencyCode={currency} wholeUnits={false} />
              {row.currency !== currency && <div className="hint">{original}</div>}
            </>}
            <div className="daily-row-actions">
              <button type="button" className="link" onClick={() => open(row.id)}
                aria-label={`Открыть в журнале · ${kind} · ${row.title} · ${row.account}`}>В журнал</button>
              <TxnOperationLink id={row.id} label={`Открыть операцию · ${kind} · ${row.title} · ${row.account}`}>
                Открыть
              </TxnOperationLink>
            </div>
          </div>
        </li>;
      })}
    </ul>
    {rows.length > limit && <button type="button" className="btn small" onClick={() => setLimit(n => n + 40)}>Показать ещё</button>}
  </>;
}

/** Все суммы и состав строк получены в одном снимке расчёта Главной. */
export function DailyDetails({ plan, view, open, focusId }: {
  focusId?: string;
  plan: PurchasePreview; view: View; open: (id: string) => void;
}) {
  const daily = plan.dailyPlan;
  if (!daily) return null;
  const { baseCurrency: currency, today } = plan.before;
  const money = (amount: number) => <BaseMoney amount={amount} currencyCode={currency} wholeUnits={false} />;
  const included = daily.rows.filter(row => row.counted !== null);
  const excluded = daily.rows.filter(row => row.counted === null);
  const dates = daily.freeByDay.map((_, i) => addDays(today, i));
  const index = dates.indexOf(daily.limitingDate);
  const spend = <>
    <p className="hint">Берём списания за {formatDate(today)} целиком, даже если покупка распределена по месяцам.
      Возвраты вычитаем в день зачисления. Если их больше, чем покупок, показываем ноль.</p>
    {included.length ? <DayRows focusId={focusId} rows={included} open={open} currency={currency} />
      : <p>Сегодня нет учтённых покупок и возвратов.</p>}
    {excluded.length > 0 && <details open={excluded.some(row => row.id === focusId) || undefined}>
      <summary>Не вошли в траты · {excluded.length}</summary>
      <DayRows focusId={focusId} rows={excluded} open={open} currency={currency} />
    </details>}
  </>;
  return <div className="daily-details" data-testid="daily-details" data-txn-focus tabIndex={-1}>
    {view === "spent" ? <>
      <div className="daily-pair"><b>Покупки за вычетом возвратов</b><strong>{money(daily.spent)}</strong></div>
      {spend}
    </> : <>
      {view === "remaining" && <>
        <dl>
          <div className="daily-pair"><dt>{labels.amount}</dt><dd>{money(daily.amount)}</dd></div>
          <div className="daily-pair"><dt>{labels.spent}</dt><dd>{money(daily.spent)}</dd></div>
          <div className="daily-pair"><dt>{labels.remaining}</dt><dd><strong>{money(daily.remaining)}</strong></dd></div>
        </dl>
        <p className="hint">Вычитаем траты за сегодня из дневного ориентира.
          {daily.spent > daily.amount && " Ориентир превышен, поэтому на сегодня осталось ноль. Нехватку на счёте проверяем отдельно."}</p>
        <details open={focusId ? true : undefined}><summary>Покупки и возвраты</summary>{spend}</details>
      </>}
      <p>План {freePeriod(plan)}. Оставляем деньги на платежи и резервы. Для каждой даты делим доступную сумму
        на число дней с сегодняшнего включительно. Самый низкий ориентир приходится на {formatDate(daily.limitingDate)}.</p>
      <dl>
        <div className="daily-pair"><dt>{index === 0 ? "До поступлений сегодня" : "Свободно к этой дате"}</dt>
          <dd>{money(index === 0 ? daily.beforeInflows : daily.freeByDay[index])}</dd></div>
        <div className="daily-pair"><dt>Возвращаем в расчёт траты за сегодня</dt><dd>{money(daily.spent)}</dd></div>
        <div className="daily-pair"><dt>Дней до этой даты включительно</dt><dd>{index + 1}</dd></div>
        <div className="daily-pair"><dt>{labels.amount}</dt><dd><strong>{money(daily.amount)}</strong></dd></div>
      </dl>
      <p className="hint">Учитываем уже потраченное один раз, чтобы получить ориентир на весь день.
        Округляем вниз, минимум — ноль. Ожидаемые сегодня деньги станут доступны после зачисления.</p>
      <details>
        <summary>Свободно на конец каждого дня</summary>
        <p className="hint">После запланированных движений и резервов, если больше ничего не покупать.</p>
        <dl>{dates.map((date, i) => <div key={date} className="daily-pair">
          <dt>{formatDate(date)}</dt><dd>{money(daily.freeByDay[i])}</dd>
        </div>)}</dl>
      </details>
    </>}
  </div>;
}

export function DailyPlan({ plan }: { plan: PurchasePreview }) {
  const daily = plan.dailyPlan;
  const settings = useSettings().data;
  const visible = !!settings && settings.hide_amounts !== "1" && !!daily;
  const prefix = useId();
  const [origin, clearOrigin] = useState(() => {
    const { dailyOrigin, section } = useUi.getState();
    return section === "home" && dailyOrigin?.generation === currentBudgetGeneration() &&
      dailyOrigin.day === plan.before.today ? dailyOrigin : null;
  });
  const [view, setView] = useState<View | null>(origin?.view ?? null);
  const close = () => { setView(null); clearOrigin(null); };
  useEffect(() => {
    if (!origin) return;
    if (useUi.getState().dailyOrigin === origin) useUi.setState({ dailyOrigin: null });
    const frame = requestAnimationFrame(() => {
      const row = document.querySelector<HTMLElement>(`.daily-rows [data-txn-id="${CSS.escape(origin.id)}"] button`);
      row?.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [origin]);
  useEffect(() => { if (settings?.hide_amounts === "1") close(); }, [settings?.hide_amounts]);
  const open = (id: string) => {
    const generation = currentBudgetGeneration();
    if (generation === null || !view) return;
    close();
    useUi.getState().openDailyOperation({ id, view, generation, day: plan.before.today });
  };
  if (!daily) return <p className="daily-plan incomplete" data-testid="home-daily-plan">
    Дневной ориентир пока недоступен. Проверьте курсы, счета и привязку платежей.
  </p>;
  return <>
    <dl className="daily-plan" data-testid="home-daily-plan">
      {(["amount", "spent", "remaining"] as const).map(key => (
        <div key={key}>
          <dt><span id={prefix + key}>{labels[key]}</span>{key === "amount" && <Hint of="home.daily" />}</dt>
          <dd><button type="button" className="daily-open" data-testid={"daily-" + key} disabled={!visible}
            aria-haspopup="dialog" id={prefix + key + "-value"} aria-labelledby={prefix + key + " " + prefix + key + "-value"} onClick={() => setView(key)}>
            <BaseMoney amount={daily[key]} currencyCode={plan.before.baseCurrency} wholeUnits={false} animate />
          </button></dd>
        </div>
      ))}
    </dl>
    {view && visible && createPortal(<Modal title={labels[view]} onClose={close} focusClose>
      <DailyDetails view={view} plan={plan} open={open} focusId={origin?.id} />
      <div className="actions"><button type="button" className="btn" onClick={close}>Закрыть</button></div>
    </Modal>, document.body)}
  </>;
}
