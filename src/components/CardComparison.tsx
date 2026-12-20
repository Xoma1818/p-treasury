import { useState } from "react";
import { createPortal } from "react-dom";
import { useQuery } from "@tanstack/react-query";
import { api } from "../lib/api";
import { incompleteForecast, type AccountForecast, type AccountLine } from "../lib/accountForecast";
import { formatDate } from "../lib/dates";
import { useFine } from "../lib/fine";
import { formatMoney } from "../lib/money";
import type { CardProjection, PossiblePayment, PurchaseChoice, PurchaseOptions } from "../lib/purchase";
import { AccountHistory } from "./AccountForecast";
import { DailyImpact } from "./DailyImpact";
import { ErrorText, Modal } from "./Modal";
import { ReminderForm } from "./Reminders";
import { useRepeatPlan } from "./TxnRepeatPlan";
import "./CardComparison.css";

type Props = {
  accounts: AccountForecast;
  choice: PurchaseChoice;
  money: (amount: number) => string;
  beforePerDay: number;
  compare?: (options: PurchaseOptions) => void;
};

/** Форму повтора открываем только по отдельной кнопке. Учитываем ссылку на
 * уже созданное расписание, в том числе если оно изменилось после проверки. */
export function RepeatPayment({ payment, onClose }: {
  payment: Pick<PossiblePayment, "repeatSource" | "payee" | "period" | "date">;
  onClose: () => void;
}) {
  const sourceId = payment.repeatSource!;
  const source = useQuery({ queryKey: ["purchaseSource", sourceId], queryFn: () => api.getTransaction(sourceId),
    refetchOnMount: "always", retry: false });
  const plan = useRepeatPlan(sourceId);
  const error = plan.error ?? source.error;
  const txn = source.data;
  if (error || !txn || source.isFetching || plan.isFetching || plan.data === undefined) {
    return <Modal title="Запланировать повтор" onClose={onClose}>
      {error ? <ErrorText error={String(error)} /> : <p role="status">Проверяем расписание…</p>}
    </Modal>;
  }
  if (plan.data) return <ReminderForm reminder={plan.data} onClose={onClose} />;
  return <ReminderForm source={txn} onClose={onClose} preset={{
    title: txn.payee?.trim() || txn.categoryName || payment.payee,
    repeat: payment.period === "week" ? "weekly" : "monthly",
    startAt: payment.date + "T09:00", amount: txn.amount, accountId: txn.accountId,
    categoryId: txn.categoryId, txnType: "expense",
  }} />;
}

function PossiblePayments({ accounts, choice, compare }: Pick<Props, "accounts" | "choice" | "compare">) {
  const [repeat, setRepeat] = useState<PossiblePayment | null>(null);
  const code = useFine().code;
  if (!choice.possible.length) return null;
  return <section className="card-series" data-testid="purchase-series">
    <h3>Регулярные списания до конца срока</h3>
    <p className="hint">Для возможных платежей берём счёт последней операции и обычную сумму. Выберите, что учесть дополнительно.</p>
    {choice.possible.map(p => {
      const a = accounts.accounts.find(a => a.id === p.accountId)!;
      const sum = (v: number) => formatMoney(v, code ? a.currencyCode : a.symbol, a.minorUnits, false);
      const checked = choice.included.includes(p.id);
      const similar = p.similar;
      return <div key={p.id} className="card-series-item">
        <div><b>{p.payee} · {sum(p.amount)}</b> · {p.paidAccount ?? a.name} · {formatDate(p.paidOn ?? p.date)}</div>
        {similar && <p className="hint warn">Это тот же платёж? {similar.accountName ? "Уже списано" : "Уже учли"} «{similar.title}» · {formatDate(similar.date)}
          {" · "}{sum(similar.amount)} · {similar.accountName ?? accounts.accounts.find(a => a.id === similar.accountId)?.name ?? "без счёта"}.</p>}
        {p.paidOn ? <span className="hint">Уже списано со счёта</span>
          : p.scheduled ? <span className="hint">Уже учтено в расписании</span>
          : p.baseAmount === null ? <span className="hint warn">Для сравнения нужен курс {a.currencyCode}.</span>
          : <label><input type="checkbox" checked={checked} disabled={!compare} onChange={() => compare?.({
            accountId: choice.accountId, transfer: choice.transfer, includeSeries: checked
              ? choice.included.filter(id => id !== p.id) : [...choice.included, p.id],
          })} /> {similar ? "Это другой платёж, учесть отдельно" : "Учесть в примерке"}</label>}
        {p.repeatSource && <button className="link" type="button" aria-haspopup="dialog"
          onClick={() => setRepeat(p)}>Запланировать повтор</button>}
      </div>;
    })}
    {repeat && createPortal(<RepeatPayment payment={repeat} onClose={() => setRepeat(null)} />, document.body)}
  </section>;
}

function Minimum({ data, money }: { data: CardProjection; money: Props["money"] }) {
  return <span className={data.needed > 0 ? "warn" : undefined}>
    {money(data.freeMinimum)}<small>{formatDate(data.freeMinimumDate)}</small>
  </span>;
}

function CardLine({ account, choice, money }: { account: AccountLine; choice: PurchaseChoice; money: Props["money"] }) {
  const { before, after } = choice.planned.accounts.find(line => line.id === account.id)!;
  const extra = choice.withSeries?.accounts.find(line => line.id === account.id)?.after;
  const active = extra ?? after;
  const gap = active.firstGap;
  const selected = choice.accountId === account.id;
  return <section className="card-line" data-selected={selected} data-testid="purchase-account">
    <h4>{account.name}{selected && <span> · Оплата</span>}</h4>
    <AccountHistory account={account} />
    <dl>
      <div><dt>До</dt><dd><Minimum data={before} money={money} /></dd></div>
      <div><dt>После</dt><dd><Minimum data={after} money={money} /></dd></div>
      {extra && <div><dt>С возможными</dt><dd><Minimum data={extra} money={money} /></dd></div>}
    </dl>
    {gap && <p className="warn">{formatDate(gap.date)} впервые не хватит {money(gap.gap)}
      {active.reserveRisk?.date === gap.date && " с учётом резерва"}
      {gap.payments.length > 0 && " · " + gap.payments.map(p => p.title).join(", ")}</p>}
    {active.pendingGap > 0 && <p className="warn">Если списания пройдут раньше поступлений,
      сегодня может не хватить {money(active.pendingGap)}{account.reserved > 0 && " с учётом резерва"}.</p>}
    {active.freeMinimum !== active.minimum && <p className="hint">
      Минимум на счёте до вычета резервов · {money(active.minimum)} · {formatDate(active.minimumDate)}
    </p>}
    {active.shortfall && active.shortfall.date !== gap?.date && <p className="warn">
      {formatDate(active.shortfall.date)} не хватит {money(active.shortfall.gap)} даже без резерва
    </p>}
  </section>;
}

export function CardComparison({ accounts, choice, money, compare, beforePerDay }: Props) {
  const code = useFine().code;
  const sum = (account: AccountLine) => (v: number) =>
    formatMoney(v, code ? account.currencyCode : account.symbol, account.minorUnits, false);
  const account = (id: string) => accounts.accounts.find(a => a.id === id)!;
  const { planned, withSeries, transfer, accountId, included } = choice;
  const scenario = withSeries ?? planned;
  const target = scenario.accounts.find(a => a.id === accountId);
  const first = scenario.accounts.filter(a => a.after.firstGap)
    .sort((a, b) => a.after.firstGap!.date.localeCompare(b.after.firstGap!.date))[0];
  const gap = scenario.after.firstGap;
  const firstCardGap = first?.after.firstGap;
  const uncertain = incompleteForecast(accounts) || scenario.dateIncomplete;
  const impact = uncertain ? null : scenario.dailyImpact;
  const pending = impact?.pendingGap ?? 0;
  const pendingCard = target && target.after.pendingGap > 0 ? target
    : scenario.accounts.find(line => line.after.pendingGap > 0);
  const waitForFunds = pending > 0 || !!pendingCard;
  const day = waitForFunds && scenario.earliestDate === accounts.today ? null : scenario.earliestDate;
  const history = accounts.accounts.some(a => a.reconciledOn !== accounts.today || a.reconciliationStale);
  const verdict = gap ? `${formatDate(gap.date)} не хватит ${money(gap.gap)} в общей сумме`
    : firstCardGap ? `${formatDate(firstCardGap.date)} на счёте «${account(first.id).name}» не хватит ${sum(account(first.id))(firstCardGap.gap)}`
    : uncertain ? "Расчёт неполный. Проверьте счета перед покупкой."
    : pendingCard ? `До сегодняшних поступлений на счёте «${account(pendingCard.id).name}» может не хватить ${sum(account(pendingCard.id))(pendingCard.after.pendingGap)}`
    : pending > 0 ? `До зачисления ожидаемых сегодня денег на платежи может не хватить ${money(pending)}`
    : !accountId ? "Общей суммы достаточно. Счёт покупки не выбран."
    : "На покупку и запланированные платежи хватит по известным данным";
  const totals = [planned.before, planned.after, ...(withSeries ? [withSeries.after] : [])];
  return <div className="purchase-result card-comparison" data-testid="purchase-result">
    <strong className={gap || firstCardGap || uncertain || waitForFunds ? "warn" : "plus"} data-testid="purchase-verdict">{verdict}</strong>
    <div className="purchase-window" data-testid="purchase-window">
      <div>
        <span>Покупка {formatDate(choice.purchaseDate)}{transfer && " · перевод сегодня"}</span>
        <b>{uncertain ? "Недостаточно данных для выбора дня"
          : day ? `Ближайший день по прогнозу — ${day === accounts.today ? "сегодня" : formatDate(day)}`
          : waitForFunds && !gap && !firstCardGap ? "Дождитесь сегодняшних поступлений и проверьте покупку ещё раз."
          : "До конца расчётного периода подходящего дня нет"}</b>
        {!uncertain && day && day !== accounts.today &&
          <span>В этот день сначала дождитесь поступлений.</span>}
      </div>
      {!uncertain && day && day !== choice.purchaseDate && compare &&
        <button type="button" className="btn small" data-testid="purchase-earliest"
          onClick={() => compare({ accountId, transfer, includeSeries: included, purchaseDate: day })}>
          {day === accounts.today ? "Проверить сегодня" : `Проверить ${formatDate(day)}`}
        </button>}
    </div>
    {impact && <DailyImpact impact={impact} money={money} future={choice.purchaseDate !== accounts.today}
      withSeries={!!withSeries} />}
    {history && <p className="hint warn">Не все счета сверены на сегодня. Последняя запись не подтверждает полноту выписки.</p>}
    {accounts.unassigned.length > 0 && <p className="hint warn">Есть платежи без счёта. Учли их только в общей сумме · {accounts.unassigned.map(p => p.title).join(", ")}.</p>}
    {accounts.missingRates.length > 0 && <p className="hint warn">Не хватает курсов для {accounts.missingRates.join(", ")}.</p>}
    {accounts.accounts.some(a => !a.open) && <p className="hint warn">Начальные суммы будущих счетов появятся в день их открытия.</p>}
    {transfer && <p>Пробный перевод до покупки · {money(transfer.amount)} с «{account(transfer.fromAccountId).name}» на «{account(transfer.toAccountId).name}».</p>}
    <div className="card-actions">
      {transfer && <button className="btn small" type="button" onClick={() => compare?.({ accountId, transfer: null, includeSeries: included })}>Отменить примерку перевода</button>}
      {scenario.alternatives.map(id => <button key={id} type="button" className="btn small" data-testid="purchase-alternative"
        onClick={() => compare?.({ accountId: id, transfer: null, includeSeries: included })}>Сравнить с «{account(id).name}»</button>)}
      {target && scenario.sources.map(id => <button key={id} type="button" className="btn small" data-testid="purchase-transfer"
        onClick={() => compare?.({ accountId, includeSeries: included, transfer: { fromAccountId: id, toAccountId: target.id,
          amount: target.after.transferNeeded, currencyCode: accounts.baseCurrency } })}>
        Примерить перевод {money(target.after.transferNeeded)} с «{account(id).name}»
      </button>)}
    </div>
    <table>
      <thead><tr><th scope="col">Всего</th><th scope="col">До покупки</th><th scope="col">После покупки</th>
        {withSeries && <th scope="col">С возможными</th>}</tr></thead>
      <tbody>
        <tr><th scope="row">Свободно к концу срока</th>{totals.map((p, i) => <td key={i}>{money(p.freeClosing)}</td>)}</tr>
        <tr><th scope="row">Минимум</th>{totals.map((p, i) => <td key={i}><Minimum data={p} money={money} /></td>)}</tr>
        <tr><th scope="row">В среднем в день</th><td>{money(beforePerDay)}</td><td>{money(planned.afterPerDay)}</td>
          {withSeries && <td>{money(withSeries.afterPerDay)}</td>}</tr>
        {totals.some(p => p.firstGap) && <tr><th scope="row">Первая нехватка</th>
          {totals.map((p, i) => <td key={i}>{p.firstGap ? <>{money(p.firstGap.gap)}<small>{formatDate(p.firstGap.date)}</small></> : "Нет"}</td>)}</tr>}
      </tbody>
    </table>
    <h3>Минимум на каждом счёте</h3>
    <p className="hint">После вычета резервов, сейчас и на конец каждого дня. Порядок платежей внутри дня может отличаться.</p>
    <div className="card-lines">
      {accounts.accounts.map(a => <CardLine key={a.id} choice={choice} account={a} money={sum(a)} />)}
    </div>
    <PossiblePayments accounts={accounts} choice={choice} compare={compare} />
  </div>;
}
