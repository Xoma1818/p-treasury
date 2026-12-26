import { useMutation, useQueryClient } from "@tanstack/react-query";
import { WalletCards } from "lucide-react";
import { useState } from "react";
import { createPortal } from "react-dom";
import {
  firstRisk, incompleteForecast, sameForecast, sourcesFor, suggestedSource,
  type AccountForecast, type AccountLine, type ForecastRisk, type Projection, type TransferTrial,
} from "../lib/accountForecast";
import { api } from "../lib/api";
import { addDays, formatDate } from "../lib/dates";
import { amountToInput, parseAmount } from "../lib/money";
import { useSettings } from "../lib/queries";
import { AmountInput, Field } from "./Fields";
import { ErrorText, Modal } from "./Modal";
import { BaseMoney, Money } from "./Money";
import { PendingStatus } from "./PendingStatus";
import { FindTransfers } from "./SimulationResult";
import "./AccountForecast.css";

function sum(a: AccountLine, amount: number) {
  return <Money amount={amount} symbol={a.symbol} currencyCode={a.currencyCode} minorUnits={a.minorUnits} wholeUnits={false} />;
}

export function AccountHistory({ account: a }: { account: AccountLine }) {
  const check = a.reconciledOn
    ? (a.reconciliationStale ? "Повторить сверку на " : "Сверено на ") + formatDate(a.reconciledOn)
    : "Без сверки";
  return <p className={a.reconciliationStale ? "hint warn" : "hint"} data-testid="forecast-history">
    {check} · {a.lastEntryOn ? "Последняя запись " + formatDate(a.lastEntryOn) : "Проведённых операций пока нет"}
  </p>;
}

export function AccountForecastControl({ plan, refreshing }: { plan: AccountForecast; refreshing: boolean }) {
  const [open, setOpen] = useState(false);
  const settings = useSettings().data;
  const visible = !!settings && settings.hide_amounts !== "1";
  const first = firstRisk(plan.accounts);
  return <>
    <button type="button" className="btn small purchase-open" data-testid="home-accounts-forecast"
      aria-haspopup="dialog" onClick={() => setOpen(true)}>
      <WalletCards size={16} aria-hidden="true" /> По счетам
    </button>
    {!refreshing && visible && first && <p className="hint warn account-warning" data-testid="account-risk">
      {first.account.name} · {first.kind === "pendingGap" ? "до сегодняшних поступлений может не хватить"
        : `${formatDate(first.risk.date)} ${first.kind === "shortfall" ? "не хватит" : "из резерва потребуется"}`} {sum(first.account, first.risk.gap)}
    </p>}
    {!refreshing && visible && incompleteForecast(plan) && <p className="hint warn account-warning">
      {plan.unassigned.length ? "Есть платежи без счёта. " : ""}Прогноз по счетам неполный.
    </p>}
    {open && createPortal(<Modal title="Прогноз по счетам" wide onClose={() => setOpen(false)}>
      {!visible ? <p className="hint">Суммы скрыты. Чтобы увидеть прогноз и примерить перевод, включите показ сумм.</p>
        : <AccountDetails plan={plan} refreshing={refreshing} />}
      <div className="actions"><button type="button" className="btn" onClick={() => setOpen(false)}>Закрыть</button></div>
    </Modal>, document.body)}
  </>;
}

function Risk({ account, risk, reserve = false }: { account: AccountLine; risk: ForecastRisk; reserve?: boolean }) {
  return <div className="forecast-risk">
    <strong className="warn">{formatDate(risk.date)} {reserve ? "понадобится из резерва" : "не хватит"} {sum(account, risk.gap)}</strong>
    {risk.payments.length > 0 && <ul className="plain">{risk.payments.map((p, index) =>
      <li key={index}>{p.title} · {sum(account, p.amount)}</li>)}</ul>}
  </div>;
}

function Risks({ account, data }: { account: AccountLine; data: Projection }) {
  return <>
    {data.pendingGap > 0 && <div className="forecast-risk">
      <strong className="warn">До сегодняшних поступлений может не хватить {sum(account, data.pendingGap)}
        {account.reserved > 0 && " с учётом резерва"}.</strong>
    </div>}
    {data.shortfall && <Risk account={account} risk={data.shortfall} />}
    {data.reserveRisk && <Risk account={account} reserve risk={data.reserveRisk} />}
  </>;
}

function AccountDetails({ plan, refreshing }: { plan: AccountForecast; refreshing: boolean }) {
  const targets = plan.accounts.filter(a => sourcesFor(plan, a).length > 0);
  return <div className="account-forecast" data-testid="account-forecast">
    <p className="sub">С {formatDate(plan.today)} по {formatDate(addDays(plan.until, -1))} · по известным платежам.
      Учитываем остаток сейчас и на конец каждого дня. Порядок списаний внутри дня может отличаться.
      Дата последней записи не подтверждает полноту выписки.</p>
    <PendingStatus busy={refreshing}>Обновляем прогноз…</PendingStatus>
    {!!plan.missingRates.length && <p className="hint warn">Неполный расчёт. Не хватает курсов для {plan.missingRates.join(", ")}.</p>}
    {!!plan.unassigned.length && <section className="forecast-unassigned">
      <h3>Без привязки к счёту</h3>
      <p className="hint">Входят в общий расчёт при наличии курса. Пока неизвестно, на каком счёте изменится остаток.</p>
      <ul className="plain">{plan.unassigned.map((p, i) => <li key={i}>
        {formatDate(p.date)} · {p.title} · <BaseMoney amount={p.amount} currencyCode={p.currencyCode} signed wholeUnits={false} />
      </li>)}</ul>
    </section>}
    {plan.accounts.length === 0 && <p>В прогнозе нет денежных счетов. Выберите их во «Взгляде вперёд».</p>}
    {plan.accounts.length > 0 && !plan.missingRates.length &&
      <p>Всего свободно с учётом платежей и резервов · <b><BaseMoney amount={plan.free} currencyCode={plan.baseCurrency} wholeUnits={false} /></b></p>}
    <div className="forecast-accounts">
      {plan.accounts.map(a => <section key={a.id} className="forecast-account" data-testid="forecast-account">
        <h3>{a.name}</h3>
        <AccountHistory account={a} />
        {!a.open && <p className="hint warn">Начальная сумма появится в день открытия счёта. До этого примерить перевод нельзя.</p>}
        <dl className="forecast-stats">
          <div><dt>Сейчас</dt><dd>{sum(a, a.before.start)}</dd></div>
          {!!a.reserved && <div><dt>Из них в резерве</dt><dd>{sum(a, a.reserved)}</dd></div>}
          <div><dt>Минимум · {formatDate(a.before.minimumDate)}</dt><dd>{sum(a, a.before.minimum)}</dd></div>
          {a.before.freeMinimum != null && a.before.freeMinimumDate &&
            (a.before.minimum !== a.before.freeMinimum || a.before.minimumDate !== a.before.freeMinimumDate) &&
            <div><dt>Свободный минимум · {formatDate(a.before.freeMinimumDate)}</dt><dd>{sum(a, a.before.freeMinimum)}</dd></div>}
          <div><dt>В конце срока</dt><dd>{sum(a, a.before.closing)}</dd></div>
        </dl>
        <Risks account={a} data={a.before} />
      </section>)}
    </div>
    {targets.length ? <TrialEditor key={JSON.stringify(plan)} plan={plan} targets={targets} refreshing={refreshing} />
      : <p className="hint">Для примерки перевода нужны два открытых счёта в одной валюте, включённых в прогноз.</p>}
  </div>;
}

function TrialEditor({ plan, targets, refreshing }: { plan: AccountForecast; targets: AccountLine[]; refreshing: boolean }) {
  const initial = firstRisk(targets)?.account ?? targets[0];
  const [to, setTo] = useState(initial);
  const [fromId, setFromId] = useState(() => suggestedSource(plan, initial)?.id ?? "");
  const [text, setText] = useState(() => initial.before.transferNeeded ? amountToInput(initial.before.transferNeeded, initial.minorUnits) : "");
  const sources = sourcesFor(plan, to);
  const from = sources.find(a => a.id === fromId);
  const amount = parseAmount(text, to.minorUnits);
  const client = useQueryClient();
  const check = useMutation({
    mutationFn: (trial: TransferTrial) => api.accountForecast(trial),
    gcTime: 0,
    networkMode: "always",
    retry: false,
    onSuccess: data => {
      if (!sameForecast(data, plan)) void client.invalidateQueries({ queryKey: ["previewPurchase"] });
    },
  });
  const valid = !!from && amount !== null && amount > 0;
  const stale = check.data && !sameForecast(check.data, plan);
  const trial = !stale && !refreshing ? check.data?.trial : null;
  return <form className="forecast-trial" onSubmit={event => {
    event.preventDefault();
    if (!valid || refreshing || check.isPending) return;
    check.mutate({ fromAccountId: from.id, toAccountId: to.id, currencyCode: to.currencyCode, amount });
  }}>
    <h3>Примерить перевод сегодня</h3>
    <p className="hint">Без записи в журнал. Общая сумма денег не изменится.</p>
    <div className="forecast-fields">
      <Field label="Куда">{id => <select id={id} data-testid="trial-to" value={to.id} onChange={event => {
        const next = targets.find(a => a.id === event.target.value)!;
        setTo(next);
        setFromId(suggestedSource(plan, next)?.id ?? "");
        setText(next.before.transferNeeded ? amountToInput(next.before.transferNeeded, next.minorUnits) : "");
        check.reset();
      }}>
        {targets.map(a => <option key={a.id} value={a.id}>{a.name} ({a.currencyCode})</option>)}
      </select>}</Field>
      <Field label="Откуда">{id => <select id={id} data-testid="trial-from" value={fromId} onChange={event => {
        setFromId(event.target.value);
        check.reset();
      }}>
        <option value="">Выберите счёт</option>
        {sources.map(a => <option key={a.id} value={a.id}>{a.name} ({a.currencyCode})</option>)}
      </select>}</Field>
      <Field label={`Сумма, ${to.currencyCode}`}>{id => <AmountInput id={id} name="trial-amount" minorUnits={to.minorUnits}
        value={text} onChange={next => { setText(next); check.reset(); }} />}</Field>
    </div>
    {from && valid && from.before.available < amount && <p className="hint warn" data-testid="trial-source-warning">
      На счёте «{from.name}» без риска для платежей и резервов доступно {sum(from, from.before.available)}.
    </p>}
    {incompleteForecast(plan) && <p className="hint warn">Данных недостаточно для точного прогноза. Учитываем только известные суммы на этих счетах.</p>}
    <FindTransfers key={to.id} plan={plan} target={to} refreshing={refreshing} />
    <div className="actions">
      {trial && <button className="btn" type="button" onClick={() => check.reset()}>Отменить примерку</button>}
      <button className="btn primary" type="submit" data-testid="trial-submit" disabled={!valid || check.isPending || refreshing}>Примерить перевод</button>
    </div>
    <ErrorText error={check.error ? String(check.error) : null} />
    <div role="status" aria-atomic="true">
      {stale && <p className="hint warn">Прогноз изменился. Обновите данные и повторите примерку.</p>}
      {check.isPending && <p>Считаем остатки…</p>}
      {trial && from && <TrialResult plan={plan} from={from} to={to} trial={trial} />}
    </div>
  </form>;
}

export function TrialResult({ plan, from, to, trial }: {
  plan: AccountForecast; from: AccountLine; to: AccountLine; trial: NonNullable<AccountForecast["trial"]>;
}) {
  const projections = [[to, trial.to], [from, trial.from]] as const;
  const risks = projections
    .filter(([, p]) => p.transferNeeded > 0)
    .map(([account, p]) => ({
      name: account.name,
      date: p.pendingGap > 0 ? plan.today : [p.shortfall?.date, p.reserveRisk?.date].sort()[0] ?? p.minimumDate,
    }))
    .sort((a, b) => a.date.localeCompare(b.date));
  return <div className="forecast-result" data-testid="trial-result">
    {risks.length === 2 ? <strong className="warn">После перевода остаётся риск на счетах «{risks[0].name}» и «{risks[1].name}».</strong>
      : risks.length === 1 ? <strong className="warn">После перевода остаётся риск на счёте «{risks[0].name}».</strong>
      : incompleteForecast(plan) ? <strong>Результат предварительный. Проверьте неполные данные выше.</strong>
      : <strong className="plus">На обоих счетах хватает на известные платежи и резервы.</strong>}
    <div className="forecast-accounts">
      {projections.map(([a, projection]) => <section key={a.id} className="forecast-account">
        <h3>{a.name}</h3>
        <dl className="forecast-stats">
          <div><dt>После перевода</dt><dd>{sum(a, projection.start)}</dd></div>
          <div><dt>Минимум · {formatDate(projection.minimumDate)}</dt><dd>{sum(a, projection.minimum)}</dd></div>
          <div><dt>В конце срока</dt><dd>{sum(a, projection.closing)}</dd></div>
        </dl>
        <Risks account={a} data={projection} />
      </section>)}
    </div>
  </div>;
}
