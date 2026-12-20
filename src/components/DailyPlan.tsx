import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { addDays, formatDate } from "../lib/dates";
import { freePeriod, type DailyRow, type PurchasePreview } from "../lib/purchase";
import { useSettings } from "../lib/queries";
import { useUi } from "../lib/store";
import { Hint } from "./Hint";
import { Modal } from "./Modal";
import { BaseMoney } from "./Money";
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

function DayRows({ rows, currency, open }: {
  rows: DailyRow[]; currency: string; open: (id: string) => void;
}) {
  const [limit, setLimit] = useState(40);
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
            <button type="button" className="link" onClick={() => open(row.id)}
              aria-label={`Открыть в журнале · ${kind} · ${row.title} · ${row.account}`}>В журнал</button>
          </div>
        </li>;
      })}
    </ul>
    {rows.length > limit && <button type="button" className="btn small" onClick={() => setLimit(n => n + 40)}>Показать ещё</button>}
  </>;
}

/** Все суммы и состав строк получены в одном снимке расчёта Главной. */
export function DailyDetails({ plan, view, open }: {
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
    {included.length ? <DayRows rows={included} open={open} currency={currency} />
      : <p>Сегодня нет учтённых покупок и возвратов.</p>}
    {excluded.length > 0 && <details>
      <summary>Не вошли в траты · {excluded.length}</summary>
      <DayRows rows={excluded} open={open} currency={currency} />
    </details>}
  </>;
  return <div className="daily-details" data-testid="daily-details">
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
        <details><summary>Покупки и возвраты</summary>{spend}</details>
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
  const [view, setView] = useState<View | null>(null);
  const showTransactions = useUi(s => s.showTransactions);
  useEffect(() => { if (!visible) setView(null); }, [visible]);
  const close = () => setView(null);
  if (!daily) return <p className="daily-plan incomplete" data-testid="home-daily-plan">
    Дневной ориентир пока недоступен. Проверьте курсы, счета и привязку платежей.
  </p>;
  return <>
    <dl className="daily-plan" data-testid="home-daily-plan">
      {(["amount", "spent", "remaining"] as const).map(key => (
        <div key={key}>
          <dt>{labels[key]}{key === "amount" && <Hint of="home.daily" />}</dt>
          <dd><button type="button" className="daily-open" data-testid={"daily-" + key} disabled={!visible}
            aria-haspopup="dialog" aria-label={labels[key]} onClick={() => setView(key)}>
            <BaseMoney amount={daily[key]} currencyCode={plan.before.baseCurrency} wholeUnits={false} animate />
          </button></dd>
        </div>
      ))}
    </dl>
    {view && visible && createPortal(<Modal title={labels[view]} onClose={close} focusClose>
      <DailyDetails view={view} plan={plan} open={id => { close(); showTransactions({ paymentIds: [id] }); }} />
      <div className="actions"><button type="button" className="btn" onClick={close}>Закрыть</button></div>
    </Modal>, document.body)}
  </>;
}
