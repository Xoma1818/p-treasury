import { useQuery } from "@tanstack/react-query";
import { CategoryBadge, LookMark, useCategoryMap } from "../components/CategoryMark";
import { RingDividers } from "../components/RingDividers";
import { CATEGORY_COLORS, colorVar, lookOf } from "../lib/categoryLook";
import { useModules } from "../lib/modules";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { ArrowDownLeft, ArrowUpRight, ChevronDown, ChevronLeft, ChevronRight, PiggyBank, Scale } from "lucide-react";
import { ExportButton, useExport } from "../components/DataTools";
import { Compare } from "./Compare";
import { HabitReport } from "./HabitReport";
import { FxGain } from "./FxGain";
import { parseView, SavedViews } from "../components/SavedViews";
import { ErrorText } from "../components/Modal";
import { BaseMoney, Money } from "../components/Money";
import { ACCOUNT_TYPES, api, type Category, type CategoryItem, type CategoryKind, type MonthsReport, type ReportFilter, type ReportPeriodKind, type Period } from "../lib/api";
import { formatDate, monthTitle, shiftMonth, today } from "../lib/dates";
import { axisLabel, axisPad, netWorthScale } from "../lib/netWorth";
import { useAccounts, useCurrencies, useMonthOf, useSettings } from "../lib/queries";
import { type ReportContext, type TxnJump, useUi } from "../lib/store";
import { ScreenTitle } from "../components/SectionIcon";
import { SubscriptionsReport } from "../components/Subscriptions";
import { YearReviewReport } from "../components/YearReview";
import { Hint } from "../components/Hint";
import { NetWorthReport } from "../components/NetWorth";
import { TagReport } from "../components/Tags";
import { usePopup } from "../lib/usePopup";
import { FigureForm } from "../components/Figures";
import type { Figure, FigurePeriod } from "../lib/api";
import { shareUnavailable } from "../lib/categoryShares";
import { ChartStatus, MissingChartRates } from "../components/ChartStatus";
import { animateMonthlySeries, type ChartFrame, type ChartHistory } from "../components/monthlyChartMotion";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { reportExpenseFilter, reportSpendRanges } from "../lib/pulseSpend";
import { ReportDailySpend } from "./PulseSpendChart";
import "./reportsOverview.css";
import "../components/categoryLegend.css";

const M = BaseMoney;

/** П. 11 плана: четыре главных отчёта видны всегда, остальные — в «Ещё ▾».
 *  Открытый отчёт из «Ещё» показывается на месте этой кнопки. */
const MAIN_TABS: [Tab, string][] = [
  ["structure", "Структура"],
  ["months", "По месяцам"],
  ["compare", "Сравнение"],
  ["balances", "Остатки на дату"],
];
const MORE_TABS: [Tab, string][] = [
  ["habits", "Привычки"],
  ["fx", "Курсовая разница"],
  ["subs", "Подписки"],
  ["year", "Итоги года"],
  ["tag", "По тегу"],
  ["networth", "Чистые активы"],
];

function ReportTabs({ tab, onPick }: { tab: Tab; onPick: (t: Tab) => void }) {
  const { open, setOpen, ref } = usePopup();
  const modules = useModules();
  const moreTabs = MORE_TABS.filter(([t]) => (t !== "subs" && t !== "habits") || modules.on(t));
  const more = moreTabs.find(([t]) => t === tab);
  return (
    <div className="tabs report-tabs" role="tablist" aria-label="Виды отчётов">
      {MAIN_TABS.map(([t, label]) => (
        <button key={t} role="tab" aria-selected={tab === t} className={tab === t ? "tab active" : "tab"} onClick={() => onPick(t)}>
          {label}
        </button>
      ))}
      <div className="tab-more" ref={ref}>
        <button
          role="tab"
          aria-selected={!!more}
          aria-haspopup="menu"
          aria-expanded={open}
          className={more ? "tab active" : "tab"}
          data-testid="more-tabs-toggle"
          onClick={() => setOpen(!open)}
        >
          {more ? more[1] : "Ещё"} <ChevronDown size={14} aria-hidden />
        </button>
        {open && (
          <div className="menu-pop" role="menu">
            {moreTabs.map(([t, label]) => (
              <button
                key={t}
                role="menuitem"
                className={t === tab ? "menu-item active" : "menu-item"}
                onClick={() => {
                  setOpen(false);
                  onPick(t);
                }}
              >
                {label}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

type Tab = ReportContext["tab"];
type OpenOperations = (filter: TxnJump, source: string) => void;

/** Сохранённый вид отчёта: вкладка и вид периода; период берётся текущий. */
interface ReportView {
  tab: Tab;
  kind: Kind;
  custom?: { start: string; end: string } | null;
}
type Kind = ReportContext["kind"];
const initialDetail = { filter: {}, categoryKind: "expense", expanded: [], tagId: "", balancesDate: null, comparison: undefined, habits: undefined } satisfies Partial<ReportContext>;

const KINDS: [Kind, string][] = [
  ["month", "Месяц"],
  ["quarter", "Квартал"],
  ["year", "Год"],
  ["custom", "Произвольный"],
];
const STEP: Record<ReportPeriodKind, number> = { month: 1, quarter: 3, year: 12 };

function periodTitle(kind: Kind, p: Period) {
  const [y, m] = p.month.split("-").map(Number);
  if (kind === "month") return monthTitle(p.month);
  if (kind === "quarter") return `${Math.floor((m - 1) / 3) + 1} квартал ${y}`;
  if (kind === "year") return `${y} год`;
  return `${formatDate(p.start)} – ${formatDate(p.end)}`;
}

/** Экран «Отчёты»: структура, по месяцам, остатки. */
export function Reports() {
  const monthChartHistory = useRef<ChartFrame | null>(null);
  const currentMonth = useMonthOf(today());
  const current = currentMonth.data;
  const [report, setReport] = useState<ReportContext>(() => {
    const { reportOrigin, reportTab } = useUi.getState();
    return reportOrigin ?? { ...initialDetail, tab: (reportTab as Tab | null) ?? "structure", kind: "month", anchor: null, custom: null };
  });
  const { kind, anchor, custom } = report;
  const modules = useModules();
  const tab = (report.tab === "habits" || report.tab === "subs") && !modules.on(report.tab)
    ? "structure" : report.tab;
  const sectionRef = useRef<HTMLElement>(null);
  const returnSource = useRef(report.source);
  useEffect(() => {
    useUi.setState({ reportTab: null, reportOrigin: null });
    const section = sectionRef.current;
    if (!section || !returnSource.current) return;
    const selector = `[data-report-source="${CSS.escape(returnSource.current)}"]`;
    const source = section.querySelector<HTMLElement>(selector);
    if (source) {
      source.focus();
      return;
    }
    const tabButton = section.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]');
    if (!tabButton) return;
    tabButton.focus();
    // Строка появится после запроса, если отчёт уже вышел из кеша.
    const observer = new MutationObserver(() => {
      const loaded = section.querySelector<HTMLElement>(selector);
      if (loaded && document.activeElement === tabButton) loaded.focus();
    });
    const cancel = () => observer.disconnect();
    observer.observe(section, { childList: true, subtree: true });
    tabButton.addEventListener("blur", cancel, { once: true });
    return () => {
      cancel();
      tabButton.removeEventListener("blur", cancel);
    };
  }, []);
  const update = (patch: Partial<ReportContext>) => setReport((r) => ({ ...r, ...patch }));
  const pickTab = (next: Tab) => {
    if (next !== tab) update({ ...initialDetail, tab: next });
  };
  const applyView = (v: ReportView) => update({
    ...(v.tab !== tab ? initialDetail : {}), tab: v.tab, kind: v.kind, anchor: null, custom: v.custom ?? null,
  });
  // Вид, открытый из бокового меню.
  const viewJump = useUi((s) => s.viewJump);
  useEffect(() => {
    if (viewJump?.kind !== "report") return;
    const params = parseView<ReportView>(viewJump.params);
    if (params) applyView(params);
    useUi.setState({ viewJump: null });
  }, [viewJump]);
  const month = anchor ?? current?.month;

  const fixed = useQuery({
    queryKey: ["reportPeriod", kind, month],
    queryFn: () => api.reportPeriod(kind as ReportPeriodKind, month!),
    enabled: !!month && kind !== "custom",
  });
  const reversedDates = kind === "custom" && !!custom && custom.start > custom.end;
  const selectedPeriod: Period | undefined =
    kind === "custom" ? (custom && month ? { month, ...custom } : current) : fixed.data;
  const period = reversedDates ? undefined : selectedPeriod;

  const summary = useQuery({
    queryKey: ["summary", period?.start, period?.end],
    queryFn: () => api.periodSummary(period!.start, period!.end),
    enabled: !!period,
  });
  const s = summary.data;
  const showTransactions = useUi((u) => u.showTransactions);
  const openOperations: OpenOperations = (filter, source) => showTransactions(filter, { ...report, anchor: month ?? null, source });
  const openPeriodOperations = (type: CategoryKind | "balance") => {
    if (period) openOperations({
      dateFrom: period.start, dateTo: period.end, types: type === "balance" ? ["income", "expense"] : [type], counted: true,
    }, `total-${type}`);
  };
  const exp = useExport(`Kazna — отчёт ${period ? `${period.start} — ${period.end}` : ""}`, async (path) => {
    if (!period) return;
    if (tab === "structure") return api.exportReport("categories", period.start, period.end, path, report.filter);
    // Первое число всегда входит в одноимённый бюджетный месяц.
    const [from, to] = monthsRange(kind, period);
    return api.exportReport("months", `${from}-01`, `${to}-01`, path, report.filter);
  });

  // Р14: «На Главную» — цифра по образцу открытого отчёта (вид, период, отбор).
  const [ctx, setCtx] = useState<Partial<Figure>>({});
  const [toHome, setToHome] = useState(false);
  const [sent, setSent] = useState(false);
  const draft = (): Partial<Figure> => {
    const measure = tab === "months" ? "saldo" : tab === "balances" || tab === "networth" ? "balance" : "expense";
    // Текущий месяц/квартал/год — «скользящий» период; прошлый или произвольный — свои даты.
    const now = today();
    const live = kind !== "custom" && !!period && period.start <= now && now <= period.end;
    const dates: Partial<Figure> =
      measure === "balance" || !period ? { period: "month" } : live ? { period: kind as FigurePeriod } : { period: "custom", from: period.start, to: period.end };
    return { measure, ...dates, ...(tab === "structure" || tab === "months" || tab === "tag" ? ctx : {}) };
  };
  // Что цифра повторить не может — предупредим в окне.
  const draftNote =
    tab === "compare" || tab === "fx" || tab === "subs" || tab === "year" || tab === "habits"
      ? "Этот отчёт цифрой не повторить: будут расходы за период. Поменяйте, что считать, если нужно другое."
      : tab === "networth"
        ? "Цифра покажет остаток на счетах общего баланса на сегодня, без долгов и истории."
        : tab === "balances" && period && period.end < today()
          ? "Цифра покажет остаток на сегодня, а не на конец выбранного периода."
          : undefined;
  // Сравнение, подписки и итоги года выбирают период сами.
  const ownPeriod = tab === "compare" || tab === "subs" || tab === "year" || tab === "networth";
  // Итоги периода сверху не нужны там, где отчёт показывает свои.
  const noTiles = ownPeriod || tab === "tag" || tab === "habits";
  const periodError = kind === "custom"
    ? (custom ? null : currentMonth.error)
    : (month ? fixed.error : currentMonth.error);
  return (
    <section ref={sectionRef} className="screen wide reports-overview">
      <div className="screen-head reports-heading">
        <ScreenTitle id="reports" />
        {!ownPeriod && (
          <div className="reports-period-panel">
            <h2 id="reports-period-title" className="sr-only">Период отчёта</h2>
            <div className="period-picker" role="group" aria-labelledby="reports-period-title">
              <select name="periodKind" aria-label="Период" value={kind} onChange={(e) => {
                const k = e.target.value as Kind;
                update({ kind: k, ...(k === "custom" && period ? { custom: { start: period.start, end: period.end } } : {}) });
              }}>
                {KINDS.map(([k, label]) => (
                  <option key={k} value={k}>
                    {label}
                  </option>
                ))}
              </select>
              {kind === "custom" ? (
                <>
                  <input type="date" name="reportFrom" aria-label="С даты" value={custom?.start ?? ""} onChange={(e) => e.target.value && update({ custom: { start: e.target.value, end: custom?.end ?? e.target.value } })} />
                  <span className="muted">—</span>
                  <input type="date" name="reportTo" aria-label="По дату" value={custom?.end ?? ""} onChange={(e) => e.target.value && update({ custom: { start: custom?.start ?? e.target.value, end: e.target.value } })} />
                </>
              ) : (
                month && (
                  <div className="month-switch">
                    <button className="icon-btn" aria-label="Предыдущий период" onClick={() => update({ anchor: shiftMonth(month, -STEP[kind]) })}>
                      <ChevronLeft size={18} strokeWidth={1.75} aria-hidden="true" />
                    </button>
                    <div>
                      <div className="main" data-testid="report-period">
                        {period && periodTitle(kind, period)}
                      </div>
                      {period && (
                        <div className="sub">
                          {formatDate(period.start)} – {formatDate(period.end)}
                        </div>
                      )}
                    </div>
                    <button className="icon-btn" aria-label="Следующий период" onClick={() => update({ anchor: shiftMonth(month, STEP[kind]) })}>
                      <ChevronRight size={18} strokeWidth={1.75} aria-hidden="true" />
                    </button>
                  </div>
                )
              )}
            </div>
          </div>
        )}
        <div className="reports-actions">
          <button className="btn" disabled={!ownPeriod && reversedDates} onClick={() => (setSent(false), setToHome(true))} data-testid="report-to-home" title="Цифра этого отчёта карточкой на Главной">
            На Главную
          </button>
          {!ownPeriod && tab !== "balances" && tab !== "fx" && tab !== "tag" && tab !== "habits" && (
            <ExportButton exp={exp} disabled={!period} title="Отчёт на вкладке в CSV или Excel" />
          )}
        </div>
      </div>
      {!ownPeriod && periodError && <p className="error reports-status" role="alert">Не удалось загрузить период. {String(periodError)}</p>}
      {!ownPeriod && reversedDates && <p className="error reports-status" role="alert">Выберите дату окончания не раньше даты начала.</p>}
      {!ownPeriod && !reversedDates && !period && !periodError && <p className="muted reports-status" role="status">Загружаем период…</p>}
      {sent && (
        <p className="ok" role="status" data-testid="report-sent-home">
          Цифра добавлена на Главную, в «Свои цифры».
        </p>
      )}
      {toHome && <FigureForm figure={null} draft={draft()} note={draftNote} onClose={() => setToHome(false)} onSaved={() => setSent(true)} />}
      {exp.done && (
        <p className="ok" data-testid="export-done">
          Выгружено: {exp.done}
        </p>
      )}
      <ErrorText error={exp.error} />

      {period && !noTiles && !s && (
        summary.error
          ? <p className="error reports-status" role="alert">Не удалось загрузить итоги. {String(summary.error)}</p>
          : <p className="muted reports-status" role="status">Загружаем итоги…</p>
      )}

      {s && !noTiles && (
        <section className="reports-summary" aria-labelledby="reports-summary-title">
          <h2 id="reports-summary-title" className="sr-only">Итоги периода</h2>
          <div className="tiles reports-tiles">
            <div className="card tile" data-testid="report-income">
              <div className="tile-label"><ArrowDownLeft size={18} aria-hidden />Доходы</div>
              <button type="button" data-report-source="total-income" className="tile-value tile-explain plus" title="Операции по доходам за период" onClick={() => openPeriodOperations("income")}>
                <M amount={s.income} animate />
                <span className="sr-only"> — открыть доходы за период</span>
              </button>
            </div>
            <div className="card tile" data-testid="report-expense">
              <div className="tile-label"><ArrowUpRight size={18} aria-hidden />Расходы</div>
              <button type="button" data-report-source="total-expense" className="tile-value tile-explain" title="Операции по расходам за период" onClick={() => openPeriodOperations("expense")}>
                <M amount={s.expense} animate />
                <span className="sr-only"> — открыть расходы и возвраты за период</span>
              </button>
            </div>
            <div className="card tile reports-balance" data-testid="report-balance">
              <div className="tile-label"><Scale size={18} aria-hidden />Сальдо</div>
              <button type="button" className={s.income - s.expense < 0 ? "tile-value tile-explain over" : "tile-value tile-explain"}
                data-report-source="total-balance" title="Операции по доходам и расходам за период" onClick={() => openPeriodOperations("balance")}>
                <M amount={s.income - s.expense} signed animate />
                <span className="sr-only"> — открыть доходы и расходы за период</span>
              </button>
              {s.adjustments !== 0 && (
                <div className="hint">
                  Корректировки: <M amount={s.adjustments} signed /> (не входят)
                </div>
              )}
            </div>
            <div className="card tile" data-testid="savings-rate">
              <div className="tile-label"><PiggyBank size={18} aria-hidden />Норма сбережений</div>
              <div className="tile-value">{s.savingsRate == null ? <span className="muted">—</span> : `${s.savingsRate} %`}</div>
              <div className="hint">доля дохода, которая осталась</div>
            </div>
          </div>
        </section>
      )}
      {s && !noTiles && s.missingRates.length > 0 && (
        <div className="card hint warn">Нет курса для {s.missingRates.join(", ")}: такие операции не вошли. Курс вводится в Настройках.</div>
      )}
      {s && !noTiles && (
        <p className="hint">Доходы и расходы наверху включают все счета и теги. Нажмите на сумму, чтобы увидеть операции и доли распределённых покупок за период.</p>
      )}

      <section className="reports-detail" aria-labelledby="reports-detail-title">
        <h2 id="reports-detail-title" className="sr-only">Детализация</h2>
        <div className="reports-tools">
          <ReportTabs tab={tab} onPick={pickTab} />
          <SavedViews<ReportView>
            kind="report"
            current={{ tab, kind, custom: kind === "custom" ? custom : null }}
            onApply={applyView}
          />
        </div>

        {period && tab === "structure" && <Structure period={period} reportContext={report} update={update} openOperations={openOperations} onDraft={setCtx} />}
        {period && tab === "months" && <Months period={period} kind={kind} filter={report.filter} onFilter={(filter) => update({ filter })} openOperations={openOperations} onDraft={setCtx} history={monthChartHistory} />}
        {period && tab === "balances" && <Balances period={period} date={report.balancesDate} onDate={(balancesDate) => update({ balancesDate })} />}
        {tab === "compare" && <Compare restored={report.comparison} openOperations={(filter, source, comparison) =>
          showTransactions(filter, { ...report, anchor: month ?? null, comparison, source })} />}
        {period && tab === "fx" && <FxGain period={period} />}
        {period && tab === "habits" && <HabitReport period={period} kind={kind} options={report.habits}
          update={(habits) => update({ habits })} openOperations={openOperations} showSubscriptions={modules.on("subs")} />}
        {tab === "subs" && <SubscriptionsReport openOperations={openOperations} showHidden={report.showHiddenSubscriptions ?? false} setShowHidden={(value) => update({ showHiddenSubscriptions: value })} />}
        {tab === "year" && <YearReviewReport />}
        {period && tab === "tag" && <TagReport period={period} tagId={report.tagId} onTag={(tagId) => update({ tagId })} openOperations={openOperations} onDraft={setCtx} />}
        {tab === "networth" && <NetWorthReport />}
      </section>
    </section>
  );
}

/** Р12: вид графика в отчётах запоминается в окне. */
const CHART_KEY = "kazna.reportCharts";
type ChartKinds = { structure: "bars" | "donut"; months: "bars" | "line"; daily: "bars" | "curve" };

function loadCharts(): ChartKinds {
  try {
    const v = JSON.parse(localStorage.getItem(CHART_KEY) || "{}");
    return {
      structure: v.structure === "bars" ? "bars" : "donut",
      months: v.months === "line" ? "line" : "bars",
      daily: v.daily === "bars" ? "bars" : "curve",
    };
  } catch {
    return { structure: "donut", months: "bars", daily: "curve" };
  }
}

function useChartKind<K extends keyof ChartKinds>(key: K): [ChartKinds[K], (v: ChartKinds[K]) => void] {
  const [v, setV] = useState<ChartKinds[K]>(() => loadCharts()[key]);
  return [
    v,
    (next) => {
      setV(next);
      try {
        localStorage.setItem(CHART_KEY, JSON.stringify({ ...loadCharts(), [key]: next }));
      } catch {
        /* без запоминания */
      }
    },
  ];
}

/** Р12: выбор вида графика — несколько кнопок. */
function ChartKindTabs<T extends string>({ value, options, onChange, testid }: { value: T; options: [T, string][]; onChange: (v: T) => void; testid: string }) {
  return (
    <div className="tabs small motion-segments" role="group" aria-label="Вид графика" data-testid={testid}>
      {options.map(([k, label]) => (
        <button key={k} type="button" className={value === k ? "tab active" : "tab"} aria-pressed={value === k} onClick={() => onChange(k)} data-testid={`${testid}-${k}`}>
          {label}
        </button>
      ))}
    </div>
  );
}

/** Р12: отбор отчёта по счёту и тегу. */
function ReportFilterBar({ value, onChange }: { value: ReportFilter; onChange: (f: ReportFilter) => void }) {
  const accounts = useAccounts().data ?? [];
  const tags = useQuery({ queryKey: ["tags"], queryFn: api.listTags }).data ?? [];
  return (
    <div className="filters-row report-filter" data-testid="report-filter">
      <select name="reportAccount" aria-label="Счёт" value={value.accountId ?? ""} onChange={(e) => onChange({ ...value, accountId: e.target.value || undefined })}>
        <option value="">Все счета</option>
        {accounts.map((a) => (
          <option key={a.id} value={a.id}>
            {a.name}
          </option>
        ))}
      </select>
      {tags.length > 0 && (
        <select name="reportTag" aria-label="Тег" value={value.tagId ?? ""} onChange={(e) => onChange({ ...value, tagId: e.target.value || undefined })}>
          <option value="">Все теги</option>
          {tags.map((t) => (
            <option key={t.id} value={t.id}>
              #{t.name}
            </option>
          ))}
        </select>
      )}
    </div>
  );
}

function Structure({ period, reportContext, update, openOperations, onDraft }: {
  period: Period; reportContext: ReportContext; update: (patch: Partial<ReportContext>) => void;
  openOperations: OpenOperations; onDraft: (d: Partial<Figure>) => void;
}) {
  const { categoryKind: kind, expanded, filter } = reportContext;
  useEffect(() => onDraft?.({ measure: kind, accountId: filter.accountId ?? null, tagId: filter.tagId ?? null }), [kind, filter, onDraft]);
  const [chart, setChart] = useChartKind("structure");
  const [daily, setDaily] = useChartKind("daily");
  const report = useQuery({
    queryKey: ["reportByCategory", kind, period.start, period.end, filter],
    queryFn: () => api.reportByCategory(kind, period.start, period.end, filter),
  });
  const catMap = useCategoryMap();
  const go = (c: CategoryItem) => openOperations({
    ...filter, categoryId: c.categoryId, dateFrom: period.start, dateTo: period.end, types: [kind], counted: true,
  }, `category-${c.categoryId}`);
  const r = report.data;
  const max = r?.items[0]?.amount ?? 0;
  const fallback = r && shareUnavailable(r);
  const [pointed, setPointed] = useState<string | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const showDonut = chart === "donut" && !!r && !fallback && r.items.length > 0;
  const dailyRanges = kind === "expense" && r?.items.length && !r.missingRates.length
    ? reportSpendRanges(period) : null;
  useEffect(() => {
    const keep = (id: string | null) => showDonut && r?.items.some(c => c.categoryId === id) ? id : null;
    setPointed(keep);
    setFocused(keep);
  }, [r, showDonut]);
  const toggle = (id: string) => update({ expanded: expanded.includes(id) ? expanded.filter((c) => c !== id) : [...expanded, id] });

  const row = (c: CategoryItem, parent?: CategoryItem) => {
    const look = lookOf(c.categoryId, catMap);
    return (
      <li key={parent ? `c-${c.categoryId}` : c.categoryId} className={parent ? "cat-row child" : "cat-row"} data-testid={parent ? "cat-child" : "cat-row"} data-category={c.name}
        onPointerMove={showDonut ? e => { if (pointerMoved(e)) setPointed(parent?.categoryId ?? c.categoryId); } : undefined}
        onPointerLeave={showDonut ? () => setPointed(null) : undefined}
        onFocus={showDonut ? () => { setPointed(null); setFocused(parent?.categoryId ?? c.categoryId); } : undefined} onBlur={showDonut ? () => setFocused(null) : undefined}>
        <span className="cat-name">
          {!parent && c.children.length > 0 ? (
            <button className="icon-btn small" aria-label={expanded.includes(c.categoryId) ? "Свернуть" : "Раскрыть"} aria-expanded={expanded.includes(c.categoryId)} onClick={() => toggle(c.categoryId)}>
              {expanded.includes(c.categoryId) ? <ChevronDown size={14} strokeWidth={2} aria-hidden="true" /> : <ChevronRight size={14} strokeWidth={2} aria-hidden="true" />}
            </button>
          ) : (
            <span className="icon-gap" />
          )}
          {parent?.categoryId === c.categoryId ? (
            <span><LookMark look={look} size={20} />{c.name}</span>
          ) : (
            <button type="button" className="link cat-link" data-report-source={`category-${c.categoryId}`} title="Показать связанные операции" onClick={() => go(c)}>
              <LookMark look={look} size={20} />
              {c.name}
            </button>
          )}
        </span>
        {!fallback && <><span className="cat-bar" aria-hidden="true">
          <span
            className={kind === "income" ? "bar-fill income" : "bar-fill"}
            style={{ width: `${max ? (c.amount / max) * 100 : 0}%`, background: look.color ? colorVar(look.color) : undefined }}
          />
        </span>
        <span className="percent" data-testid="share">
          {c.percent} %
        </span></>}
        <span className="num">
          <M amount={c.amount} currencyCode={r?.baseCurrency} />
        </span>
      </li>
    );
  };

  const rows = r && r.items.length > 0 && (
    <div className="card reports-categories">
      <h2>{kind === "expense" ? "Расходы по категориям" : "Доходы по категориям"}</h2>
      {fallback && <p className="muted">{fallback}</p>}
      <ul className={fallback ? "cat-report signed-values" : "cat-report"} data-testid="structure">
        {r.items.map((c) => [row(c), ...(expanded.includes(c.categoryId) ? c.children.map((x) => row(x, c)) : [])])}
      </ul>
      <div className="table-foot muted">
        Итого: <M amount={r.total} currencyCode={r.baseCurrency} />. Категории открывают операции с выбранными счётом и тегом.
      </div>
    </div>
  );

  return (
    <div className="reports-structure">
      <div className="filters-row reports-controls">
        <div className="tabs small motion-segments" role="group" aria-label="Тип операций">
          {(["expense", "income"] as CategoryKind[]).map((k) => (
            <button key={k} className={kind === k ? "tab active" : "tab"} aria-pressed={kind === k} onClick={() => update({ categoryKind: k })}>
              {k === "expense" ? "Расходы" : "Доходы"}
            </button>
          ))}
        </div>
        <ReportFilterBar value={filter} onChange={(value) => update({ filter: value })} />
        <span className="spacer" />
        <ChartKindTabs value={chart} onChange={setChart} testid="structure-chart" options={[["bars", "Полосы"], ["donut", "Доли"]]} />
      </div>
      <ChartStatus query={report} loading="Загружаем разбивку по категориям…" />
      {r && <MissingChartRates rates={r.missingRates} />}
      {r && r.items.length === 0 && <p className="muted">{r.missingRates.length ? "Нет операций с известным курсом." : "За этот период операций нет."}</p>}
      {r && r.items.length > 0 && <div className={dailyRanges ? "reports-visuals paired" : "reports-visuals"}>
        {dailyRanges && <ReportDailySpend
          key={JSON.stringify([period.start, period.end, filter])}
          period={period} ranges={dailyRanges} fullMonth={reportContext.kind === "month"}
          filter={filter} report={r} view={daily} setView={setDaily}
          open={(day, last = day) => openOperations(reportExpenseFilter({ from: day, to: last }, filter), "daily-" + day)} />}
        {showDonut ? <section className="card reports-ring">
          <h2>{kind === "expense" ? "Структура трат" : "Структура доходов"}</h2>
          <Donut key={JSON.stringify([period.start, period.end, filter, kind])}
            items={r.items} total={r.total} currencyCode={r.baseCurrency} activeId={pointed ?? focused}
            onPoint={setPointed} categories={catMap} onPick={go} />
        </section> : rows}
      </div>}
      {showDonut && rows}
    </div>
  );
}

/** Р12 «Доли»: кольцо по категориям верхнего уровня; щелчок — операции категории. */
// Автопрокрутка при Tab может поменять строку под неподвижной мышью.
function pointerMoved(e: React.PointerEvent) {
  return e.pointerType !== "touch" && (e.movementX !== 0 || e.movementY !== 0);
}

function Donut({ items: all, total, currencyCode, activeId, onPoint, categories, onPick }: {
  items: CategoryItem[]; total: number; activeId: string | null; onPoint: (id: string | null) => void;
  categories: Map<string, Category>; onPick: (c: CategoryItem) => void; currencyCode: string;
}) {
  // Нулевая категория остаётся в списке с 0 %, у неё нет дуги.
  const items = all.filter((c) => c.amount > 0);
  if (items.length === 0) return null;
  const R = 83;
  const r0 = 59;
  const C = 90;
  let acc = 0;
  const arcs = items.map((c, i) => {
    const a0 = (acc / total) * Math.PI * 2;
    acc += c.amount;
    const a1 = (acc / total) * Math.PI * 2;
    const pt = (a: number, rad: number) => `${C + rad * Math.sin(a)} ${C - rad * Math.cos(a)}`;
    const large = a1 - a0 > Math.PI ? 1 : 0;
    // Полный круг одной категорией — два полукруга.
    const d =
      items.length === 1
        ? `M${pt(0, R)} A${R} ${R} 0 1 1 ${pt(Math.PI, R)} A${R} ${R} 0 1 1 ${pt(0, R)} M${pt(0, r0)} A${r0} ${r0} 0 1 0 ${pt(Math.PI, r0)} A${r0} ${r0} 0 1 0 ${pt(0, r0)}Z`
        : `M${pt(a0, R)} A${R} ${R} 0 ${large} 1 ${pt(a1, R)} L${pt(a1, r0)} A${r0} ${r0} 0 ${large} 0 ${pt(a0, r0)}Z`;
    const look = lookOf(c.categoryId, categories);
    return { c, look, color: colorVar(look.color ?? CATEGORY_COLORS[i % CATEGORY_COLORS.length]), d };
  });
  const h = all.find(c => c.categoryId === activeId);
  return (
    <div className="share-donut" data-testid="structure-donut" onMouseLeave={() => onPoint(null)}>
      <div className="reports-donut">
        <svg viewBox="0 0 180 180" role="img" aria-label="Доли категорий">
          {arcs.map(({ c, color, d }) => (
            <path key={c.categoryId} d={d} fill={color} fillRule="evenodd" className={activeId === c.categoryId ? "donut-arc active" : "donut-arc"} onPointerMove={e => { if (pointerMoved(e)) onPoint(c.categoryId); }} onClick={() => onPick(c)}>
              <title>
                {c.name}: {c.percent} %
              </title>
            </path>
          ))}
          <RingDividers amounts={items.map(c => c.amount)} total={total} center={C} inner={r0} outer={R} startAngle={-90} />
        </svg>
        <div className="reports-donut-caption">
          <span className="donut-sub">{h ? h.name : "Всего"}</span>
          <b className="donut-main">{h ? `${h.percent} %` : <M amount={total} currencyCode={currencyCode} />}</b>
        </div>
      </div>
      <ul className="category-legend">
        {arcs.slice(0, 8).map(({ c, look, color }) => (
          <li key={c.categoryId} onPointerMove={e => { if (pointerMoved(e)) onPoint(c.categoryId); }}>
            <button type="button" className="report-legend-item" onClick={() => onPick(c)}
              onFocus={() => onPoint(c.categoryId)} onBlur={() => onPoint(null)}>
              {(!look.icon || !look.color) && <i className="category-legend-key" aria-hidden="true" style={{ background: color }} />}
              <CategoryBadge look={look} name={c.name} amount={<M amount={c.amount} currencyCode={currencyCode} />} />
            </button>
          </li>
        ))}
        {items.length > 8 && <li className="muted">и ещё {items.length - 8}</li>}
      </ul>
    </div>
  );
}

function monthsRange(kind: Kind, period: Period): [string, string] {
  if (kind === "month") return [shiftMonth(period.month, -11), period.month];
  if (kind === "custom") return [period.start.slice(0, 7), period.end.slice(0, 7)];
  // Квартал и год: месяцы, которые заканчиваются внутри периода.
  const months = kind === "quarter" ? 3 : 12;
  const [y, m] = period.month.split("-").map(Number);
  const first = kind === "quarter" ? Math.floor((m - 1) / 3) * 3 + 1 : 1;
  const from = `${y}-${String(first).padStart(2, "0")}`;
  return [from, shiftMonth(from, months - 1)];
}

function Months({ period, kind, filter, onFilter, openOperations, onDraft, history }: {
  period: Period; kind: Kind; filter: ReportFilter; onFilter: (filter: ReportFilter) => void;
  openOperations: OpenOperations; onDraft: (d: Partial<Figure>) => void; history: ChartHistory;
}) {
  const [from, to] = monthsRange(kind, period);
  useEffect(() => onDraft?.({ accountId: filter.accountId ?? null, tagId: filter.tagId ?? null }), [filter, onDraft]);
  const [chart, setChart] = useChartKind("months");
  const report = useQuery({ queryKey: ["reportByMonth", from, to, filter], queryFn: () => api.reportByMonth(from, to, filter) });
  const openMonth = (month: Period, type?: CategoryKind) => openOperations({
    ...filter, dateFrom: month.start, dateTo: month.end, types: type ? [type] : undefined, counted: type ? true : undefined,
  }, `month-${month.month}-${type ?? "all"}`);
  const r = report.data;
  return (
    <div className="card">
      <h2>
        Доходы и расходы по месяцам: {monthTitle(from).toLowerCase()} – {monthTitle(to).toLowerCase()}
      </h2>
      <div className="filters-row reports-controls">
        <ReportFilterBar value={filter} onChange={onFilter} />
        <span className="spacer" />
        <ChartKindTabs value={chart} onChange={setChart} testid="months-chart" options={[["bars", "Столбцы"], ["line", "Линия"]]} />
      </div>
      <ChartStatus query={report} loading="Загружаем данные по месяцам…" />
      {r && (
        <>
          <MonthsChart key={JSON.stringify([from, to, filter.accountId, filter.tagId, r.baseCurrency])} r={r} line={chart === "line"}
            history={history} scope={JSON.stringify([kind, filter.accountId, filter.tagId])} />
          <table className="table months-table" data-testid="months">
            <thead>
              <tr>
                <th>Месяц</th>
                <th className="num">Доходы</th>
                <th className="num">Расходы</th>
                <th className="num">Сальдо</th>
                <th className="num">Норма сбережений</th>
              </tr>
            </thead>
            <tbody>
              {r.months.map((m) => (
                <tr
                  key={m.period.month}
                  className="clickable"
                  data-testid="month-row"
                  data-month={m.period.month}
                  title="Показать все операции по дате записи за месяц"
                  onClick={() => openMonth(m.period)}
                >
                  <td className="main">
                    <button type="button" className="link" data-report-source={`month-${m.period.month}-all`} title="Показать все операции по дате записи за месяц" onClick={(e) => {
                      e.stopPropagation();
                      openMonth(m.period);
                    }}>
                      {monthTitle(m.period.month)}
                    </button>
                  </td>
                  <td className="num plus">
                    <button type="button" className="link" data-report-source={`month-${m.period.month}-income`} title="Показать операции по доходам" onClick={(e) => {
                      e.stopPropagation();
                      openMonth(m.period, "income");
                    }}>
                      <M amount={m.income} currencyCode={r.baseCurrency} />
                      <span className="sr-only"> — открыть доходы за {monthTitle(m.period.month)}</span>
                    </button>
                  </td>
                  <td className="num">
                    <button type="button" className="link" data-report-source={`month-${m.period.month}-expense`} title="Показать операции по расходам" onClick={(e) => {
                      e.stopPropagation();
                      openMonth(m.period, "expense");
                    }}>
                      <M amount={m.expense} currencyCode={r.baseCurrency} />
                      <span className="sr-only"> — открыть расходы и возвраты за {monthTitle(m.period.month)}</span>
                    </button>
                  </td>
                  <td className={m.balance < 0 ? "num over" : "num"}>
                    <M amount={m.balance} signed currencyCode={r.baseCurrency} />
                  </td>
                  <td className="num">{m.savingsRate == null ? "—" : `${m.savingsRate} %`}</td>
                </tr>
              ))}
              <tr className="total-row">
                <td className="main">Итого</td>
                <td className="num plus">
                  <M amount={r.income} currencyCode={r.baseCurrency} />
                </td>
                <td className="num">
                  <M amount={r.expense} currencyCode={r.baseCurrency} />
                </td>
                <td className={r.balance < 0 ? "num over" : "num"}>
                  <M amount={r.balance} signed currencyCode={r.baseCurrency} />
                </td>
                <td className="num" data-testid="months-savings-rate">
                  {r.savingsRate == null ? "—" : `${r.savingsRate} %`}
                </td>
              </tr>
            </tbody>
          </table>
        </>
      )}
    </div>
  );
}

const W = 900;
const H = 220;
const PAD_B = 24;

/** Столбцы «доходы / расходы» по месяцам; ось одна, подписи в тексте, подсказка при наведении. */
export function MonthsChart({ r, line = false, history, scope = "" }: { r: MonthsReport; line?: boolean; history: ChartHistory; scope?: string }) {
  const [pointed, setPointed] = useState<string | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const [tabMonth, setTabMonth] = useState<string | null>(null);
  const svg = useRef<SVGSVGElement>(null);
  const tipId = useId();
  const expensePattern = useId();
  const settings = useSettings().data;
  const minorUnits = useCurrencies().data?.find(c => c.code === r.baseCurrency)?.minorUnits;
  const selectedIndex = r.months.findIndex(m => m.period.start === (pointed ?? focused));
  const selected = r.months[selectedIndex];
  const { min, max, step } = netWorthScale(r.months.flatMap(m => [m.income, m.expense]), 3);
  const ticks = Array.from({ length: Math.round((max - min) / step) + 1 }, (_, i) => min + i * step);
  const short = (v: number) => !settings || settings.hide_amounts === "1" ? "•••" : minorUnits == null ? "—" : axisLabel(v, minorUnits);
  const PAD_L = axisPad(ticks.map(short));
  const plotW = W - PAD_L - 8;
  const plotH = H - PAD_B - 12;
  const slot = plotW / Math.max(1, r.months.length);
  const barW = Math.min(18, slot * 0.38);
  const y = (v: number) => 12 + plotH - ((v - min) / (max - min)) * plotH;
  const generation = currentBudgetGeneration();
  // Долгий произвольный диапазон сразу показывает весь ряд, без сотен одновременных анимаций.
  const comparable = settings && settings.hide_amounts !== "1" && minorUnits != null && generation != null &&
    !r.missingRates.length && r.months.length <= 36;
  const domain = comparable ? JSON.stringify([generation, scope, line, r.baseCurrency, minorUnits, min, max, step, PAD_L, r.months.length]) : null;
  useLayoutEffect(() => animateMonthlySeries(svg.current, domain, history), [r.months, domain, history]);
  if (!r.months.length) return <><MissingChartRates rates={r.missingRates} /><p className="muted">Нет данных за выбранные месяцы.</p></>;
  const tabIndex = Math.max(0, r.months.findIndex(m => m.period.start === tabMonth));

  return (
    <div className={line ? "chart monthly-chart" : "chart monthly-chart monthly-bars"} onPointerLeave={() => setPointed(null)}>
      <MissingChartRates rates={r.missingRates} />
      <div className="legend">
        <span>
          <i className="swatch income" /> Доходы
        </span>
        <span>
          <i className="swatch expense" /> Расходы
        </span>
        <span className="muted">{r.baseCurrency}</span>
      </div>
      <svg ref={svg} viewBox={`0 0 ${W} ${H}`} role="group" aria-label="Доходы и расходы по месяцам">
        {!line && <defs>
          <pattern id={expensePattern} patternUnits="userSpaceOnUse" width="5" height="5" patternTransform="rotate(35)">
            <rect width="5" height="5" fill="var(--series-expense)" />
            <path d="M0 0 V5" stroke="var(--card)" strokeWidth="1.5" />
          </pattern>
        </defs>}
        {ticks.map((t) => (
          <g key={t}>
            <line x1={PAD_L} x2={W - 8} y1={y(t)} y2={y(t)} className={t === 0 ? "grid zero" : "grid"} />
            <text x={PAD_L - 8} y={y(t) + 4} className="axis" textAnchor="end">
              {short(t)}
            </text>
          </g>
        ))}
        {line && (
          <>
            <path data-series="" d={r.months.map((m, i) => `${i ? "L" : "M"}${(PAD_L + slot * i + slot / 2).toFixed(1)} ${y(m.income).toFixed(1)}`).join(" ")} className="line-income" data-testid="months-line" />
            <path data-series="" d={r.months.map((m, i) => `${i ? "L" : "M"}${(PAD_L + slot * i + slot / 2).toFixed(1)} ${y(m.expense).toFixed(1)}`).join(" ")} className="line-expense" />
          </>
        )}
        {r.months.map((m, i) => {
          const cx = PAD_L + slot * i + slot / 2;
          return (
            <g key={m.period.start} tabIndex={tabIndex === i ? 0 : -1} role="img" aria-label={monthTitle(m.period.month)} aria-describedby={selected === m ? tipId : undefined}
              onPointerMove={e => { if (pointerMoved(e)) setPointed(m.period.start); }}
              onPointerDown={e => {
                if (e.pointerType !== "touch") return;
                e.preventDefault();
                setPointed(null);
                setFocused(previous => previous === m.period.start ? null : m.period.start);
              }}
              onFocus={() => { setPointed(null); setFocused(m.period.start); setTabMonth(m.period.start); }} onBlur={() => setFocused(null)}
              onKeyDown={e => {
                if (e.key === "Escape") { setPointed(null); setFocused(null); return; }
                let next: number;
                switch (e.key) {
                  case "ArrowLeft": next = Math.max(0, i - 1); break;
                  case "ArrowRight": next = Math.min(r.months.length - 1, i + 1); break;
                  case "Home": next = 0; break;
                  case "End": next = r.months.length - 1; break;
                  default: return;
                }
                e.preventDefault();
                setPointed(null);
                setFocused(r.months[next].period.start);
                setTabMonth(r.months[next].period.start);
                svg.current?.querySelectorAll<SVGGElement>("g[tabindex]")[next]?.focus();
              }}>
              <rect x={cx - slot / 2} y={0} width={slot} height={H} className={selected === m ? "hit active" : "hit"} />
              {!line && <path data-series="" d={bar(cx - barW - 1, barW, y(m.income), y(0))} className="bar-income" />}
              {!line && <path data-series="" d={bar(cx + 1, barW, y(m.expense), y(0))} className="bar-expense" style={{ fill: `url(#${expensePattern})` }} />}
              {line && <circle data-series="" cx={cx} cy={y(m.income)} r={selected === m ? 4.5 : 3} className="dot-income" />}
              {line && <circle data-series="" cx={cx} cy={y(m.expense)} r={selected === m ? 4.5 : 3} className="dot-expense" />}
              <text x={cx} y={H - 6} className="axis" textAnchor="middle">
                {monthTitle(m.period.month).slice(0, 3)}
              </text>
            </g>
          );
        })}
      </svg>
      {selected && (
        <div role="tooltip" id={tipId} className="tooltip" style={{ left: `${((PAD_L + slot * selectedIndex + slot / 2) / W) * 100}%` }}>
          <div className="main">{monthTitle(selected.period.month)}</div>
          <div>
            <i className="swatch income" /> Доходы <M amount={selected.income} currencyCode={r.baseCurrency} />
          </div>
          <div>
            <i className="swatch expense" /> Расходы <M amount={selected.expense} currencyCode={r.baseCurrency} />
          </div>
          <div className="muted">
            Сальдо <M amount={selected.balance} signed currencyCode={r.baseCurrency} />
          </div>
        </div>
      )}
    </div>
  );
}

/** Свободный конец столбца скруглён по обе стороны нулевой оси. */
function bar(x: number, w: number, top: number, base: number) {
  const h = base - top;
  const rr = Math.min(4, w / 2, Math.abs(h));
  const corner = top + Math.sign(h) * rr;
  return `M${x},${base}V${corner}Q${x},${top} ${x + rr},${top}H${x + w - rr}Q${x + w},${top} ${x + w},${corner}V${base}Z`;
}

function Balances({ period, date: selected, onDate }: { period: Period; date: string | null; onDate: (date: string) => void }) {
  const t = today();
  const date = selected ?? (period.end < t ? period.end : t);
  const report = useQuery({ queryKey: ["reportBalances", date], queryFn: () => api.reportBalances(date), enabled: !!date });
  const showTransactions = useUi((u) => u.showTransactions);
  const r = report.data;
  return (
    <div className="card">
      <div className="screen-head">
        <h2>
          Остатки по счетам
          <Hint of="reports.balances" />
        </h2>
        <label className="check">
          на дату
          <input type="date" name="balancesDate" value={date} onChange={(e) => e.target.value && onDate(e.target.value)} />
        </label>
      </div>
      {report.error && <p className="error">{String(report.error)}</p>}
      {r && r.rows.length === 0 && <p className="muted">На эту дату счетов ещё не было.</p>}
      {r && r.rows.length > 0 && (
        <table className="table" data-testid="balances">
          <tbody>
            {r.rows.map((a) => (
              <tr
                key={a.accountId}
                className={a.archived ? "clickable archived" : "clickable"}
                data-testid="balance-row"
                data-account={a.name}
                title="Показать операции счёта до этой даты"
                onClick={() => showTransactions({ accountId: a.accountId, dateTo: date })}
              >
                <td>
                  <div className="main">{a.name}</div>
                  <div className="sub">
                    {ACCOUNT_TYPES[a.type as keyof typeof ACCOUNT_TYPES] ?? a.type}
                    {!a.includeInTotal && " · не в общем балансе"}
                  </div>
                </td>
                <td className="num">
                  <Money amount={a.balance} symbol={a.currencySymbol} minorUnits={a.minorUnits} />
                </td>
                <td className="num muted">
                  {a.currencyCode !== r.baseCurrency && (a.baseValue == null ? "нет курса" : <M amount={a.baseValue} />)}
                </td>
              </tr>
            ))}
            <tr className="total-row">
              <td className="main">Итого в общем балансе</td>
              <td className="num" data-testid="balances-total">
                <M amount={r.total} />
              </td>
              <td />
            </tr>
          </tbody>
        </table>
      )}
      {r && r.missingRates.length > 0 && <p className="hint warn">Нет курса для {r.missingRates.join(", ")} на эту дату: такие счета не вошли в итог.</p>}
    </div>
  );
}
