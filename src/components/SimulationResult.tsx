import { useMutation, useQueryClient } from "@tanstack/react-query";
import { incompleteForecast, sameForecast, type AccountForecast, type AccountLine } from "../lib/accountForecast";
import { api, type Currency } from "../lib/api";
import { addDays, formatDate } from "../lib/dates";
import { useFine } from "../lib/fine";
import { formatMoney } from "../lib/money";
import type { Gap, SalaryWindow, Simulation, TransferPlan } from "../lib/simulation";
import { DailyImpact } from "./DailyImpact";
import { ErrorText } from "./Modal";
import { SimulationChart } from "./SimulationChart";
import "./Simulation.css";

export function TransferSuggestion({ result, forecast }: { result: TransferPlan; forecast: AccountForecast }) {
  const account = (id: string) => forecast.accounts.find(a => a.id === id)!;
  const target = account(result.targetAccountId);
  const label = useFine().code ? target.currencyCode : target.symbol;
  const money = (value: number) => formatMoney(value, label, target.minorUnits, false);
  return <section className="sim-block sim-transfers" data-testid="transfer-suggestion">
    <strong>Пополнение «{target.name}» · {money(result.needed)}</strong>
    {result.blockedCredits && <p className="hint">Часть будущих переводов не учли. На счёте отправителя может не хватить денег. Если пополните его, проверьте план ещё раз.</p>}
    {result.steps.length > 0 && <ol className="sim-steps">
      {result.steps.map(step => <li key={step.date + step.sourceAccountId}>
        <b>{formatDate(step.date)} · {account(step.sourceAccountId).name} → {target.name} · {money(step.amount)}</b>
        <div>К концу дня на источнике {money(step.sourceClosing)}, свободно {money(step.sourceFree)}.</div>
        <div>На «{target.name}» после всех переводов за день {money(step.targetClosing)}, свободно {money(step.targetFree)}.</div>
      </li>)}
    </ol>}
    {result.uncoveredDate
      ? <strong className="warn" data-testid="transfer-uncovered">Не покрыто {money(result.uncovered)}. Первая нехватка {formatDate(result.uncoveredDate)}.</strong>
      : result.needed > 0 ? <strong className="plus">На платежи и резервы этой карты хватит.</strong>
      : <strong>Пополнение не требуется.</strong>}
    <div>К концу срока на «{target.name}» останется {money(result.targetClosing)}, свободно {money(result.targetFree)}.</div>
    <p className="hint">Только план. Переводы не выполняются. Источники в той же валюте сохраняют деньги на свои платежи и резервы.</p>
  </section>;
}

/** Существующая ручная примерка продолжает работать независимо от подбора. */
export function FindTransfers({ plan, target, refreshing }: {
  plan: AccountForecast; target: AccountLine; refreshing: boolean;
}) {
  const client = useQueryClient();
  const trial = useMutation({
    mutationFn: () => api.simulateDays({
      mode: "basket", today: plan.today, until: plan.until, baseCurrency: plan.baseCurrency,
      targetAccountId: target.id,
    }),
    onSuccess: data => {
      if (!sameForecast(data.forecast, plan)) void client.invalidateQueries({ queryKey: ["previewPurchase"] });
    },
    gcTime: 0,
    retry: false,
  });
  const result = trial.data;
  if (!target.before.transferNeeded || incompleteForecast(plan)) return null;
  return <div className="sim-block">
    <button className="btn small" type="button" disabled={trial.isPending || refreshing}
      data-testid="find-transfers" onClick={() => trial.mutate()} aria-busy={trial.isPending}>
      Подобрать переводы на «{target.name}»
    </button>
    <ErrorText error={trial.error ? String(trial.error) : null} />
    <div role="status">{!refreshing && result && (sameForecast(plan, result.forecast)
      ? result.transfers && <TransferSuggestion forecast={plan} result={result.transfers} />
      : <p className="hint warn">Прогноз изменился. Повторите подбор.</p>)}</div>
  </div>;
}

export function SimulationResult({ data, currency, basket, compare }: {
  data: Simulation; currency: Currency; basket?: boolean; compare?: boolean;
}) {
  const { forecast, before, after, dailyImpact, transfers } = data;
  const code = useFine().code;
  const money = (n: number) => formatMoney(n, code ? currency.code : currency.symbol, currency.minorUnits, false);
  const account = (id: string) => forecast.accounts.find(a => a.id === id)!;
  const cardMoney = (id: string, value: number) => {
    const a = account(id);
    return formatMoney(value, code ? a.currencyCode : a.symbol, a.minorUnits, false);
  };
  const gap = (risk: Gap | null, id?: string) => risk
    ? <>{formatDate(risk.date)}{risk.beforeInflows && " до зачислений"} · {id ? cardMoney(id, risk.amount) : money(risk.amount)}</>
    : "Нет";
  const risks = after.accounts.filter(a => a.firstGap).sort((a, b) => a.firstGap!.date.localeCompare(b.firstGap!.date));
  const incomplete = incompleteForecast(forecast);
  if (!forecast.accounts.length) return <p className="hint warn">В прогнозе нет денежных счетов. Выберите их во вкладке «Прогноз и „что если“».</p>;
  if (forecast.missingRates.length) return <p className="hint warn">Нет курса для {forecast.missingRates.join(", ")}. Добавьте курс и повторите расчёт.</p>;
  function windowSummary(part: SalaryWindow, main: boolean) {
    const { days, accounts, firstGap } = part.after;
    const end = days.at(-1);
    const risk = accounts.filter(a => a.firstGap).sort((a, b) => a.firstGap!.date.localeCompare(b.firstGap!.date))[0];
    return <section className="sim-block sim-advice" data-testid={main ? "daily-main-summary" : "daily-delay-summary"}>
      <strong>{main ? "До зарплаты по плану" : "Дни задержки"}</strong>
      {end ? <>
        <span className="hint">{formatDate(days[0].date)}{days.length > 1 && <> — {formatDate(end.date)}</>}</span>
        <span>Свободно к концу периода · <b>{money(end.free)}</b></span>
        {part.purchaseTotal > 0 && <span>Разовые траты · {money(part.purchaseTotal)}</span>}
        {risk && (!firstGap || risk.firstGap!.date <= firstGap.date)
          ? <p className="warn">Первая нехватка на «{account(risk.id).name}» · {gap(risk.firstGap, risk.id)}</p>
          : firstGap ? <p className="warn">Первая нехватка по всем счетам · {gap(firstGap)}</p>
          : !incomplete && !transfers?.blockedCredits && <p className="plus">На покупки, платежи и резервы хватит.</p>}
      </> : <p className="hint">По плану зарплата сегодня. Задержка начинается сегодня.</p>}
      {!main && data.shiftedDate && <span className="hint">Зачисление в сценарии · {formatDate(data.shiftedDate)}</span>}
    </section>;
  }
  return <div className="sim-block purchase-result" data-testid="simulation-result">
    {basket && <strong>Покупки в расчёте · {money(data.purchaseTotal)}</strong>}
    {incomplete && <p className="hint warn">Прогноз по счетам неполный. Проверьте счета, сверку и платежи без привязки.</p>}
    {data.delay && <>
      <div className="sim-windows">
        {windowSummary(data.delay.main, true)}
        {windowSummary(data.delay.extra, false)}
      </div>
      <strong>Полный прогноз · по {formatDate(addDays(forecast.until, -1))} включительно</strong>
    </>}
    {compare && data.purchaseTotal > 0 && <span data-testid="daily-charge-total">Разовые траты за весь срок · {money(data.purchaseTotal)}</span>}
    {risks.map(a => <strong key={a.id} className="warn" data-testid="simulation-card-gap">
      «{account(a.id).name}» · первая нехватка {gap(a.firstGap, a.id)}
    </strong>)}
    {!risks.length && !after.firstGap && !incomplete && !transfers?.blockedCredits && <strong className="plus">На известные платежи и резервы хватит.</strong>}
    <table>
      <thead><tr><th scope="col">Все счета</th><th scope="col">Как сейчас</th><th scope="col">{basket ? "С корзиной" : "Что если"}</th></tr></thead>
      <tbody>
        <tr><th scope="row">Доступно сегодня</th><td>{money(before.days[0].available)}</td><td>{money(after.days[0].available)}</td></tr>
        <tr><th scope="row">Свободно к концу срока</th><td>{money(before.days.at(-1)!.free)}</td><td>{money(after.days.at(-1)!.free)}</td></tr>
        <tr><th scope="row">Первая нехватка</th><td>{gap(before.firstGap)}</td><td className={after.firstGap ? "warn" : ""}>{gap(after.firstGap)}</td></tr>
      </tbody>
    </table>
    {dailyImpact && <DailyImpact impact={dailyImpact} money={money} />}
    {compare && <SimulationChart data={data} money={money} minorUnits={currency.minorUnits} />}
    <p className="hint">Доступно сегодня с учётом будущих обязательств и без ожидаемых сегодня поступлений. В последующие дни учитываем зачисления по прогнозу.</p>
    <details>
      <summary>По счетам к {formatDate(addDays(forecast.until, -1))}</summary>
      <table>
        <thead><tr><th scope="col">Счёт</th><th scope="col">Свободно по плану</th><th scope="col">Свободно по сценарию</th></tr></thead>
        <tbody>{after.accounts.map((a, i) => <tr key={a.id}>
          <th scope="row">{account(a.id).name}</th>
          <td>{cardMoney(a.id, before.accounts[i].free)}{before.accounts[i].firstGap && <small>Нехватка {gap(before.accounts[i].firstGap, a.id)}</small>}</td>
          <td>{cardMoney(a.id, a.free)}</td>
        </tr>)}</tbody>
      </table>
    </details>
    {transfers && transfers.needed > 0 && <TransferSuggestion result={transfers} forecast={forecast} />}
    <details open={!basket}>
      <summary>Сравнение по дням</summary>
      <p className="hint">Свободно к концу дня после резервов. Доступную разовую сумму ограничивает самый низкий остаток до конца срока.</p>
      <div className="sim-scroll" tabIndex={0} role="region" aria-label="Сравнение по дням">
        <table data-testid="simulation-days">
          <thead><tr><th scope="col">Дата</th><th scope="col">Свободно по плану</th><th scope="col">Свободно по сценарию</th>
            <th scope="col">Доступно по плану</th><th scope="col">Доступно по сценарию</th></tr></thead>
          <tbody>{after.days.map((d, i) => <tr key={d.date} className={d.free < 0 ? "warn" : ""}>
            <th scope="row">{formatDate(d.date)}
              {d.date === data.salaryDate && <small>Зарплата по плану</small>}
              {d.date === data.shiftedDate && <small>После переноса</small>}
            </th>
            <td>{money(before.days[i].free)}</td><td>{money(d.free)}</td>
            <td>{money(before.days[i].available)}</td><td>{money(d.available)}</td>
          </tr>)}</tbody>
        </table>
      </div>
    </details>
  </div>;
}
