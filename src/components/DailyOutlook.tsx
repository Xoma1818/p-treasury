import { useState } from "react";
import { createPortal } from "react-dom";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Bell, ChevronRight, TrendingUp } from "lucide-react";
import { api, type Goal } from "../lib/api";
import { addDays, formatDate, today } from "../lib/dates";
import { coverageStatus, type Digest, type PaceReceipt, type SpendingPace } from "../lib/guidance";
import { amountToInput, formatMoney, parseAmount } from "../lib/money";
import { useSettings } from "../lib/queries";
import { useUi } from "../lib/store";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { Modal, ErrorText } from "./Modal";
import { AmountInput, Field } from "./Fields";
import { BaseMoney } from "./Money";
import "./guidance.css";

type View = "pace" | "alerts" | "week";
const views: [View, string][] = [["alerts", "Уведомления"], ["week", "Итоги недели"], ["pace", "Темп трат"]];
const useCoverage = (date: string) => useQuery({
  queryKey: ["guidance", "coverage", currentBudgetGeneration(), date], queryFn: api.accountCoverage, staleTime: 60_000,
});

export function DailyOutlook({ date }: { date: string }) {
  const [dialog, open] = useState<View | null>(null);
  const rows = useCoverage(date);
  const status = rows.data && !rows.isError ? coverageStatus(rows.data) : null;
  return <div className="outlook-bar">
    <button type="button" onClick={() => open("pace")} data-testid="outlook-open" aria-haspopup="dialog">
      <TrendingUp size={16}/>Если тратить как обычно<ChevronRight size={14}/>
    </button>
    <button type="button" onClick={() => open("alerts")} data-testid="alerts-open" aria-haspopup="dialog">
      <Bell size={15}/><span data-coverage={status?.kind}>{status?.text ?? "Проверить актуальность"}</span>
    </button>
    {dialog && createPortal(<GuidancePanel initial={dialog} onClose={() => open(null)}/>, document.body)}
  </div>;
}

export function GuidancePanel({ initial = "alerts", onClose }: { initial?: View; onClose: () => void }) {
  const [view, setView] = useState(initial);
  const [saving, setSaving] = useState(false);
  const date = today();
  const settings = useSettings().data;
  const visible = settings?.hide_amounts === "0";
  const digest = useQuery({ queryKey: ["guidance", "digest", currentBudgetGeneration(), date], queryFn: api.weeklyDigest,
    enabled: view !== "pace" && visible, staleTime: 60_000 });
  return <Modal title="Уведомления и итоги" onClose={onClose} wide dismissDisabled={saving}>
    <div className="guidance" data-testid="guidance">
      <div className="guide-tabs" role="group" aria-label="Что посмотреть">
        {views.map(([key, title]) => <button key={key} type="button" data-testid={"guide-" + key} className="btn"
          aria-pressed={key === view} disabled={saving} onClick={() => setView(key)}>{title}</button>)}
      </div>
      {!visible ? <p>Показ финансовой сводки отключён, пока скрыты суммы.</p>
        : view === "pace" ? <Pace key={currentBudgetGeneration() + ":" + date} date={date} />
        : <>
          {view === "alerts" && <Coverage date={date} onClose={onClose} />}
          {digest.isError ? <p role="alert">Не удалось загрузить итоги. <button className="link" onClick={() => void digest.refetch()}>Повторить</button></p>
            : !digest.data ? <p role="status">Собираем итоги…</p>
            : view === "week" ? <Week data={digest.data} date={date} setSaving={setSaving} refreshing={digest.isFetching} />
            : <Alerts data={digest.data} onClose={onClose} />}
        </>}
    </div>
  </Modal>;
}

function Pace({ date }: { date: string }) {
  const [excluded, setExcluded] = useState<string[] | null>(null);
  const baseKey = ["guidance", "pace", currentBudgetGeneration(), date];
  const query = useQuery({
    queryKey: excluded ? [...baseKey, excluded] : baseKey,
    queryFn: () => api.dailyOutlook(excluded ?? undefined),
    placeholderData: keepPreviousData,
    gcTime: 0,
  });
  if (query.isError) return <p role="alert">Не удалось рассчитать темп. <button className="link" onClick={() => void query.refetch()}>Повторить</button></p>;
  if (!query.data) return <p role="status">Смотрим последние четыре недели…</p>;
  const { currency, from, until, pace, reason, candidates, comparison } = query.data;
  const context = { currency, date, until };
  return <section className="guide-card" data-testid="pace-projection">
    <h3>Если тратить как обычно</h3>
    {pace ? <>
      <div className="guide-grid">
        <div className="pace-figures">
          {excluded && <h4>Обычный темп</h4>}
          <Projection {...context} pace={pace} />
        </div>
        {excluded && <div className="pace-figures guide-highlight" aria-live="polite" data-testid="pace-comparison">
          <h4>Без выбранных покупок</h4>
          {query.isFetching ? <p role="status">Считаем…</p> : !comparison
            ? <p>Отметьте разовые покупки для сравнения.</p>
            : comparison.pace ? <>
              <Projection {...context} pace={comparison.pace}/>
              <p className="hint">Из расчёта за 28 дней убрали <BaseMoney amount={comparison.removed} currencyCode={currency} wholeUnits={false}/>.</p>
            </> : <p className="warn">{comparison.reason}</p>}
        </div>}
      </div>
      <div className="guide-row">
        <button type="button" className="btn" aria-expanded={!!excluded} data-testid="pace-open-receipts"
          onClick={() => setExcluded(excluded ? null : [])}>{excluded ? "Завершить сравнение" : "Без разовых покупок"}</button>
        {!!excluded?.length && <button type="button" className="link" data-testid="pace-reset" onClick={() => setExcluded([])}>
          Сбросить выбор ({excluded.length})
        </button>}
      </div>
      {excluded && <ReceiptPicker receipts={candidates} currency={currency} busy={query.isFetching} selected={excluded} onChange={setExcluded} />}
    </> : <p>{reason}</p>}
    <p className="hint">Оценка по покупкам за 28 дней с {formatDate(from)} по {formatDate(addDays(date, -1))}. Учитываем возвраты.
      Переводы, долги и связанные с расписанием платежи в среднее не входят. Ближайшие платежи и резервы уже в прогнозе.
      Сегодня оставляем деньги на платежи до зачисления доходов. Из обычных трат вычитаем уже сделанные покупки. Пропуски в истории и крупные разовые покупки влияют на оценку.</p>
  </section>;
}

function Projection({ date, until, currency, pace }: { date: string; until: string; currency: string; pace: SpendingPace }) {
  const money = (amount: number) => <BaseMoney amount={amount} currencyCode={currency} wholeUnits={false} />;
  return <>
    <div className="guide-row"><span>В среднем за день</span><strong>{money(pace.average)}</strong></div>
    <div className="guide-row"><span>Свободно к концу дня {formatDate(addDays(until, -1))}</span><strong>{money(pace.projected)}</strong></div>
    {pace.firstGap ? <>
      <p className="warn">{pace.firstGap === date ? "Сегодня до ожидаемых поступлений" : formatDate(pace.firstGap)} может не хватить {money(pace.firstGapAmount)}.</p>
      <p>{pace.reduceBy > pace.average ? "Даже без новых покупок нужно проверить ближайшие платежи и резервы."
        : <>Чтобы сохранить запас до конца срока, сократите привычные расходы на {money(pace.reduceBy)} в день.</>}</p>
    </> : <p className="ok-text">По этому сценарию общей суммы хватит до конца срока.</p>}
  </>;
}

const pageSize = 20;

function ReceiptPicker({ receipts, currency, busy, selected, onChange }: {
  receipts: PaceReceipt[]; currency: string; busy: boolean; selected: string[]; onChange: (selection: string[]) => void;
}) {
  const [filter, search] = useState("");
  const [limit, show] = useState(pageSize);
  const term = filter.trim().toLocaleLowerCase();
  const matches = term ? receipts.filter(r =>
    [r.title, r.account, formatDate(r.date)].some(s => s.toLocaleLowerCase().includes(term))) : receipts;
  const marked = new Set(selected);
  return <>
    <p className="hint">Выбор влияет только на эту примерку. Остатки, журнал и бюджет сохранятся. Суммы чеков учитывают возвраты за те же 28 дней.
      {receipts.some(r => r.suggested) && " Метка «Крупная» означает, что сумма больше трёх медианных чеков."}</p>
    {receipts.length > 0 && <input type="search" aria-label="Найти покупку" placeholder="Название, счёт или дата"
      value={filter} onChange={e => { search(e.target.value); show(pageSize); }} />}
    {!busy && !matches.length && <p role="status">{term ? "Покупки не найдены." : "Нет покупок для сравнения."}</p>}
    <div className="pace-receipts" role="group" aria-label="Не учитывать в прогнозе" data-testid="pace-receipts">
      {matches.slice(0, limit).map(r => <label key={r.id} className="pace-receipt">
        <input type="checkbox" checked={marked.has(r.id)} onChange={e =>
          onChange(e.target.checked ? [...selected, r.id] : selected.filter(id => id !== r.id))} />
        <span>{r.title} {r.suggested && <strong className="pace-large">Крупная</strong>}
          <small>{formatDate(r.date)} · {r.account}
            {r.returned > 0 && <> · Возврат <BaseMoney currencyCode={currency} amount={r.returned} wholeUnits={false} /></>}
          </small>
        </span>
        <BaseMoney currencyCode={currency} amount={r.amount} wholeUnits={false} />
      </label>)}
      {matches.length > limit && <button type="button" className="link" onClick={() => show(limit + pageSize)}>Показать ещё</button>}
    </div>
  </>;
}

function Coverage({ date, onClose }: { date: string; onClose: () => void }) {
  const rows = useCoverage(date);
  const open = useUi(s => s.openReconciliation);
  return <section className="guide-card">
    <h3>Актуальность счетов</h3>
    <p className="hint">Дата последней операции из выписки может отличаться от даты сверки с банком.</p>
    {rows.isError ? <button className="link" onClick={() => void rows.refetch()}>Повторить проверку</button>
      : rows.data?.length === 0 ? <p>Нет открытых счетов.</p>
      : rows.data?.map(row => <div className="guide-row" key={row.accountId}>
        <div><strong>{row.name}</strong>
          <div className="hint">{row.lastDate ? "Выписка · последняя операция " + formatDate(row.lastDate) : "Нет операций из банковской выписки"}</div>
          <div data-coverage={coverageStatus([row]).kind}>{row.stale ? "После сверки изменились операции" : row.checked ? "Сверено на " + formatDate(row.checked) : "Остаток ещё не подтверждён"}</div>
        </div>
        <button className="link" onClick={() => { onClose(); open(row.accountId); }}>Сверить</button>
      </div>)}
  </section>;
}

function Alerts({ data, onClose }: { data: Digest; onClose: () => void }) {
  const ui = useUi();
  return <>
    <section className="guide-card"><h3>Платежи на семь дней</h3>
      <p className="hint">По {formatDate(data.nextEnd)} включительно, по счетам прогноза.</p>
      {data.missing.length > 0 && <p className="warn">Расчёты неполны. Нет курса для {data.missing.join(", ")}.</p>}
      {data.payments.map((p, i) => <div key={i} className="guide-row"><span>{formatDate(p.date)} · {p.title}</span><BaseMoney amount={p.amount} currencyCode={data.currency}/></div>)}
      {!data.payments.length && !data.missing.length && <p>Предстоящих списаний нет.</p>}
      <button className="link" onClick={() => { onClose(); ui.go("calendar"); }}>Открыть календарь</button>
    </section>
    <section className="guide-card"><h3>Стоит проверить за прошлую неделю</h3>
      {data.truncated && <p className="hint">Показаны первые 40 предупреждений за неделю.</p>}
      {!data.unusual.length && <p>Среди проверенных операций нет новых предупреждений.</p>}
      {data.unusual.map(r => <div key={r.key} className="guide-row">
        <span>{formatDate(r.date)} · {r.title}<small>{r.detail}</small></span>
        <button className="link" onClick={() => { onClose(); ui.showTransactions({ paymentIds: r.paymentIds }); }}>Открыть</button>
      </div>)}
    </section>
  </>;
}

type WeekProps = { data: Digest; date: string; setSaving: (busy: boolean) => void; refreshing: boolean };
function Week(props: WeekProps) {
  const { data } = props;
  const { week, growth, suggested } = data;
  const money = (amount: number, signed = false) => <BaseMoney amount={amount} currencyCode={data.currency} wholeUnits={false} signed={signed}/>;
  return <>
    <section className="guide-card" data-testid="digest-week">
      <h3>{formatDate(week.from)} — {formatDate(week.to)}</h3>
      {!!data.missing.length && <p className="warn">Итоги неполны. Нет курса для {data.missing.join(", ")}.</p>}
      <div className="guide-row">Доходы {money(week.income)}</div>
      <div className="guide-row">Траты по дате списания {money(week.expense)}</div>
      <div className="guide-row">Взносы в цели за вычетом изъятий {money(data.contributions, true)}</div>
      {week.topCategory && <p>Больше всего ушло на «{week.topCategory}» · {money(week.topAmount)}</p>}
      <p className="hint">Взносы включают ручные отметки и резервы. Переводы на привязанные счета сюда не входят.</p>
      {!data.comparable && <p className="hint">Пока недостаточно данных для сравнения двух полных недель.</p>}
      {data.comparable && <div className="guide-row">Расходы неделей ранее {money(week.prevExpense)}</div>}
      {growth && <div className="guide-highlight">
        <strong>С учётом бюджетных долей больше всего выросли траты на «{growth.name}» · {money(growth.diff, true)}</strong>
        <p>Покупок за неделю {growth.current.count}, раньше {growth.previous.count}.</p>
        {growth.frequencyEffect != null && growth.checkEffect != null && <p>Влияние частоты {money(growth.frequencyEffect, true)}, среднего чека {money(growth.checkEffect, true)}.</p>}
        {growth.otherEffect !== 0 && <p>Возвраты, проценты и распределение {money(growth.otherEffect, true)}.</p>}
      </div>}
      <p className="hint">Необычных операций · {data.unusual.length}{data.truncated && "+"}. Платежей на ближайшие семь дней · {data.payments.length}. Подробности во вкладке «Уведомления».</p>
    </section>
    {suggested?.saving != null && <section className="guide-card"><h3>Идея для накоплений</h3>
      <p>За неделю в категории «{suggested.name}» было {suggested.current.count} покупок.
        Одна покупка реже при том же среднем чеке могла бы освободить {money(suggested.saving)}.</p>
      <p className="hint">Это примерная экономия. Отмечайте только ту сумму, которую действительно отложили.</p>
      <GoalChoice {...props} suggestion={suggested.saving} />
    </section>}
  </>;
}

function goalLabel(goal: Goal) {
  const target = formatMoney(goal.target, goal.currencySymbol, goal.minorUnits, false);
  const due = goal.deadline ? "до " + formatDate(goal.deadline) : "без срока";
  return [goal.name, target, due, goal.reserve ? goal.accountName : null].filter(Boolean).join(" · ");
}

function GoalChoice({ data, date, setSaving, suggestion, refreshing }: WeekProps & { suggestion: number }) {
  const [generation] = useState(currentBudgetGeneration);
  const goals = useQuery({ queryKey: ["guidance", "goals", generation, date], queryFn: api.listGoals });
  const [draft, setDraft] = useState({ id: "", text: "" });
  const [approval, approve] = useState<{ goal: Goal; amount: number } | null>(null);
  const [recorded, record] = useState(false);
  const available = goals.data?.filter(g => g.currencyCode === data.currency && (!g.accountId || g.reserve) && g.remaining > 0) ?? [];
  const goal = available.find(g => g.id === draft.id);
  const amount = goal && parseAmount(draft.text, goal.minorUnits);
  const ready = !!goal && amount != null && amount > 0 && amount <= goal.remaining && !goals.isFetching && !goals.isError && !refreshing;
  const save = useAction(async (selected: Goal, value: number) => {
    setSaving(true);
    try {
      await withBudgetWrite(generation, () => api.goalDeposit(selected.id, date, value));
    } finally { setSaving(false); }
  }, () => { record(true); approve(null); }, { singleSubmit: true });
  if (recorded) return <p role="status" className="ok-text">Взнос отмечен в цели.</p>;
  if (goals.isError) return <p role="alert">Цели недоступны.</p>;
  if (!goals.data) return <p role="status">Загружаем цели…</p>;
  if (!available.length) return <p className="hint">Чтобы отметить взнос, добавьте ручную цель или резерв в основной валюте в «Бюджете».</p>;
  return <div className="guide-choice">
    <Field label="Куда отложить">{id => <select id={id} disabled={save.busy} value={draft.id} data-testid="digest-goal"
      onChange={e => { const g = available.find(g => g.id === e.target.value); approve(null);
        setDraft({ id: g?.id ?? "", text: g ? amountToInput(Math.min(suggestion, g.remaining), g.minorUnits) : "" }); }}>
      <option value="">Выбрать цель</option>{available.map(g => <option value={g.id} key={g.id}>{goalLabel(g)}</option>)}
    </select>}</Field>
    {goal && <>
      <Field label="Фактически отложили">{id => <AmountInput id={id} name="weeklyGoalAmount" minorUnits={goal.minorUnits} value={draft.text} disabled={save.busy}
        onChange={text => { approve(null); setDraft({ ...draft, text }); }} />}</Field>
      <p className="hint">{goal.reserve ? "Резерв уменьшит свободную сумму на счёте «" + goal.accountName + "»." : "Ручная отметка изменит только прогресс цели."} Деньги между счетами не перемещаются.</p>
      <p>До цели осталось <BaseMoney amount={goal.remaining} currencyCode={data.currency} wholeUnits={false}/></p>
      {approval && ready && approval.goal === goal && amount === approval.amount
        ? <div className="guide-highlight"><p>Отметить <BaseMoney amount={amount} currencyCode={data.currency} wholeUnits={false}/> в цели «{goalLabel(goal)}» за {formatDate(date)}?</p>
          <button type="button" className="btn primary" data-testid="digest-confirm" disabled={save.busy} onClick={() => save.run(goal, approval.amount)}>Подтвердить взнос</button>
          <button type="button" className="link" disabled={save.busy} onClick={() => approve(null)}>Отмена</button>
        </div>
        : <button type="button" className="btn" disabled={!ready || save.busy} onClick={() => ready && approve({ goal, amount })}>Проверить взнос</button>}
      <ErrorText error={save.error} />
    </>}
  </div>;
}
