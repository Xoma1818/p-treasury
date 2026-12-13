import { useQuery } from "@tanstack/react-query";
import { CalendarDays, ChartColumn, ChartPie, ChartSpline, ChevronDown } from "lucide-react";
import { useId, useState } from "react";
import { create } from "zustand";
import { CalendarHeat } from "../components/CalendarHeat";
import { useCategoryMap } from "../components/CategoryMark";
import { ChartStatus, MissingChartRates } from "../components/ChartStatus";
import { BaseMoney } from "../components/Money";
import { useFlowSums } from "../components/TransferTotals";
import { api, type CategoryReport, type Period, type ReportFilter, type Sums } from "../lib/api";
import { CATEGORY_COLORS, colorVar, lookOf } from "../lib/categoryLook";
import { shareUnavailable } from "../lib/categoryShares";
import { addDays, formatDate, monthTitle } from "../lib/dates";
import { reportExpenseFilter, sameExpense, spendDates, spendFilter, spendJump, spendLabel, spendPlot, spendRanges,
  type SpendMode, type SpendPeriod, type SpendPoint, type SpendRange } from "../lib/pulseSpend";
import { useMonthOf, useSettings } from "../lib/queries";
import { AGGREGATE_STALE_MS } from "../lib/queryPolicy";
import { useUi } from "../lib/store";
import "./pulseSpendChart.css";

const graphs = [
  ["curve", ChartSpline, "Линии"],
  ["bars", ChartColumn, "Столбцы"],
  ["ring", ChartPie, "Категории"],
  ["heat", CalendarDays, "Тепловая карта"],
] as const;
type Graph = typeof graphs[number][0];
// При возврате из журнала сохраняем вид и период, без данных конкретного бюджета.
const useGraph = create<{ view: Graph; period: SpendPeriod }>(() => ({ view: "curve", period: "month" }));

interface SpendProps {
  date: string;
  bankAccount?: string;
  includeOwnTransfers?: boolean;
}

export function PulseSpendChart({ date, bankAccount, includeOwnTransfers }: SpendProps) {
  const settings = useSettings();
  const month = useMonthOf(date);
  const prev = useMonthOf(month.data ? addDays(month.data.start, -1) : date);
  const bank = settings.data?.home_bank_mode === "1";
  const mode = {
    bank, accountId: bank && bankAccount ? bankAccount : undefined,
    includeOwnTransfers: !bank && !!includeOwnTransfers,
    bankWithoutTransfers: bank && settings.data?.home_bank_without_transfers === "1",
  };
  return (
    <section className="card pulse-spend" data-testid="home-days" aria-label="Траты по дням">
      {settings.data && month.data && prev.data
        ? <SpendBody date={date} mode={mode} month={month.data} prev={prev.data} hidden={settings.data.hide_amounts === "1"} />
        : <ChartStatus query={!settings.data ? settings : !month.data ? month : prev} loading="Определяем период…" />}
    </section>
  );
}

function SpendBody({ date, month, prev, mode, hidden }: {
  date: string; month: Period; prev: Period; mode: SpendMode; hidden: boolean;
}) {
  const { period, view } = useGraph();
  const { current, previous } = spendRanges(date, period, month, prev);
  const heat = view === "heat";
  const ring = view === "ring";
  // Карта использует календарный месяц и все счета Kazna, независимо от периода
  // и банковских фильтров графика. В кольце видна только структура Kazna.
  const compare = !heat && !(ring && (mode.bank || mode.includeOwnTransfers));
  const now = useFlowSums(spendFilter(current, mode), mode.includeOwnTransfers, mode.bankWithoutTransfers, true, compare);
  const then = useFlowSums(spendFilter(previous, mode), mode.includeOwnTransfers, mode.bankWithoutTransfers, true, compare);
  const showTransactions = useUi(s => s.showTransactions);
  const before = then.data;
  const sums = now.data;
  const noBankRows = sums && before && "sourceRows" in sums && "sourceRows" in before &&
    !sums.sourceRows && !sums.manualRows && !before.sourceRows && !before.manualRows &&
    !sums.expense && !before.expense && !sums.missingRates.length && !before.missingRates.length;
  const key = [period, current.from, current.to, mode.accountId, mode.bank, mode.bankWithoutTransfers, mode.includeOwnTransfers].join("-");
  return <>
    <div className="ps-head">
      <h2>{ring ? "Категории" : "Траты по дням"}</h2>
      {heat ? <span className="ps-scope">{monthTitle(date)}</span> : <label className="ps-period">
        <span>{spendLabel(current)}</span><ChevronDown size={14} aria-hidden />
        <select value={period} aria-label="Период графика расходов"
          onChange={e => useGraph.setState({ period: e.target.value as SpendPeriod })}>
          <option value="month">С начала бюджетного месяца</option>
          <option value="week">Последние 7 дней</option>
        </select>
      </label>}
    </div>
    {compare && <ChartStatus query={now} loading="Считаем траты…" />}
    <TrendCaption sums={compare ? sums : undefined} before={compare ? before : undefined}
      hidden={hidden} current={current} previous={previous}
      mode={mode} view={view} onView={next => useGraph.setState({ view: next })} />
    {compare && (!ring || then.isError) && <ChartStatus query={then} loading="Загружаем сравнение…" />}
    {heat ? <CalendarHeat date={date} hidden={hidden} />
      : ring ? <SpendCategories key={key} range={current} accountId={mode.accountId} hidden={hidden} />
      : noBankRows ? <p className="ps-empty">За оба периода нет данных для режима «Как в банке». Загрузите выписку или выключите этот режим.</p>
      : sums && before && <DailyPlot key={key + view} current={spendDates(current, sums)}
        previous={spendDates(previous, before)} currency={sums.baseCurrency} bars={view === "bars"}
        open={day => showTransactions(spendJump(day, mode))} />}
  </>;
}

/** У отчёта срок, счёт и тег общие для структуры, графика и перехода в журнал. */
export function ReportDailySpend({ period, ranges, fullMonth, filter, report, view, setView, open }: {
  ranges: ReturnType<typeof spendRanges>;
  period: Period; fullMonth: boolean; filter: ReportFilter; report: CategoryReport;
  view: "curve" | "bars"; setView: (view: "curve" | "bars") => void; open: (day: string) => void;
}) {
  const settings = useSettings().data;
  const hidden = !settings || settings.hide_amounts === "1";
  const previousDate = addDays(period.start, -1);
  const month = useQuery({ queryKey: ["monthOf", previousDate], queryFn: () => api.monthOf(previousDate), enabled: fullMonth });
  const { current, previous } = fullMonth && month.data
    ? spendRanges(period.end, "month", period, month.data)
    : ranges;
  const now = useFlowSums(reportExpenseFilter(current, filter), false, false, true);
  const then = useFlowSums(reportExpenseFilter(previous, filter), false, false, true, !fullMonth || !!month.data);
  const ready = now.data && then.data && sameExpense(now.data, report) && then.data.baseCurrency === report.baseCurrency;
  const stale = now.data && then.data && !ready;
  return <section className="card pulse-spend" data-testid="report-days" aria-label="Траты по дням">
    <div className="ps-head"><h2>Траты по дням</h2><span className="ps-scope">{spendLabel(current)}</span></div>
    <ChartStatus query={now} loading="Считаем траты…" />
    <ChartStatus query={fullMonth && !month.data ? month : then} loading="Загружаем сравнение…" />
    {stale && <p className="ps-empty">График недоступен. Не удалось сверить дневные суммы с итогом по категориям.</p>}
    {ready && <TrendCaption sums={now.data} before={then.data} hidden={hidden} current={current} previous={previous}
      view={view} onView={next => { if (next === "curve" || next === "bars") setView(next); }} />}
    {ready && then.data.missingRates.length === 0 && <DailyPlot key={view} reportSource
      current={spendDates(current, now.data)} previous={spendDates(previous, then.data)}
      currency={report.baseCurrency} bars={view === "bars"} open={open} />}
  </section>;
}

function TrendCaption({ sums, before, hidden, current, previous, mode, view, onView }: {
  sums?: Sums; before?: Sums; hidden: boolean; current: SpendRange; previous: SpendRange;
  mode?: SpendMode; view: Graph; onView: (view: Graph) => void;
}) {
  const rates = [...new Set([...(sums?.missingRates ?? []), ...(before?.missingRates ?? [])])];
  const delta = !hidden && !rates.length && before && sums && before.expense > 0 && sums.expense >= 0
    ? ((sums.expense - before.expense) / before.expense) : null;
  const ring = view === "ring";
  return <>
    {sums && <div className="ps-amount">
      <BaseMoney amount={sums.expense} currencyCode={sums.baseCurrency} animate />
      {delta !== null && <span className={delta > 0 ? "ps-rise" : "ps-drop"}
        title={"К периоду " + formatDate(previous.from) + " – " + formatDate(previous.to)}>
        {delta.toLocaleString("ru-RU", { style: "percent", maximumFractionDigits: 1, signDisplay: "exceptZero" })}
      </span>}
    </div>}
    {!ring && view !== "heat" && mode && (mode.bank || mode.includeOwnTransfers) && <small className="ps-scope">
      {mode.bank ? (mode.bankWithoutTransfers ? "Как в банке · без переводов" : "Как в банке") : "С исходящими переводами"}
    </small>}
    <div className="ps-controls">
      {view === "heat" ? <small>Календарь Kazna · все счета без своих переводов</small>
        : ring ? <small>{mode?.bank || mode?.includeOwnTransfers ? "Категории Kazna без своих переводов" : "Расходы по категориям"}</small>
        : <div className="ps-labels">
          <span>{spendLabel(current)}</span><span>{spendLabel(previous)}</span>
        </div>}
      <div className="ps-views" role="group" aria-label="Вид графика трат">
        {graphs.map(([type, Icon, label]) => (mode || type === "curve" || type === "bars") && <button key={type} type="button" aria-label={label} title={label}
          aria-pressed={type === view} onClick={() => onView(type)}>
          <Icon size={16} aria-hidden />
        </button>)}
      </div>
    </div>
    <MissingChartRates rates={rates} />
  </>;
}

function DailyPlot({ current, previous, currency, bars, open, reportSource }: {
  current: SpendPoint[]; previous: SpendPoint[]; currency: string; bars: boolean; open: (date: string) => void; reportSource?: boolean;
}) {
  const id = useId();
  const [picked, setPicked] = useState<number | null>(null);
  const [focusDay, setFocusDay] = useState(0);
  const { line, x, y, step, zero } = spendPlot(current, previous);
  const series = [previous, current];
  const last = current.length - 1;
  const stride = Math.ceil(current.length / 7);
  const point = (day: SpendPoint) => <div>
    {formatDate(day.date)} {day.missing ? "Нет курса" : <BaseMoney amount={day.value} currencyCode={currency} wholeUnits={false} />}
  </div>;
  if (!series.some(s => s.some(d => d.value || d.missing))) return <p className="ps-empty">За оба периода трат нет.</p>;
  return <div className="ps-chart">
    <svg viewBox="0 0 320 125" preserveAspectRatio="none" aria-hidden="true">
      {[8, 44, 80, 117].map(n => <path key={n} d={"M0 " + n + "H320"} stroke="var(--p-grid, var(--border))" strokeDasharray="3 4" />)}
      {zero < 117 && <path d={"M0 " + zero + "H320"} stroke="var(--muted)" />}
      {series.map((days, index) => {
        const color = index ? "var(--ps-current)" : "var(--ps-previous)";
        const fill = id + index;
        const path = line(days);
        return <g key={index}>
          {bars ? days.map((d, i) => <rect key={d.date} x={x(i) + (index ? .04 : -.36) * step}
            width={step * .32} rx={2} y={Math.min(y(d.value), zero)} height={Math.abs(y(d.value) - zero)} fill={color}
            className="ps-bar" style={{ animationDelay: Math.min(20 * i, 250) + "ms", transformOrigin: "0 " + zero + "px" }} />)
            : <>
              <defs>
                <linearGradient id={fill} x1="0" x2="0" y1="0" y2="1">
                  <stop stopColor={color} stopOpacity=".32" />
                  <stop offset="1" stopColor={color} stopOpacity=".015" />
                </linearGradient>
              </defs>
              <path className="ps-area" d={path + "L" + x(days.length - 1) + " " + zero + "H" + x(0) + "Z"} fill={"url(#" + fill + ")"} />
              <path className="ps-stroke" d={path} fill="none" stroke={color} strokeWidth="1.8"
                pathLength="1" strokeDasharray="1" style={{ animationDelay: 100 + index * 90 + "ms" }} />
              {(index === 1 || days.length === 1) && <circle className="ps-area" cx={x(days.length - 1)}
                cy={y(days[days.length - 1].value)} r="3" stroke="var(--card)" fill={color} />}
            </>}
        </g>;
      })}
    </svg>
    <div className="ps-days" role="group" aria-label="Стрелки влево и вправо выбирают день, Enter открывает операции">
      {current.map((d, i) => <button type="button" key={d.date} aria-label={"Операции за " + formatDate(d.date)}
        data-report-source={reportSource ? "daily-" + d.date : undefined}
        aria-describedby={picked === i ? id : undefined} tabIndex={i === focusDay ? 0 : -1}
        onFocus={() => { setPicked(i); setFocusDay(i); }} onBlur={() => setPicked(null)}
        onMouseEnter={() => setPicked(i)} onMouseLeave={() => setPicked(null)}
        onClick={() => open(d.date)} onKeyDown={e => {
          if (e.key === "Escape") setPicked(null);
          const target = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1
            : e.key === "Home" ? 0 : e.key === "End" ? last : null;
          if (target === null || e.ctrlKey || e.metaKey || e.altKey) return;
          e.preventDefault();
          e.currentTarget.parentElement?.querySelectorAll("button")[target]?.focus();
        }}>
        {i === last || (i % stride === 0 && last - i >= stride) ? Number(d.date.slice(8)) : ""}
      </button>)}
    </div>
    {picked !== null && <div role="tooltip" id={id} className="ps-tooltip"
      style={{ left: "clamp(0%, " + 100 * x(picked) / 320 + "% - 6.6rem, 100% - 13.2rem)" }}>
      {point(current[picked])}
      {previous[picked] && point(previous[picked])}
    </div>}
  </div>;
}

function SpendCategories({ range, accountId, hidden }: { range: SpendRange; accountId?: string; hidden: boolean }) {
  const filter = { accountId };
  const report = useQuery({
    queryKey: ["reportByCategory", "expense", range.from, range.to, filter],
    queryFn: () => api.reportByCategory("expense", range.from, range.to, filter),
    staleTime: AGGREGATE_STALE_MS,
  });
  const showTransactions = useUi(s => s.showTransactions);
  return <>
    <ChartStatus query={report} loading="Загружаем категории…" />
    {report.data && <CategoryPlot report={report.data} hidden={hidden} open={categoryId => showTransactions({
      dateFrom: range.from, dateTo: range.to, accountId, categoryId, types: ["expense"], counted: true,
    })} />}
  </>;
}

function CategoryPlot({ report, hidden, open }: { report: CategoryReport; hidden: boolean; open: (categoryId: string) => void }) {
  const categories = useCategoryMap();
  const unavailable = shareUnavailable(report);
  const [selected, setSelected] = useState<string | null>(null);
  const items = report.items.map((item, index) => ({
    ...item, color: colorVar(lookOf(item.categoryId, categories).color ?? CATEGORY_COLORS[index % CATEGORY_COLORS.length]),
  }));
  let offset = 0;
  if (!items.length) return <p className="ps-empty">За этот период в Kazna нет трат по категориям.</p>;
  return <>
    <MissingChartRates rates={report.missingRates} />
    {unavailable && <small>{unavailable}</small>}
    <div className="ps-categories">
      {!unavailable && <div className="ps-ring">
        <svg viewBox="0 0 100 100" aria-hidden>
          {items.map((item, i) => {
            const size = item.amount * 100 / report.total;
            const start = offset;
            offset += size;
            if (!size) return null;
            return <circle key={item.categoryId} fill="none" cx="50" cy="50" r="41" pathLength="100"
              stroke={item.color} strokeWidth={item.categoryId === selected ? 15 : 12}
              strokeDasharray={Math.max(.02, size - .35) + " 100"} strokeDashoffset={-start}
              style={{ animationDelay: Math.min(70 * i, 340) + "ms" }} onClick={() => open(item.categoryId)}
              onMouseEnter={() => setSelected(item.categoryId)} onMouseLeave={() => setSelected(null)} />;
          })}
        </svg>
        <BaseMoney amount={report.total} currencyCode={report.baseCurrency} />
      </div>}
      <div className="ps-list">
        {items.map(item => <button key={item.categoryId} type="button" onClick={() => open(item.categoryId)}
          onFocus={() => setSelected(item.categoryId)} onBlur={() => setSelected(null)}
          onMouseEnter={() => setSelected(item.categoryId)} onMouseLeave={() => setSelected(null)}
          data-picked={selected === item.categoryId || undefined}>
          <i style={{ backgroundColor: item.color }} aria-hidden />
          <span>{item.name}</span>
          {unavailable ? <BaseMoney amount={item.amount} currencyCode={report.baseCurrency} />
            : <b>{hidden ? "•••" : item.percent + " %"}</b>}
        </button>)}
      </div>
    </div>
  </>;
}
