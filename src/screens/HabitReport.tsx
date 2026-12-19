import { useQuery } from "@tanstack/react-query";
import { useState, useSyncExternalStore } from "react";
import { CategoryMark } from "../components/CategoryMark";
import { ChartStatus, MissingChartRates } from "../components/ChartStatus";
import { HabitGoalDialog, HabitGoalHistory, HabitGoalPanel } from "../components/HabitGoal";
import { HabitAmountTable } from "../components/HabitGoalTable";
import { plural } from "../components/Dashboard";
import { BaseMoney as M, Money } from "../components/Money";
import { api, SUB_PERIODS, type Period } from "../lib/api";
import { formatDate, today } from "../lib/dates";
import type { HabitCategory, HabitsReport } from "../lib/habits";
import type { GoalDraft } from "../lib/habitGoal";
import { amountToInput, parseAmount } from "../lib/money";
import { useSettings } from "../lib/queries";
import type { ReportContext, TxnJump } from "../lib/store";
import { currentBudgetGeneration, watchBudgetGeneration } from "../lib/uiPrefs";
import "./habitReport.css";

type Options = NonNullable<ReportContext["habits"]>;
type OpenOperations = (filter: TxnJump, source: string) => void;
interface Props {
  period: Period;
  kind: ReportContext["kind"];
  options?: Options;
  update: (options: Options) => void;
  openOperations: OpenOperations;
  showSubscriptions: boolean;
}

const checks = (n: number) => `${n} ${plural(n, "чек", "чека", "чеков")}`;
const dateRange = (a: string, b: string) => a === b ? formatDate(a) : `${formatDate(a)} – ${formatDate(b)}`;

export function HabitReport(props: Props) {
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration, currentBudgetGeneration);
  // Восстановление даже в тот же файл закрывает черновики и меняет ключи кэша.
  return generation === null ? <section className="habit-report" aria-busy="true" />
    : <BudgetHabits key={generation} {...props} generation={generation} />;
}

function BudgetHabits({ period, kind, options = {}, update, openOperations, showSubscriptions, generation }: Props & { generation: number }) {
  const now = today();
  const future = period.start > now;
  const fewer = options.fewerVisits ?? 2;
  const [draft, setDraft] = useState<GoalDraft | null>(null);
  const goal = useQuery({
    queryKey: ["habits", generation, "goal", now],
    queryFn: () => api.habitGoal(),
  });
  const query = useQuery({
    queryKey: ["habits", generation, "report", kind, period.start, period.end, now, fewer, options.smallLimit],
    queryFn: () => api.reportHabits(kind, period.start, period.end, fewer, options.smallLimit),
    enabled: !future,
  });
  const r = query.isError ? undefined : query.data;
  const saved = goal.isError ? undefined : goal.data;
  const category = r?.categories.find(c => c.categoryId === options.categoryId) ?? r?.categories[0];
  const compare = r?.hasHistory === true && !r.missingRates.length;
  const savings = r && compare && r.categories.some(c => c.current.count > 0)
    ? r.categories.filter(c => c.diff < 0 && c.current.purchases < c.previous.purchases)
    : [];
  const select = (categoryId: string) => update({ ...options, categoryId });
  return (
    <section className="habit-report" data-testid="report-habits" aria-label="Привычки">
      {goal.error && <p className="error" role="alert">Не удалось загрузить цель. {String(goal.error)}{" "}
        <button type="button" className="link" disabled={goal.isFetching} onClick={() => void goal.refetch()}>Повторить</button>
      </p>}
      {saved && <HabitGoalPanel key={saved.id} generation={generation} goal={saved} openOperations={openOperations} repeat={setDraft} />}
      <HabitGoalHistory generation={generation} repeat={saved === null ? setDraft : undefined} />
      {draft && <HabitGoalDialog generation={generation} initial={draft} now={now} fewer={fewer} onClose={() => setDraft(null)} />}
      {future ? <p className="muted reports-status">Этот период ещё не начался. Выберите более ранние даты.</p>
        : <ChartStatus query={query.isError ? { ...query, data: undefined } : query} loading="Считаем чеки и сравниваем периоды…" />}
      {r && <MissingChartRates rates={r.missingRates} />}
      {r && !category && <p className="muted reports-status">
        {r.missingRates.length ? "Пока нет расходов с известным курсом." : "В обоих периодах нет расходов."}
        {saved === null && <button type="button" className="btn small habit-goal-start" data-testid="habit-goal-open"
          onClick={() => setDraft({ scope: { kind: "category", key: "" } })}>Поставить цель на 4 недели</button>}
      </p>}
      {r && category && <>
        <div className="card">
          <div className="habit-header">
            <h2>Что изменилось в расходах</h2>
            <label>
              <CategoryMark id={category.categoryId} size={24} />
              <select aria-label="Категория расходов" value={category.categoryId} onChange={e => select(e.target.value)}>
                {r.categories.map(c => <option value={c.categoryId} key={c.categoryId}>{c.name}</option>)}
              </select>
            </label>
          </div>
          <p className="muted">{dateRange(r.prevFrom, r.prevTo)} → {dateRange(r.from, r.to)}</p>
          {!r.hasHistory && <p className="hint">За предыдущий период нет расходов для сравнения. Показываем покупки за выбранные даты.</p>}
          <div className="habit-columns">
            <Change data={r} category={category} compare={compare} openOperations={openOperations} />
            <div className="habit-scenario">
              <h3>Если покупать реже</h3>
              <label>На сколько покупок меньше
                <select aria-label="На сколько покупок меньше" value={fewer} onChange={e => update({ ...options, fewerVisits: Number(e.target.value) })}>
                  {Array.from({ length: 10 }, (_, n) => <option value={n + 1} key={n}>{n + 1}</option>)}
                </select>
              </label>
              {category.saving == null ? (
                <p className="muted">{category.current.count < 2
                  ? "Для оценки нужны хотя бы две покупки в категории."
                  : category.current.count < fewer
                    ? "Выберите число не больше количества покупок."
                    : "Оценка доступна для покупок без возвратов и распределения по месяцам, когда известны все курсы."}</p>
              ) : (
                <p data-testid="habit-savings">При таком же среднем чеке можно сохранить около <strong><M amount={category.saving} /></strong> за период.
                  {category.annualSaving != null && <> Если повторять каждый месяц, за год выйдет около <strong><M amount={category.annualSaving} /></strong>.</>}
                </p>
              )}
              {saved === null && <button type="button" className="btn small habit-goal-start" data-testid="habit-goal-open"
                onClick={() => setDraft({ scope: { kind: "category", key: category.categoryId } })}>Поставить цель на 4 недели</button>}
              {saved === null && <p className="hint">Можно выбрать категорию, магазин или тег и следить за темпом покупок.</p>}
            </div>
          </div>
          {savings.length > 0 && (
            <div className="habit-lower">
              <h3>Где потратили меньше</h3>
              <div>{savings.map(c => (
                <button type="button" className="chip-btn" key={c.categoryId} onClick={() => select(c.categoryId)} aria-pressed={c === category}>
                  <CategoryMark id={c.categoryId} /> {c.name} <M amount={c.diff} signed />
                </button>
              ))}</div>
            </div>
          )}
        </div>
        <div className="habit-columns">
          <SmallExpenses data={r} setLimit={smallLimit => update({ ...options, smallLimit })} openOperations={openOperations} />
          <div className="card">
            <h2>После зарплаты</h2>
            {r.payday ? <>
              <p>Покупки в день выплаты и два следующих дня в пределах выбранного периода</p>
              <SampleLink sample={r.payday.purchases} source="habit-payday" openOperations={openOperations} />
              <p className="hint">Даты зарплаты и аванса — {r.payday.dates.map(formatDate).join(", ")}. Пересекающиеся дни учтены один раз.</p>
            </> : <p className="muted">На счетах прогноза не нашли зарплату или аванс рядом с выбранными датами. Категории выплат можно настроить на Главной.</p>}
          </div>
        </div>
        <div className="habit-columns">
          <div className="card">
            <h2>Где вырос средний чек</h2>
            {r.merchants.length > 0 ? <ul>
              {r.merchants.map(m => {
                const source = `habit-merchant-${m.currencyCode}-${m.payee}`;
                return <li key={source}>
                  <button type="button" className="link" data-report-source={source} onClick={() => openOperations({ paymentIds: m.paymentIds }, source)}>
                    {m.payee} · {m.currencyCode}
                  </button>
                  <span><M amount={m.previous} currencyCode={m.currencyCode} /> → <M amount={m.current} currencyCode={m.currencyCode} /></span>
                  <small className="muted">{checks(m.previousCount)} → {checks(m.currentCount)}</small>
                </li>;
              })}
            </ul> : <p className="muted">Пока нет получателей с таким изменением.</p>}
            <p className="hint">Показываем рост более чем на 5 %, если в каждом периоде было хотя бы два чека в одной валюте. Могли измениться цены или состав покупки.</p>
          </div>
          {showSubscriptions && <Recurring data={r} openOperations={openOperations} />}
        </div>
      </>}
    </section>
  );
}

function Change({ data, category, compare, openOperations }: {
  data: HabitsReport; category: HabitCategory; compare: boolean; openOperations: OpenOperations;
}) {
  const { previous: a, current: b, frequencyEffect, checkEffect, otherEffect, diff } = category;
  const total = (before: boolean) => {
    const source = before ? "habit-previous" : "habit-current";
    return <button type="button" className="link" data-report-source={source}
      title={before ? "Показать расходы прошлого периода" : "Показать расходы выбранного периода"}
      onClick={() => openOperations({
        dateFrom: before ? data.prevFrom : data.from,
        dateTo: before ? data.prevTo : data.to,
        categoryId: category.categoryId, counted: true, types: ["expense"],
      }, source)}><M amount={before ? a.total : b.total} /></button>;
  };
  return (
    <div>
      <HabitAmountTable previous={compare ? a : undefined} current={b} total={total} currency={data.baseCurrency} />
      {compare && <p data-testid="habit-change">
        {diff === 0 ? "Расходы не изменились." : <>Потратили на <strong><M amount={Math.abs(diff)} /></strong> {diff > 0 ? "больше" : "меньше"}.</>}
        {frequencyEffect != null && checkEffect != null ? <>
          {frequencyEffect !== 0 && <> За счёт числа покупок <M amount={frequencyEffect} signed />.</>}
          {checkEffect !== 0 && <> За счёт среднего чека <M amount={checkEffect} signed />.</>}
          {b.count > 0 && checkEffect === 0 && " Средний чек тот же."}
        </> : " В прошлом периоде покупок не было."}
        {otherEffect !== 0 && <> Остальные изменения составили <M amount={otherEffect} signed />.</>}
      </p>}
      <p className="hint">Нажмите на расходы, чтобы открыть операции. Средний чек считается по покупкам в категории до возвратов. Разбитый чек и покупка на несколько месяцев учитываются один раз, в день оплаты.</p>
    </div>
  );
}

function SampleLink({ sample, source, openOperations }: {
  sample: HabitsReport["small"]; source: string; openOperations: OpenOperations;
}) {
  if (!sample.count) return <p className="muted">Таких покупок нет.</p>;
  return <button type="button" className="link habit-sample" data-report-source={source}
    onClick={() => openOperations({ paymentIds: sample.paymentIds }, source)}>
    <M amount={sample.amount} /> · {checks(sample.count)} за {sample.days} {plural(sample.days, "день", "дня", "дней")}
  </button>;
}

function SmallExpenses({ data, setLimit, openOperations }: {
  data: HabitsReport; setLimit: (v: number) => void; openOperations: OpenOperations;
}) {
  const settings = useSettings().data;
  const [draft, setDraft] = useState<string | null>(null);
  const limit = draft == null ? data.smallLimit : parseAmount(draft, data.minorUnits);
  const valid = limit != null && limit > 0;
  return (
    <div className="card">
      <h2>Мелкие траты</h2>
      <p>Все чеки до <M amount={data.smallLimit} /> включительно, до возвратов</p>
      <SampleLink sample={data.small} source="habit-small" openOperations={openOperations} />
      {settings && settings.hide_amounts !== "1" && <form className="habit-control" onSubmit={e => {
        e.preventDefault();
        if (valid) { setLimit(limit); setDraft(null); }
      }}>
        <label>Порог, {data.baseCurrency}
          <input inputMode="decimal" value={draft ?? amountToInput(data.smallLimit, data.minorUnits)}
            onChange={e => setDraft(e.target.value)} aria-invalid={!valid} />
        </label>
        <button className="btn" type="submit" disabled={!valid || limit === data.smallLimit}>Пересчитать</button>
        {!valid && <span className="error" role="alert">Укажите сумму больше нуля.</span>}
      </form>}
    </div>
  );
}

function Recurring({ data, openOperations }: { data: HabitsReport; openOperations: OpenOperations }) {
  return (
    <div className="card">
      <h2>Проверить подписки</h2>
      {data.priceRises.length || data.subscriptions.length ? (
        <ul>
          {data.priceRises.map(p => {
            const source = `habit-rise-${p.transactionId}`;
            const currency = { symbol: p.currencySymbol, minorUnits: p.minorUnits };
            return <li key={source}>
              <button type="button" className="link" data-report-source={source} onClick={() => openOperations({ paymentIds: [p.transactionId] }, source)}>{p.payee}</button>
              <span><Money amount={p.oldAmount} {...currency} /> → <Money amount={p.newAmount} {...currency} /></span>
              <small className="muted">Платёж {SUB_PERIODS[p.period]} вырос {formatDate(p.date)}</small>
            </li>;
          })}
          {data.subscriptions.map(s => {
            const source = `habit-series-${s.currencyCode}-${s.key}`;
            return <li key={source}>
              <button type="button" className="link" data-report-source={source} onClick={() => openOperations({ paymentIds: s.paymentIds }, source)}>{s.payee}</button>
              <span><Money amount={s.amount} currencyCode={s.currencyCode} symbol={s.currencySymbol} minorUnits={s.minorUnits} /> {SUB_PERIODS[s.period]}</span>
              <small className="muted">{s.count} {plural(s.count, "платёж", "платежа", "платежей")} в найденной серии · последний {formatDate(s.lastDate)}</small>
            </li>;
          })}
        </ul>
      ) : <p className="muted">Регулярных платежей с покупкой в этом периоде не найдено.</p>}
      <p className="hint">Похожие списания могут оказаться подписками. Проверьте, какими сервисами вы ещё пользуетесь.</p>
    </div>
  );
}
