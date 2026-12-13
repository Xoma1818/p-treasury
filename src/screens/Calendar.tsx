import { useQuery } from "@tanstack/react-query";
import { useModules } from "../lib/modules";
import { useLayoutEffect, useRef, useState, type MouseEvent, type RefObject } from "react";
import { Bell, BellOff, Check, ChevronLeft, ChevronRight, Clock, Link2, Timer, X } from "lucide-react";
import { ErrorText } from "../components/Modal";
import { BaseMoney, Money } from "../components/Money";
import { NotesBlock } from "../components/Notes";
import { leadText, OccurrenceItem, parseLead, ReminderForm } from "../components/Reminders";
import { TxnTable } from "../components/TxnTable";
import { calendarTxn } from "../lib/directDrag";
import { useMoveNotice } from "../components/MoveNotice";
import { HabitsCard } from "../components/Habits";
import { api, REPEATS, type CalendarDay, type CalendarMonth, type Reminder } from "../lib/api";
import { addDays, formatDate, formatDateTime, monthTitle, nowLocal, shiftMonth, today, weekdays, weekStart } from "../lib/dates";
import { CAL_LAYERS, saveFine, useFine, weekdayIndex, type CalLayers } from "../lib/fine";
import { useUi } from "../lib/store";
import { useAction } from "../lib/useAction";
import { ScreenTitle } from "../components/SectionIcon";
import { goalText, monthLine } from "../lib/forecast";
import { heatWeeks } from "../lib/heat";
import { formatMoney } from "../lib/money";
import { useDefaultForecast, useSettings } from "../lib/queries";
import { occurrenceStatus } from "../lib/occurrenceStatus";
import "./secondaryScreens.css";

type Tab = "month" | "week" | "year" | "reminders";
type SelectDay = (date: string, event: MouseEvent<HTMLButtonElement>) => void;

/** Раздел «Календарь»: месяц, неделя, список напоминаний; день открывает свою панель. */
export function Calendar() {
  const jump = useUi(s => s.calendarJump);
  const [tab, setTab] = useState<Tab>("month");
  const [month, setMonth] = useState((jump ?? today()).slice(0, 7));
  const [selected, setSelected] = useState<string | null>(jump);
  const [reminderDate, setReminderDate] = useState<string | null>(null);
  const dayTrigger = useRef<HTMLButtonElement>(null);
  const dayHeading = useRef<HTMLHeadingElement>(null);
  useLayoutEffect(() => {
    if (!jump) return;
    dayHeading.current?.focus();
    useUi.setState({ calendarJump: null });
  }, [jump]);
  const selectDay: SelectDay = (date, event) => {
    dayTrigger.current = event.currentTarget;
    setSelected(date);
    if (event.detail === 0) requestAnimationFrame(() => dayHeading.current?.focus());
  };
  const closeDay = () => {
    // У перехода с Главной нет кнопки-источника внутри календаря.
    const origin = dayTrigger.current?.isConnected ? dayTrigger.current
      : document.querySelector<HTMLButtonElement>('.cal-cell[aria-pressed="true"]')
        ?? document.querySelector<HTMLButtonElement>('.cal-tabs [aria-selected="true"]');
    setSelected(null);
    origin?.focus();
  };

  return (
    <section className="screen wide secondary-screen calendar-screen">
      <div className="screen-head">
        <ScreenTitle id="calendar" />
        <div className="btn-group">
          <button className="btn primary" onClick={() => setReminderDate(selected ?? today())}>
            + Напоминание
          </button>
        </div>
      </div>
      <div className="tabs fit cal-tabs secondary-screen-tabs motion-segments" role="tablist" aria-label="Режим календаря">
        {(
          [
            ["month", "Месяц"],
            ["week", "Неделя"],
            ["year", "Год"],
            ["reminders", "Напоминания"],
          ] as [Tab, string][]
        ).map(([t, label]) => (
          <button key={t} role="tab" aria-selected={tab === t} className={tab === t ? "tab active" : "tab"} onClick={() => setTab(t)}>
            {label}
          </button>
        ))}
      </div>
      <div className="calendar-workspace">
        <div className="calendar-period">
          {tab === "month" && <MonthView month={month} setMonth={setMonth} selected={selected} select={selectDay} />}
          {tab === "week" && <WeekView start={weekStart(selected ?? today())} select={selectDay} selected={selected} />}
          {tab === "year" && <YearView selected={selected} select={selectDay} />}
          {tab === "reminders" && <RemindersView />}
        </div>
        {selected && tab !== "reminders" && <DayPanel date={selected} canDrag={tab === "month"} heading={dayHeading} onClose={closeDay} onReminder={() => setReminderDate(selected)} />}
      </div>
      {reminderDate && <ReminderForm date={reminderDate} onClose={() => setReminderDate(null)} />}
    </section>
  );
}

/** Р6: какие слои видны в днях; переключатели сохраняются в настройках вида. */
function LayerToggles() {
  const f = useFine();
  return (
    <div className="tabs small cal-layers" role="group" aria-label="Что показывать в днях" data-testid="cal-layers">
      {CAL_LAYERS.map(({ key, label }) => (
        <button
          key={key}
          type="button"
          className={f.layers[key] ? "tab active" : "tab"}
          aria-pressed={f.layers[key]}
          data-testid={`cal-layer-${key}`}
          onClick={() => saveFine({ ...f, layers: { ...f.layers, [key]: !f.layers[key] } })}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

/** Р6: остаток на конец дня — запрашивается, только когда слой включён. */
function useBalances(from: string, to: string, on: boolean) {
  const q = useQuery({ queryKey: ["calendar", "balances", from, to], queryFn: () => api.calendarBalances(from, to), enabled: on });
  return on ? new Map((q.data ?? []).map((b) => [b.date, b.balance])) : null;
}

const statusIcons = { planned: Bell, overdue: Timer, snoozed: Clock, done: Check, linked: Link2, dismissed: BellOff };

function DayChips({ day, m, layers, showAmounts, balance }: { day: CalendarDay; m: CalendarMonth; layers: CalLayers; showAmounts: boolean; balance?: number | null }) {
  const past = day.date < today();
  return (
    <span className="chips">
      {layers.income && day.income > 0 && <Money className="plus" amount={day.income} symbol={m.currencySymbol} minorUnits={m.minorUnits} signed />}
      {layers.expense && day.expense !== 0 && <span>
        {day.expense < 0 && "Возвраты "}
        <Money className={day.expense < 0 ? "plus" : "minus"} amount={-day.expense} symbol={m.currencySymbol} minorUnits={m.minorUnits} />
      </span>}
      {layers.balance && balance != null && (
        <span className="cal-balance" title="Остаток на конец дня, все счета" data-testid="cal-balance">
          = <Money amount={balance} symbol={m.currencySymbol} minorUnits={m.minorUnits} />
        </span>
      )}
      {layers.debts && day.debts.map((d) => (
        <span key={d.scheduleId} className={`chip debt ${d.status}`} data-testid="cal-debt" title={d.status === "paid" ? "оплачен" : past ? "просрочен" : "по графику"}>
          {d.direction === "lent" ? "↩ " : "⇥ "}
          {d.counterparty}
        </span>
      ))}
      {layers.reminders && day.reminders.map((r) => {
        const status = occurrenceStatus(r, nowLocal());
        const Icon = statusIcons[status.state];
        return (
          <span key={r.key.refId + r.key.scheduledAt} className={`chip reminder ${status.state}`} data-testid="cal-reminder"
            data-state={status.state} title={`${r.title} · ${status.label}`}>
            <Icon size={12} aria-hidden="true" /> {r.title}<span className="sr-only"> · {status.label}</span>
          </span>
        );
      })}
      {day.memos.length > 0 && (
        <span className="chip note" title={showAmounts ? day.memos.join("\n") : undefined} data-testid="cal-memo">
          ✎ {showAmounts ? day.memos[0] : "Есть заметка"}
          {day.memos.length > 1 && <span className="memo-more"> +{day.memos.length - 1}</span>}
        </span>
      )}
    </span>
  );
}

function Totals({ m, partial }: { m: CalendarMonth; partial?: boolean }) {
  const money = (v: number) => <Money amount={v} symbol={m.currencySymbol} minorUnits={m.minorUnits} />;
  return (
    <div className="tiles cal-totals">
      <div className="card tile" data-testid="cal-income">
        <div className="tile-label">Доходы{partial ? " за неделю" : ""}</div>
        <div className="tile-value plus">{money(m.income)}</div>
      </div>
      <div className="card tile" data-testid="cal-expense">
        <div className="tile-label">Расходы{partial ? " за неделю" : ""}</div>
        <div className="tile-value">{money(m.expense)}</div>
      </div>
      <div className="card tile" data-testid="cal-planned">
        <div className="tile-label">Ещё заплатить{partial ? "" : " до конца месяца"}</div>
        <div className="tile-value">{money(m.plannedExpense)}</div>
        <div className="hint">платежи по долгам и напоминания с суммой</div>
      </div>
      <div className="card tile" data-testid="cal-planned-income">
        <div className="tile-label">Ещё получить</div>
        <div className="tile-value plus">{money(m.plannedIncome)}</div>
      </div>
      {m.missingRates.length > 0 && <p className="hint warn">Нет курса для {m.missingRates.join(", ")}: такие суммы не вошли.</p>}
    </div>
  );
}

/** Строка прогноза над месяцем (0.19): сколько денег будет на конец месяца. */
function ForecastLine({ month }: { month: string }) {
  const f = useDefaultForecast().data;
  const settings = useSettings().data;
  const { go } = useUi();
  const line = f ? monthLine(f, month) : null;
  if (!f || !line) return null;
  return (
    <button type="button" className="card cal-forecast clickable" onClick={() => go("forecast")} title="Открыть «Взгляд вперёд»" data-testid="cal-forecast">
      <span>
        Прогноз на {formatDate(line.end)}: <b className={line.closing < 0 ? "over" : undefined}><BaseMoney amount={line.closing} /></b>
      </span>
      <span>
        за месяц <BaseMoney amount={line.change} signed />
      </span>
      {line.goals.map((g) => (
        <span key={g.id} className={g.free >= 0 ? "ok" : "over"}>
          ◆ {settings && settings.hide_amounts !== "1" ? goalText(g, f.currencySymbol, f.minorUnits) : `${g.name} к ${formatDate(g.deadline)} · сумма скрыта`}
        </span>
      ))}
    </button>
  );
}

function MonthView({ month, setMonth, selected, select }: { month: string; setMonth: (m: string) => void; selected: string | null; select: SelectDay }) {
  const modules = useModules();
  const settings = useSettings().data;
  const q = useQuery({ queryKey: ["calendar", month], queryFn: () => api.calendarMonth(month) });
  const m = q.data;
  const t = today();
  // Перетаскивание операции из панели дня на другой день.
  const move = useAction(api.moveTransaction, undefined, { singleSubmit: true });
  const notice = useMoveNotice();
  // Пустые клетки до первого числа: неделя с понедельника или воскресенья (Г12).
  const fineView = useFine();
  const lead = m ? weekdayIndex(new Date(`${month}-01T00:00`).getDay(), fineView) : 0;
  const balances = useBalances(`${month}-01`, m?.days.at(-1)?.date ?? `${month}-28`, fineView.layers.balance && !!m);
  return (
    <>
      <div className="period-nav">
        <button className="icon-btn" onClick={() => setMonth(shiftMonth(month, -1))} aria-label="Предыдущий месяц">
          <ChevronLeft size={18} strokeWidth={1.75} aria-hidden="true" />
        </button>
        <h2 data-testid="cal-title">{monthTitle(month)}</h2>
        <button className="icon-btn" onClick={() => setMonth(shiftMonth(month, 1))} aria-label="Следующий месяц">
          <ChevronRight size={18} strokeWidth={1.75} aria-hidden="true" />
        </button>
        {month !== t.slice(0, 7) && (
          <button className="link" onClick={() => setMonth(t.slice(0, 7))}>
            Сегодня
          </button>
        )}
        <span className="spacer" />
        <LayerToggles />
      </div>
      {q.error && <p className="error">{String(q.error)}</p>}
      <ForecastLine month={month} />
      {m && (
        <>
          <div className="card cal-grid" data-testid="calendar">
            {weekdays().map((w) => (
              <div key={w} className="cal-weekday">
                {w}
              </div>
            ))}
            {Array.from({ length: lead }, (_, i) => (
              <div key={`e${i}`} className="cal-cell empty" />
            ))}
            {m.days.map((d) => (
              <button type="button"
                key={d.date}
                className={["cal-cell", d.date === t && "today", d.date === selected && "selected", d.date > t && "future", d.noSpend && "no-spend"]
                  .filter(Boolean)
                  .join(" ")}
                data-testid="cal-day"
                data-date={d.date}
                aria-pressed={d.date === selected}
                onClick={(event) => select(d.date, event)}
                {...calendarTxn.target((txn) => !move.busy && txn.date === selected && txn.date !== d.date,
                  (txn) => notice.confirm(move.runAsync(txn.id, d.date), `Операция перенесена на ${formatDate(d.date)}.`))}
              >
                <span className="cal-num">
                  <span aria-hidden="true">{Number(d.date.slice(8))}</span>
                  <span className="sr-only">{formatDate(d.date)}</span>
                  {d.noSpend && (
                    <span className="no-spend-mark" title="День без трат" data-testid="no-spend">
                      <Check size={11} strokeWidth={2.5} aria-hidden />
                    </span>
                  )}
                </span>
                <DayChips day={d} m={m} layers={fineView.layers} showAmounts={!!settings && settings.hide_amounts !== "1"} balance={balances?.get(d.date)} />
              </button>
            ))}
          </div>
          <ErrorText error={move.error} />
          {notice.status}
          <Totals m={m} />
          {modules.on("habits") && <HabitsCard noSpend={m.days.filter((d) => d.noSpend).length} />}
        </>
      )}
    </>
  );
}

const MONTH_SHORT = ["янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];

/** Р7 вид «Год»: тепловая карта трат по дням, чем темнее — тем больше. День открывает свою панель. */
function YearView({ selected, select }: { selected: string | null; select: SelectDay }) {
  const [year, setYear] = useState(Number(today().slice(0, 4)));
  const q = useQuery({ queryKey: ["calendar", "year", year], queryFn: () => api.calendarYear(year) });
  const fineView = useFine();
  const h = q.data;
  const weeks = h ? heatWeeks(h.days, h.max, fineView) : [];
  const t = today();
  const settings = useSettings().data;
  const showAmounts = settings && settings.hide_amounts !== "1";
  const dayLabel = (date: string, amount: number) => {
    if (!showAmounts || !h) return formatDate(date);
    if (amount < 0) return `${formatDate(date)}: возвраты превысили расходы на ${formatMoney(-amount, h.currencySymbol, h.minorUnits)}`;
    return `${formatDate(date)}: расходы за вычетом возвратов ${formatMoney(amount, h.currencySymbol, h.minorUnits)}`;
  };
  return (
    <>
      <div className="period-nav">
        <button className="icon-btn" onClick={() => setYear(year - 1)} aria-label="Предыдущий год">
          <ChevronLeft size={18} strokeWidth={1.75} aria-hidden="true" />
        </button>
        <h2 data-testid="year-title">{year}</h2>
        <button className="icon-btn" onClick={() => setYear(year + 1)} aria-label="Следующий год">
          <ChevronRight size={18} strokeWidth={1.75} aria-hidden="true" />
        </button>
        {year !== Number(t.slice(0, 4)) && (
          <button className="link" onClick={() => setYear(Number(t.slice(0, 4)))}>
            Этот год
          </button>
        )}
      </div>
      {q.error && <p className="error">{String(q.error)}</p>}
      {h && (
        <div className="card heat-card" data-testid="year-heat">
          <div className="heat-scroll">
            <div className="heat-months" aria-hidden="true">
              {weeks.map((w, i) => {
                const first = w.find((c) => c && c.date.endsWith("-01")) ?? (i === 0 ? w.find(Boolean) : null);
                return <span key={i}>{first ? MONTH_SHORT[Number(first.date.slice(5, 7)) - 1] : ""}</span>;
              })}
            </div>
            <div className="heat-body">
              <div className="heat-weekdays" aria-hidden="true">
                {weekdays().map((w, i) => (
                  <span key={w}>{i % 2 === 0 ? w : ""}</span>
                ))}
              </div>
              <div className="heat-grid" role="grid" aria-label={`Траты по дням, ${year}`}>
                {weeks.map((w, i) => (
                  <div key={i} className="heat-week" role="row">
                    {w.map((c, j) =>
                      c ? (
                        <button
                          key={c.date}
                          type="button"
                          role="gridcell"
                          className={["heat-day", `l${c.level}`, c.date === t && "today", c.date === selected && "selected", c.date > t && "future"].filter(Boolean).join(" ")}
                          data-testid="heat-day"
                          data-date={c.date}
                          data-level={c.level}
                          title={dayLabel(c.date, c.expense)}
                          aria-label={dayLabel(c.date, c.expense)}
                          onClick={(event) => select(c.date, event)}
                        />
                      ) : (
                        <span key={`e${j}`} className="heat-day empty" />
                      ),
                    )}
                  </div>
                ))}
              </div>
            </div>
          </div>
          <div className="heat-foot">
            <span data-testid="year-total">
              Потрачено за год: <b><Money amount={h.total} symbol={h.currencySymbol} minorUnits={h.minorUnits} /></b>
            </span>
            <span className="heat-legend muted" aria-hidden="true">
              меньше {[0, 1, 2, 3, 4].map((l) => <span key={l} className={`heat-day l${l}`} />)} больше
            </span>
          </div>
          {h.missingRates.length > 0 && <p className="hint warn">Нет курса для {h.missingRates.join(", ")}: такие траты не вошли.</p>}
          <p className="hint">Неделя начинается с {fineView.week === "sun" ? "воскресенья" : "понедельника"}. Изменить можно в «Настройки» → «Бюджет и валюта» → «Формат и правила».</p>
        </div>
      )}
    </>
  );
}

function WeekView({ start, selected, select }: { start: string; selected: string | null; select: SelectDay }) {
  const [from, setFrom] = useState(start);
  const settings = useSettings().data;
  const to = addDays(from, 6);
  const q = useQuery({ queryKey: ["calendar", from, to], queryFn: () => api.calendarRange(from, to) });
  const m = q.data;
  const fineView = useFine();
  const balances = useBalances(from, to, fineView.layers.balance);
  return (
    <>
      <div className="period-nav">
        <button className="icon-btn" onClick={() => setFrom(addDays(from, -7))} aria-label="Предыдущая неделя">
          <ChevronLeft size={18} strokeWidth={1.75} aria-hidden="true" />
        </button>
        <h2>
          {formatDate(from)} — {formatDate(to)}
        </h2>
        <button className="icon-btn" onClick={() => setFrom(addDays(from, 7))} aria-label="Следующая неделя">
          <ChevronRight size={18} strokeWidth={1.75} aria-hidden="true" />
        </button>
        <span className="spacer" />
        <LayerToggles />
      </div>
      {m && (
        <>
          <ul className="card week-list" data-testid="week">
            {m.days.map((d, i) => (
              <li key={d.date} className={d.date === selected ? "selected" : undefined}>
                <button type="button" className="week-day" data-testid="week-day" aria-pressed={d.date === selected} onClick={(event) => select(d.date, event)}>
                  <span className="week-stamp" aria-hidden="true">
                    <b>{Number(d.date.slice(-2))}</b>
                    <small>{weekdays()[i]}</small>
                  </span>
                  <span className="sr-only">{weekdays()[i]}, {formatDate(d.date)}</span>
                  <DayChips day={d} m={m} layers={fineView.layers} showAmounts={!!settings && settings.hide_amounts !== "1"} balance={balances?.get(d.date)} />
                </button>
              </li>
            ))}
          </ul>
          <Totals m={m} partial />
        </>
      )}
    </>
  );
}

/** Панель дня: операции, платежи, напоминания и заметки; добавить на эту дату. */
function DayPanel({ date, canDrag, heading, onClose, onReminder }: { date: string; canDrag: boolean; heading: RefObject<HTMLHeadingElement | null>; onClose: () => void; onReminder: () => void }) {
  const { openTxnForm, openDebt } = useUi();
  const month = date.slice(0, 7);
  const cal = useQuery({ queryKey: ["calendar", month], queryFn: () => api.calendarMonth(month) }).data;
  const txns = useQuery({ queryKey: ["transactions", "day", date], queryFn: () => api.listTransactions({ dateFrom: date, dateTo: date, limit: 100 }) }).data;
  const day = cal?.days.find((d) => d.date === date);
  const noteInput = useRef<HTMLInputElement>(null);
  return (
    <aside className="card day-panel" data-testid="day-panel">
      <div className="notes-head">
        <h2 tabIndex={-1} ref={heading}>{formatDate(date)}</h2>
        <button className="icon-btn" onClick={onClose} aria-label="Закрыть день">
          <X size={16} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>
      <div className="btn-group">
        <button className="btn small primary" onClick={() => openTxnForm({ mode: "new", type: "expense", date })}>
          + Операция
        </button>
        <button className="btn small" onClick={onReminder}>
          + Напоминание
        </button>
        <button className="btn small" onClick={() => noteInput.current?.focus()}>
          + Заметка
        </button>
      </div>
      <h3 data-txn-focus tabIndex={-1}>Операции</h3>
      {txns && txns.items.length === 0 && <p className="muted small">Операций нет.</p>}
      {txns && txns.items.length > 0 && <TxnTable items={txns.items} compact draggable={canDrag} />}
      {canDrag && txns && txns.items.length > 0 && <p className="hint">Перетащите операцию на другой день или откройте её клавишей Enter, чтобы изменить дату.</p>}
      {day && day.debts.length > 0 && (
        <>
          <h3>Платежи по долгам</h3>
          <ul className="account-list">
            {day.debts.map((d) => (
              <li key={d.scheduleId} className="clickable" onClick={() => openDebt(d.debtId)}>
                <span>
                  {d.counterparty}
                  <span className="sub"> · {d.status === "paid" ? "оплачен" : d.direction === "lent" ? "должны вернуть" : "по графику"}</span>
                </span>
                <Money amount={d.payment} symbol={d.currencySymbol} minorUnits={d.minorUnits} />
              </li>
            ))}
          </ul>
        </>
      )}
      {day && day.reminders.length > 0 && (
        <>
          <h3>Напоминания</h3>
          <ul className="occ-list">
            {day.reminders.map((o) => (
              <OccurrenceItem key={o.key.refId + o.key.scheduledAt} o={o} />
            ))}
          </ul>
        </>
      )}
      <NotesBlock filter={{ dateFrom: date, dateTo: date }} initial={{ date }} inputRef={noteInput} />
    </aside>
  );
}

function RemindersView() {
  const q = useQuery({ queryKey: ["reminders"], queryFn: api.remindersOverview });
  const [edit, setEdit] = useState<Reminder | null>(null);
  const list = useRef<HTMLUListElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const focusTargets = useRef<HTMLElement[]>([]);
  const openEditor = (r: Reminder, button: HTMLButtonElement) => {
    const buttons = Array.from(list.current?.querySelectorAll<HTMLButtonElement>(".reminder-edit") ?? []);
    const index = buttons.indexOf(button);
    focusTargets.current = [button, buttons[index + 1], buttons[index - 1]].filter(Boolean);
    setEdit(r);
  };
  const closeEditor = () => {
    setEdit(null);
    requestAnimationFrame(() => (focusTargets.current.find((el) => el.isConnected) ?? heading.current)?.focus());
  };
  const toggle = useAction((r: Reminder) => api.setReminderActive(r.id, !r.active));
  const o = q.data;
  if (!o) return null;
  const section = (title: string, list: typeof o.overdue, id: string, empty: string) => (
    <div className="card" data-testid={id}>
      <h2>{title}</h2>
      {list.length === 0 ? <p className="muted">{empty}</p> : <ul className="occ-list">{list.map((x) => <OccurrenceItem key={x.key.refId + x.key.scheduledAt} o={x} />)}</ul>}
    </div>
  );
  return (
    <>
      {section("Требуют внимания", o.overdue, "rem-overdue", "Всё сделано.")}
      {section("Ближайшие 30 дней", o.upcoming, "rem-upcoming", "Ничего не запланировано.")}
      {o.done.length > 0 && section("Выполненные", o.done, "rem-done", "")}
      <div className="card" data-testid="rem-all">
        <h2 ref={heading} tabIndex={-1}>Все напоминания</h2>
        <p className="hint">Платежи по долгам напоминаются сами, за сколько дней — в Настройках.</p>
        {o.reminders.length === 0 && <p className="muted">Своих напоминаний нет.</p>}
        <ul className="account-list" ref={list}>
          {o.reminders.map((r) => (
            <li key={r.id} className={r.active ? undefined : "muted"} data-testid="reminder-row">
              <button type="button" className="reminder-edit" onClick={(e) => openEditor(r, e.currentTarget)}>
                <span className="main">{r.title}</span>
                <span className="sub">
                  {" "}
                  · {REPEATS[r.repeat].toLowerCase()}
                  {!r.active ? ", выключено" : r.nextAt ? `, следующее ${formatDateTime(r.nextAt)}` : ", больше не повторится"}
                  {r.leadDays != null && `, ${leadText(parseLead(r.leadDays))}`}
                  {(r.noteId || r.eventId) && (r.noteId ? ", из заметки" : ", у события")}
                </span>
              </button>
              <span>
                {r.amount != null && <Money amount={r.amount} symbol={r.currencySymbol} currencyCode={r.amountCurrency} minorUnits={r.minorUnits} />}
                <button className="link" onClick={() => toggle.run(r)}>
                  {r.active ? "Выключить" : "Включить"}
                </button>
              </span>
            </li>
          ))}
        </ul>
      </div>
      {edit && <ReminderForm reminder={edit} onClose={closeEditor} />}
    </>
  );
}
