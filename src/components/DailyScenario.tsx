import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, useSyncExternalStore } from "react";
import { sameForecast } from "../lib/accountForecast";
import { api, type Currency } from "../lib/api";
import { addDays, formatDate, today } from "../lib/dates";
import { useFine } from "../lib/fine";
import { amountToInput, formatMoney, parseAmount } from "../lib/money";
import { useCurrencies, useSettings } from "../lib/queries";
import { basketCharges, readBasket, type Simulation, type SimulationInput } from "../lib/simulation";
import { currentBudgetGeneration, watchBudgetGeneration } from "../lib/uiPrefs";
import { AmountInput, Field } from "./Fields";
import { ErrorText } from "./Modal";
import { PendingStatus } from "./PendingStatus";
import { SimulationResult } from "./SimulationResult";

export function DailyScenario() {
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration);
  const settings = useSettings();
  const currencies = useCurrencies();
  const date = today();
  const code = settings.data?.base_currency ?? "RUB";
  const currency = currencies.data?.find(c => c.code === code);
  const visible = !!settings.data && settings.data.hide_amounts !== "1" && generation !== null;
  const initial = useQuery({
    queryKey: ["simulation", generation, date, code],
    queryFn: () => api.simulateDays({ mode: "scenario", today: date, baseCurrency: code }),
    enabled: visible && !!currency,
    gcTime: 0,
  });
  const error = settings.error ?? currencies.error ?? initial.error;
  return <section className="card sim-block" data-testid="daily-scenario">
    <h2>Что если · по дням</h2>
    {error ? <ErrorText error={String(error)} />
      : settings.data && !visible ? <p className="hint">Для сравнения по дням включите показ сумм.</p>
      : !currency && currencies.data && settings.data ? <ErrorText error="Не удалось определить основную валюту." />
      : !initial.data || !currency ? <PendingStatus busy>Загружаем платежи…</PendingStatus>
      : <Changes key={[generation, date, code].join("/")} initial={initial.data} currency={currency}
          generation={generation} refreshing={initial.isFetching} />}
  </section>;
}

function Changes({ initial, currency, refreshing, generation }: {
  initial: Simulation; currency: Currency; refreshing: boolean; generation: number | null;
}) {
  const { forecast: plan, payments, deposits, salaries } = initial;
  const accounts = plan.accounts.filter(a => a.open && a.currencyCode === currency.code);
  const { minorUnits, code } = currency;
  const label = useFine().code ? code : currency.symbol;
  const money = (n: number) => formatMoney(n, label, minorUnits, false);
  const account = (id: string | null) => plan.accounts.find(a => a.id === id)?.name ?? "Без счёта";
  const last = addDays(plan.until, -1);
  const [delayed, setDelayed] = useState(false);
  const [days, setDays] = useState("5");
  const [reduced, setReduced] = useState(false);
  const [percent, setPercent] = useState("20");
  const [salaryKey, setSalaryKey] = useState("");
  const [salaryText, setSalaryText] = useState("");
  const [includeBasket, setIncludeBasket] = useState(false);
  const rows = readBasket(generation, code);
  const basket = basketCharges(rows, plan, minorUnits);
  const [extra, setExtra] = useState("");
  const [date, setDate] = useState(plan.today);
  const [card, setCard] = useState(accounts[0]?.id ?? "");
  const [due, setDue] = useState("");
  const [price, setPrice] = useState("");
  const [deposit, setDeposit] = useState("");
  const [saved, setSaved] = useState("");
  const [savedDate, setSavedDate] = useState(plan.today);
  const [source, setSource] = useState(accounts[0]?.id ?? "");
  const client = useQueryClient();
  const trial = useMutation({
    mutationFn: (input: SimulationInput) => api.simulateDays(input),
    onSuccess: data => {
      if (!sameForecast(data.forecast, plan)) void client.invalidateQueries({ queryKey: ["simulation"] });
    },
    gcTime: 0,
    retry: false,
  });
  const reset = () => {
    trial.reset();
    setDelayed(false);
    setDays("5");
    setReduced(false);
    setPercent("20");
    setSalaryKey("");
    setSalaryText("");
    setIncludeBasket(false);
    setExtra("");
    setDate(plan.today);
    setCard(accounts[0]?.id ?? "");
    setDue("");
    setPrice("");
    setDeposit("");
    setSaved("");
    setSavedDate(plan.today);
    setSource(accounts[0]?.id ?? "");
  };
  const amount = parseAmount(extra, minorUnits);
  const salary = salaries.find(s => JSON.stringify(s) === salaryKey);
  const salaryAmount = parseAmount(salaryText, minorUnits);
  const delayDays = delayed ? Number(days) : 0;
  const incomeCutPct = reduced ? Number(percent) : 0;
  const validDelay = !delayed || (!!initial.salaryDate && Number.isInteger(delayDays) && delayDays >= 1 && delayDays <= 31);
  const rent = parseAmount(price, minorUnits);
  const contribution = parseAmount(saved, minorUnits);
  const payment = payments.find(p => JSON.stringify(p) === due);
  const original = deposits.find(d => JSON.stringify(d) === deposit);
  const valid = validDelay &&
    (!reduced || (Number.isInteger(incomeCutPct) && incomeCutPct >= 1 && incomeCutPct <= 100)) &&
    (!salaryKey || (!!salary && salaryAmount !== null && salaryAmount >= 0)) &&
    (!includeBasket || !!basket?.length) &&
    (!extra || (amount !== null && amount > 0 && accounts.some(a => a.id === card))) &&
    (!due || (!!payment && rent !== null && rent >= 0)) &&
    (!deposit || (contribution !== null && (original ? contribution >= original.minimum :
      deposit === "new" && contribution > 0 && accounts.some(a => a.id === source))));
  const changed = !!(delayed || reduced || salaryKey || includeBasket || extra || due || deposit);
  const stale = trial.data && !sameForecast(trial.data.forecast, plan);
  const accountOptions = accounts.map(a => <option key={a.id} value={a.id}>{a.name}</option>);
  return <>
    <p className="hint">С {formatDate(plan.today)} по {formatDate(last)}. Учитываем известные движения и резервы.
      Примерка не меняет календарь, операции и накопления.</p>
    <form className="sim-block" onChange={() => trial.reset()} onSubmit={event => {
      event.preventDefault();
      if (!valid || !changed || refreshing || trial.isPending) return;
      trial.mutate({
        mode: "scenario", today: plan.today, until: plan.until, baseCurrency: code,
        delayDays, incomeCutPct,
        salary: salary && salaryAmount !== null ? { original: salary, amount: salaryAmount } : undefined,
        purchases: [
          ...(includeBasket && basket ? basket : []),
          ...(amount ? [{ accountId: card, date, amount }] : []),
        ],
        payment: payment && rent !== null ? { original: payment, amount: rent } : undefined,
        savings: deposit && contribution !== null ? {
          change: { accountId: original?.accountId ?? source, date: original?.date ?? savedDate, amount: contribution },
          original: original ?? null,
        } : undefined,
      });
    }}>
      <div className="sim-actions">
        <label><input type="checkbox" checked={includeBasket} data-testid="daily-basket" disabled={!basket?.length && !includeBasket}
          onChange={event => setIncludeBasket(event.target.checked)} /> Учесть корзину{basket?.length ? " · " + basket.length : ""}</label>
        <label><input type="checkbox" checked={delayed} data-testid="daily-delay" disabled={!initial.salaryDate}
          onChange={event => setDelayed(event.target.checked)} /> Задержка зарплаты</label>
        <label><input type="checkbox" checked={reduced} data-testid="daily-cut"
          onChange={event => setReduced(event.target.checked)} /> Снижение доходов</label>
      </div>
      {basket === null ? <p className="hint warn">Проверьте даты, карты и суммы включённых покупок в корзине на Главной.</p>
        : !basket.length ? <p className="hint">Добавьте покупки на Главной в «Хватит на покупку?» → «Корзина».</p>
        : includeBasket && <ul className="sim-basket-items" data-testid="daily-basket-items">
          {basket.map((item, index) => <li key={index}>{formatDate(item.date)} · {account(item.accountId)} · {money(item.amount)}</li>)}
        </ul>}
      {(delayed || reduced || salaries.length > 0) && <div className="sim-fields">
        {delayed && <Field label="Задержка, дней (1–31)">{id => <input id={id} type="number" min={1} max={31}
          required name="dailyDelayDays" value={days} onChange={event => setDays(event.target.value)} />}</Field>}
        {reduced && <Field label="Снижение, % (1–100)">{id => <input id={id} type="number" min={1} max={100}
          required name="dailyCutPct" value={percent} onChange={event => setPercent(event.target.value)} />}</Field>}
        {!!salaries.length && <Field label="Уточнить сумму выплаты">{id => <select id={id} name="dailySalary" value={salaryKey}
          onChange={event => {
            const key = event.target.value;
            setSalaryKey(key);
            const item = salaries.find(s => JSON.stringify(s) === key);
            setSalaryText(item ? amountToInput(item.amount, minorUnits) : "");
          }}>
          <option value="">По прогнозу</option>
          {salaries.map((s, i) => <option key={i} value={JSON.stringify(s)}>{s.title} · {account(s.accountId)} · {money(s.amount)}</option>)}
        </select>}</Field>}
        {salaryKey && <Field label={`Новая сумма, ${code}`}>{id => <AmountInput id={id} name="dailySalaryAmount"
          minorUnits={minorUnits} value={salaryText} onChange={setSalaryText} />}</Field>}
      </div>}
      <p className="hint">{initial.salaryDate
        ? <>Ближайшая зарплата {formatDate(initial.salaryDate)}{delayed && validDelay && <> → {formatDate(addDays(initial.salaryDate, delayDays))}</>}.</>
        : "В ближайшие 62 дня нет известной зарплаты."}
        {reduced && " Полученные деньги, возвраты и переводы не уменьшаются."}
        {reduced && salaryKey && " Процент применяется только к остальным поступлениям."}
        {includeBasket && " Внеплановая трата добавится к корзине."}</p>
      {!!accounts.length && <div className="sim-fields">
        <Field label={`Внеплановая трата, ${code}`}>{id => <AmountInput id={id} name="dailyExtra"
          minorUnits={minorUnits} value={extra} onChange={setExtra} />}</Field>
        <Field label="С какого счёта">{id => <select id={id} value={card} onChange={e => setCard(e.target.value)}>
          {accountOptions}
        </select>}</Field>
        <Field label="Дата траты">{id => <input id={id} type="date" name="dailyDate" min={plan.today} max={last}
          value={date} required={!!extra} onChange={e => setDate(e.target.value)} />}</Field>
      </div>}
      <div className="sim-fields">
        <Field label="Аренда или другой платёж">{id => <select id={id} name="dailyPayment" value={due}
          disabled={!payments.length} onChange={e => {
            const next = e.target.value;
            setDue(next);
            const item = payments.find(p => JSON.stringify(p) === next);
            setPrice(item ? amountToInput(item.amount, minorUnits) : "");
          }}>
          <option value="">{payments.length ? "Без изменений" : `Нет платежей в ${code}`}</option>
          {payments.map((p, i) => <option key={i} value={JSON.stringify(p)}>
            {formatDate(p.date)} · {p.title} · {account(p.accountId)} · {money(p.amount)}
          </option>)}
        </select>}</Field>
        {due && <Field label={`Новая сумма платежа, ${code}`}>{id => <AmountInput id={id} name="dailyRent"
          minorUnits={minorUnits} value={price} onChange={setPrice} />}</Field>}
      </div>
      {!!accounts.length && <div className="sim-fields">
        <Field label="Взнос в накопления">{id => <select id={id} name="dailyDeposit" value={deposit}
          onChange={e => {
            const next = e.target.value;
            setDeposit(next);
            const item = deposits.find(d => JSON.stringify(d) === next);
            setSaved(item ? amountToInput(item.amount, minorUnits) : "");
          }}>
          <option value="">Без изменений</option>
          <option value="new">Дополнительный взнос</option>
          {deposits.map(d => <option key={d.date + d.goalId} value={JSON.stringify(d)}>
            {formatDate(d.date)} · {d.title} · {account(d.accountId)} · {money(d.amount)}
          </option>)}
        </select>}</Field>
        {deposit && <Field label={`Сумма взноса, ${code}`}>{id => <AmountInput id={id} name="dailySaving"
          minorUnits={minorUnits} value={saved} onChange={setSaved} />}</Field>}
        {deposit === "new" && <>
          <Field label="На каком счёте">{id => <select id={id} value={source} onChange={e => setSource(e.target.value)}>
            {accountOptions}
          </select>}</Field>
          <Field label="Дата взноса">{id => <input id={id} type="date" name="dailySavingDate" min={plan.today} max={last}
            value={savedDate} required onChange={e => setSavedDate(e.target.value)} />}</Field>
        </>}
      </div>}
      {deposit && <p className="hint">Взнос меняет свободную сумму внутри счёта.
        {original && original.minimum > 0 && <> На будущие снятия с этой цели нужно оставить хотя бы {money(original.minimum)}.</>}</p>}
      {!valid && <p className="hint warn">Проверьте счёт, суммы и выбранные платежи.</p>}
      <div className="sim-actions">
        <button type="submit" className="btn primary" data-testid="daily-submit" disabled={!valid || !changed || trial.isPending || refreshing}
          aria-busy={trial.isPending}>Сравнить по дням</button>
        <button type="button" className="btn" data-testid="daily-reset" onClick={reset}>Сбросить</button>
      </div>
    </form>
    <ErrorText error={trial.error ? String(trial.error) : null} />
    {stale && <p className="hint warn">Данные изменились. Проверьте условия и повторите сравнение.</p>}
    <PendingStatus busy={trial.isPending || refreshing}>Считаем по дням…</PendingStatus>
    {!trial.isPending && !refreshing && !stale && (changed && !trial.data
      ? <p className="hint">Нажмите «Сравнить по дням», чтобы увидеть результат.</p>
      : <SimulationResult data={trial.data ?? initial} currency={currency} compare={!!trial.data} />)}
  </>;
}
