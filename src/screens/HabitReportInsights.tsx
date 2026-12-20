import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { RepeatPayment } from "../components/CardComparison";
import { CategoryMark } from "../components/CategoryMark";
import { GuidancePanel } from "../components/DailyOutlook";
import { plural } from "../components/Dashboard";
import { BaseMoney as M, Money } from "../components/Money";
import { Modal } from "../components/Modal";
import { ReminderForm } from "../components/Reminders";
import { useRepeatPlan } from "../components/TxnRepeatPlan";
import { api, SUB_PERIODS, type Reminder, type Subscription } from "../lib/api";
import { addDays, formatDate } from "../lib/dates";
import { habitExpenses, type CalendarReview, type ChangeEffect, type HabitCategory, type HabitsReport } from "../lib/habits";
import { useUi, type TxnJump } from "../lib/store";

type OpenOperations = (filter: TxnJump, source: string) => void;

function reason({ kind, amount }: ChangeEffect) {
  const more = amount > 0;
  switch (kind) {
    case "frequency": return more ? "Больше покупок" : "Меньше покупок";
    case "average": return more ? "Выше средний чек" : "Ниже средний чек";
    case "purchases": return "Покупки только в этом периоде";
    case "refunds": return more ? "Меньше возвратов" : "Больше возвратов";
    case "interest": return more ? "Больше процентов по долгам" : "Меньше процентов по долгам";
    case "allocation": return "Распределение по месяцам";
  }
}

export function HabitHighlights({ data, current, select, openOperations }: {
  data: HabitsReport; current: HabitCategory; select: (id: string) => void; openOperations: OpenOperations;
}) {
  if (data.change == null) return null;
  const first = data.categories[0];
  const last = data.categories[data.categories.length - 1];
  const main = (category: HabitCategory, heading: string) => {
    const leading = category.effects.find(e => Math.sign(e.amount) === Math.sign(category.diff));
    return <button type="button" className="habit-highlight" aria-pressed={current === category}
      onClick={() => select(category.categoryId)}>
      <span className="muted">{heading}</span>
      <strong><CategoryMark id={category.categoryId} /> {category.name}
        <M currencyCode={data.baseCurrency} wholeUnits={false} amount={category.diff} signed /></strong>
      {leading && <span>{reason(leading)}</span>}
    </button>;
  };
  return <div className="habit-highlights" data-testid="habit-highlights">
    <div className="habit-highlight">
      <span className="muted">Изменение расходов по всем категориям</span>
      <strong><M currencyCode={data.baseCurrency} amount={data.change} wholeUnits={false} signed /></strong>
      <div className="habit-periods">
        {([true, false] as const).map(before => {
          const source = before ? "habit-all-previous" : "habit-all-current";
          return <button key={source} type="button" className="link" data-report-source={source}
            onClick={() => openOperations(habitExpenses(data, before), source)}>
            {before ? "Прошлый период" : "Выбранный период"}
          </button>;
        })}
      </div>
    </div>
    {first?.diff > 0 && main(first, "Больше всего выросли")}
    {last?.diff < 0 && main(last, "Больше всего снизились")}
  </div>;
}

export function HabitBreakdown({ category, currency }: { category: HabitCategory; currency: string }) {
  const { diff, effects } = category;
  return <div className="habit-breakdown" data-testid="habit-change" aria-live="polite">
    <p>{diff === 0 ? "Расходы не изменились." : <>По записям расходы {diff > 0 ? "выросли" : "снизились"} на{" "}
      <strong><M amount={Math.abs(diff)} wholeUnits={false} currencyCode={currency} /></strong>.</>}</p>
    {effects.length > 0 && <ul aria-label="Что повлияло на разницу">
      {effects.map(effect => <li key={effect.kind}>
        <span>{reason(effect)}</span>
        <M amount={effect.amount} wholeUnits={false} signed currencyCode={currency} />
      </li>)}
    </ul>}
    {effects.some(e => e.kind === "frequency") && <p className="hint">
      Вклад числа покупок рассчитан по прежнему среднему чеку. Изменение самого чека учитывает и курсы валют.
    </p>}
  </div>;
}

/** Оценка на сегодня не пересчитывается по выбранным датам отчёта. */
export function HabitPace({ date, generation }: { date: string; generation: number }) {
  const [open, setOpen] = useState(false);
  const query = useQuery({
    queryKey: ["guidance", "pace", generation, date],
    queryFn: () => api.dailyOutlook(),
    gcTime: 0,
  });
  const panel = open && createPortal(<GuidancePanel initial="pace" onClose={() => setOpen(false)} />, document.body);
  if (query.isError) return <><p className="error" role="alert">Не удалось проверить темп трат.{" "}
    <button className="link" type="button" disabled={query.isFetching} onClick={() => void query.refetch()}>Повторить</button>
  </p>{panel}</>;
  if (!query.data) return <p className="hint" role="status">Проверяем темп трат…</p>;
  const { pace, until, currency, reason: unavailable } = query.data;
  return <section className="card habit-pace" data-testid="habit-pace">
    <div>
      <h2>Если сохранить темп трат</h2>
      {pace ? <p className={pace.firstGap ? "warn" : undefined}>
        {pace.firstGap ? <>
          {pace.firstGap === date ? "Сегодня до поступлений" : formatDate(pace.firstGap)} может не хватить{" "}
          <strong><M amount={pace.firstGapAmount} currencyCode={currency} wholeUnits={false} /></strong>.
        </> : <>По прогнозу денег хватит по {formatDate(addDays(until, -1))} включительно.</>}
      </p> : <p>{unavailable}</p>}
      <p className="hint">Оценка на сегодня по покупкам за последние 28 дней. Ближайшие платежи и резервы уже учтены.</p>
    </div>
    <button type="button" className="btn small" aria-haspopup="dialog" onClick={() => setOpen(true)}>
      Проверить прогноз
    </button>
    {panel}
  </section>;
}

function reviewText(review: CalendarReview) {
  const date = formatDate(review.date);
  switch (review.status) {
    case "missing": return "Нет в календаре · ожидаем " + date;
    case "similar": return "Есть похожий платёж · " + date;
    case "paid": return "Уже списано · " + date;
    case "scheduled": return "Уже в календаре · " + date;
    case "linked": return "В связанном расписании · " + date;
  }
}

function LinkedPlanDialog({ source, id, onClose }: { source: string; id: string; onClose: () => void }) {
  const [existing, setExisting] = useState<Reminder>();
  const plan = useRepeatPlan(existing ? undefined : source);
  useEffect(() => {
    if (!plan.isFetching && !plan.isError && plan.data?.id === id) setExisting(plan.data);
  }, [plan.isFetching, plan.isError, plan.data, id]);
  if (existing) return <ReminderForm reminder={existing} onClose={onClose} />;
  // При удалении или смене старой привязки не открываем создание новой серии.
  return <Modal title="Проверить расписание" onClose={onClose}>
    {plan.isError ? <p role="alert">Не удалось открыть расписание.{" "}
      <button type="button" className="link" disabled={plan.isFetching} onClick={() => void plan.refetch()}>Повторить</button></p>
      : !plan.isFetching && plan.data?.id !== id
        ? <p role="alert">Связь с расписанием изменилась. Откройте отчёт заново.</p>
        : <p role="status">Проверяем расписание…</p>}
  </Modal>;
}

function SeriesPayment({ subscription: s, review, rise, openOperations }: {
  subscription: Subscription; review?: CalendarReview; rise?: HabitsReport["priceRises"][number]; openOperations: OpenOperations;
}) {
  const calendar = useUi(state => state.openCalendarDay);
  const [repeat, setRepeat] = useState<CalendarReview | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const details = useRef<HTMLButtonElement>(null);
  const source = "habit-series-" + s.paymentIds[s.paymentIds.length - 1];
  const riseSource = "habit-rise-" + rise?.transactionId;
  const money = (amount: number) => <Money amount={amount} currencyCode={s.currencyCode} symbol={s.currencySymbol} minorUnits={s.minorUnits} />;
  const close = () => {
    setRepeat(null);
    if (!trigger.current) requestAnimationFrame(() => details.current?.focus());
  };
  return <li>
    <button type="button" ref={details} className="link" data-report-source={source} title="Все операции этой серии"
      onClick={() => openOperations({ paymentIds: s.paymentIds }, source)}>{s.payee}</button>
    <span>{rise && <>{money(rise.oldAmount)} → </>}{money(s.amount)} {SUB_PERIODS[s.period]}</span>
    <small className="muted">{s.count} {plural(s.count, "платёж", "платежа", "платежей")} в серии · последний {formatDate(s.lastDate)}</small>
    {rise && <button type="button" className="link" data-report-source={riseSource}
      onClick={() => openOperations({ paymentIds: [rise.transactionId] }, riseSource)}>
      Платёж с новой ценой · {formatDate(rise.date)}
    </button>}
    {review && <div className="habit-calendar" data-testid={"habit-repeat-" + review.status}>
      <span>{reviewText(review)}</span>
      <button className="link" type="button" onClick={() => calendar(review.date)}>
        Открыть день
      </button>
      {review.plan && review.status === "missing" && <small className="muted">
        {!review.plan.active ? "Связанное расписание выключено."
          : !review.plan.nextAt ? "Связанное расписание завершено."
          : "Следующий платёж по расписанию · " + formatDate(review.plan.nextAt.slice(0, 10))}
      </small>}
      {(review.plan || review.repeatSource) && <button type="button" ref={trigger} className="link" aria-haspopup="dialog"
        onClick={() => setRepeat(review)}>{review.plan ? "Проверить расписание" : "Запланировать повтор"}</button>}
    </div>}
    {repeat && createPortal(repeat.plan
      ? <LinkedPlanDialog id={repeat.plan.id} source={repeat.paymentId} onClose={close} />
      : <RepeatPayment payment={{
        payee: s.payee, date: repeat.date, period: s.period, repeatSource: repeat.repeatSource,
      }} onClose={close} />, document.body)}
  </li>;
}

export function HabitRecurring({ data, openOperations, current }: {
  data: HabitsReport; openOperations: OpenOperations; current: boolean;
}) {
  const calendar = new Map(data.calendar.map(item => [item.paymentId, item]));
  const rises = new Map(data.priceRises.map(item => [item.transactionId, item]));
  const review = (s: Subscription) => calendar.get(s.paymentIds[s.paymentIds.length - 1]);
  const missing = data.calendar.filter(item => item.status === "missing");
  const items = [...data.subscriptions].sort((a, b) =>
    Number(review(b)?.status === "missing") - Number(review(a)?.status === "missing") || a.nextDate.localeCompare(b.nextDate));
  return (
    <div className="card">
      <h2>Проверить подписки</h2>
      {current && missing.length > 0 && <p className="hint">Ожидаемых списаний вне календаря — {missing.length}. Прогноз и остатки не менялись.</p>}
      {current && items.length > 0 && <p className="hint">Проверяем активные серии на сегодня и подорожания за выбранный период.</p>}
      {items.length > 0 ? (
        <ul>
          {items.map(s => {
            const last = s.paymentIds[s.paymentIds.length - 1];
            return <SeriesPayment key={last} subscription={s} review={calendar.get(last)} rise={rises.get(last)} openOperations={openOperations} />;
          })}
        </ul>
      ) : <p className="muted">Регулярных платежей не найдено.</p>}
      <p className="hint">Название открывает все платежи серии. Платёж с новой ценой можно открыть отдельно. Проверьте сумму и дату перед сохранением повтора.</p>
    </div>
  );
}
