// Экран «Взгляд вперёд» (0.18): прогноз остатка на 12 месяцев со сценариями
// «что если» и поток денег за месяц или год. Всё считает ядро (forecast.rs).
import { useQuery } from "@tanstack/react-query";
import { Fragment, useEffect, useId, useRef, useState, type FormEvent } from "react";
import { ChevronDown, ChevronLeft, ChevronRight, X } from "lucide-react";
import { AmountInput, Field } from "../components/Fields";
import { DailyScenario } from "../components/DailyScenario";
import { Hint } from "../components/Hint";
import { ErrorText, Modal } from "../components/Modal";
import { BaseMoney as M } from "../components/Money";
import { ScreenTitle } from "../components/SectionIcon";
import { api, type ChangeInput, type ChangeKind, type Forecast as ForecastData, type ForecastItem, type ForecastMonth, type MoneyFlow, type Scenario } from "../lib/api";
import { formatDate, monthTitle, shiftMonth, today } from "../lib/dates";
import { CHANGE_KINDS, chartPoints, describeChange, flowIsEmpty, flowLayout, genitive, goalText, monthsText, prepositional, presets, ribbon, sameForecastBasis, scenarioChange, scenarioRow, seasonText, type FlowBand, type ScenarioRow } from "../lib/forecast";
import { useFine } from "../lib/fine";
import { formatMoney, HIDDEN_AMOUNT } from "../lib/money";
import { chartScrub } from "../lib/chartScrub";
import { axisLabel, axisPad, netWorthScale } from "../lib/netWorth";
import { useMonthOf, useSettings } from "../lib/queries";
import { useUi } from "../lib/store";
import { useAction } from "../lib/useAction";
import "./secondaryScreens.css";

type Tab = "forecast" | "daily" | "flow";

export function Forecast() {
  const [tab, setTab] = useState<Tab>("forecast");
  return (
    <section className="screen secondary-screen forecast-screen">
      <div className="screen-head">
        <ScreenTitle id="forecast" />
        <div className="tabs fit forecast-tabs secondary-screen-tabs motion-segments" role="tablist" aria-label="Вид прогноза">
          <button role="tab" aria-selected={tab === "forecast"} className={tab === "forecast" ? "tab active" : "tab"} onClick={() => setTab("forecast")} data-testid="tab-forecast">
            Прогноз и «что если»
          </button>
          <button role="tab" aria-selected={tab === "daily"} className={tab === "daily" ? "tab active" : "tab"} onClick={() => setTab("daily")} data-testid="tab-daily">
            По дням
          </button>
          <button role="tab" aria-selected={tab === "flow"} className={tab === "flow" ? "tab active" : "tab"} onClick={() => setTab("flow")} data-testid="tab-flow">
            Поток денег
          </button>
        </div>
      </div>
      {tab === "forecast" ? <ForecastTab /> : tab === "daily" ? <DailyScenario /> : <FlowTab />}
    </section>
  );
}

// ---------------------------------------------------------------------------
// Прогноз

const SCENARIO_KEY = "pt.forecast.scenario";
/** Р16: второй сценарий — третьей линией на том же графике. */
const SECOND_KEY = "pt.forecast.scenario2";
/** Р15: горизонт прогноза. */
const MONTHS_KEY = "pt.forecast.months";
const HORIZONS = [3, 6, 12, 24, 60] as const;

function stored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function store(key: string, v: string | null) {
  try {
    if (v) localStorage.setItem(key, v);
    else localStorage.removeItem(key);
  } catch {
    /* без запоминания */
  }
}

const storedScenario = () => stored(SCENARIO_KEY);

function storedMonths(): number {
  const v = Number(stored(MONTHS_KEY));
  return (HORIZONS as readonly number[]).includes(v) ? v : 12;
}

/** «12 месяцев», «3 месяца», «5 лет». */
export function horizonText(n: number): string {
  if (n === 60) return "5 лет";
  if (n === 24) return "2 года";
  return `${n} ${n === 3 ? "месяца" : "месяцев"}`;
}

function ForecastTab() {
  const [scenarioId, setScenarioIdState] = useState<string | null>(storedScenario);
  const setScenarioId = (id: string | null) => {
    setScenarioIdState(id);
    store(SCENARIO_KEY, id);
  };
  const [secondId, setSecondIdState] = useState<string | null>(() => stored(SECOND_KEY));
  const setSecondId = (id: string | null) => {
    setSecondIdState(id);
    store(SECOND_KEY, id);
  };
  const [months, setMonthsState] = useState(storedMonths);
  const setMonths = (n: number) => {
    setMonthsState(n);
    store(MONTHS_KEY, String(n));
  };
  const scenarios = useQuery({ queryKey: ["scenarios"], queryFn: api.listScenarios });
  // Удалённый сценарий больше не выбран.
  const known = scenarios.data?.some((s) => s.id === scenarioId) ?? true;
  const active = known ? scenarioId : null;
  const second = active && secondId && secondId !== active && scenarios.data?.some((s) => s.id === secondId) ? secondId : null;
  const q = useQuery({ queryKey: ["forecast", active, months], queryFn: () => api.forecast(active, months) });
  const q2 = useQuery({ queryKey: ["forecast", second, months], queryFn: () => api.forecast(second, months), enabled: !!second });
  const [editing, setEditing] = useState<Scenario | "new" | null>(null);
  const f = q.data;
  const comparison = second ? q2.data : undefined;
  const outdated = !!(f && comparison && !sameForecastBasis(f, comparison));

  return (
    <>
      <div className="card scenario-bar" data-testid="scenario-bar">
        <span className="scenario-label">
          Что если
          <Hint of="forecast.scenario" />
        </span>
        <div className="fc-chips">
          <button className={active == null ? "fc-chip active" : "fc-chip"} onClick={() => setScenarioId(null)} data-testid="scenario-none">
            Как сейчас
          </button>
          {scenarios.data?.map((s) => (
            <span key={s.id} className={active === s.id ? "fc-chip active with-edit" : "fc-chip with-edit"}>
              <button className="fc-chip-main" onClick={() => setScenarioId(s.id)} data-testid="scenario-chip">
                {s.name}
              </button>
              <button className="fc-chip-edit" disabled={!f} onClick={() => setEditing(s)} aria-label={`Изменить сценарий «${s.name}»`} title="Изменить">
                ✎
              </button>
            </span>
          ))}
          <button className="btn small" disabled={!f} onClick={() => setEditing("new")} data-testid="scenario-new">
            + Сценарий
          </button>
        </div>
        {active && (scenarios.data?.length ?? 0) > 1 && (
          <label className="inline-field" title="Второй сценарий — ещё одной линией на графике">
            <span className="muted">и сравнить с</span>
            <select name="scenario2" data-testid="scenario-second" value={second ?? ""} onChange={(e) => setSecondId(e.target.value || null)}>
              <option value="">—</option>
              {scenarios.data
                ?.filter((s) => s.id !== active)
                .map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
            </select>
          </label>
        )}
        <div className="tabs small" role="group" aria-label="На сколько вперёд" data-testid="fc-horizon">
          {HORIZONS.map((n) => (
            <button key={n} type="button" className={months === n ? "tab active" : "tab"} aria-pressed={months === n} onClick={() => setMonths(n)} data-testid={`fc-horizon-${n}`}>
              {n === 60 ? "5 лет" : n === 24 ? "2 года" : `${n} мес.`}
            </button>
          ))}
        </div>
      </div>

      {q.error && <p className="error">{String(q.error)}</p>}
      {second && (outdated || q2.isError) && <p role="status">
        {q2.isError ? "Не удалось получить второй прогноз." : "Для сравнения нужно пересчитать оба сценария на одну дату."}{" "}
        <button className="link" type="button" disabled={q.isFetching || q2.isFetching}
          onClick={() => { void q.refetch(); void q2.refetch(); }}>Обновить сравнение</button>
      </p>}
      {f && <ForecastView f={f} second={!outdated && !q2.isError ? comparison ?? null : null} />}
      {editing && f && (
        <ScenarioForm
          scenario={editing === "new" ? null : editing}
          firstMonth={f.months[0].month}
          currency={f}
          onClose={() => setEditing(null)}
          onSaved={(id) => setScenarioId(id)}
          onDeleted={() => setScenarioId(null)}
        />
      )}
    </>
  );
}

function ForecastView({ f, second }: { f: ForecastData; second: ForecastData | null }) {
  const settings = useSettings().data;
  const showAmounts = !!settings && settings.hide_amounts !== "1";
  const last = f.months[f.months.length - 1];
  const withScenario = f.scenarioId != null;
  const end = withScenario && last.scenario ? last.scenario.closing : last.closing;
  const lowest = withScenario ? (f.scenarioLowestBalance ?? f.lowestBalance) : f.lowestBalance;
  const lowestMonth = withScenario ? lowestScenarioMonth(f) : f.lowestMonth;
  const short = withScenario ? f.scenarioShortMonth : f.shortMonth;
  const shortClosing = short ? closingOf(f, short, withScenario) : null;

  return (
    <>
      <div className="tiles">
        <div className="card tile" data-testid="fc-now">
          <div className="tile-label">Сейчас</div>
          <div className="tile-value">
            <M amount={f.liquid} />
          </div>
          <div className="hint">наличные, карты и вклады</div>
        </div>
        <div className="card tile" data-testid="fc-end">
          <div className="tile-label">Через {horizonText(f.months.length)}</div>
          <div className={end < 0 ? "tile-value over" : "tile-value"}>
            <M amount={end} />
          </div>
          <div className="hint">
            на конец {genitive(last.month)} · <M amount={end - f.liquid} signed />
          </div>
        </div>
        <div className="card tile" data-testid="fc-lowest">
          <div className="tile-label">Самый низкий остаток</div>
          <div className={lowest < 0 ? "tile-value over" : "tile-value"}>
            <M amount={lowest} />
          </div>
          <div className="hint">в конце {genitive(lowestMonth)}</div>
        </div>
        <div className="card tile" data-testid="fc-cushion">
          <div className="tile-label">
            Хватит на
            <Hint of="forecast.cushion" />
          </div>
          <div className="tile-value">{f.cushionTenths == null ? <span className="muted">—</span> : `${(f.cushionTenths / 10).toLocaleString("ru-RU")} мес.`}</div>
          <div className="hint">обычных трат без доходов</div>
        </div>
      </div>

      {short ? (
        <div className="card fc-alert warn" data-testid="fc-short">
          <strong>В {prepositional(short)} денег может не хватить.</strong> К концу месяца остаток уйдёт в минус: {shortClosing != null && <M amount={shortClosing} />}. Посмотрите, какие платежи можно перенести, или добавьте сценарий.
        </div>
      ) : (
        <div className="card fc-alert ok" data-testid="fc-ok">
          Денег хватает на все {horizonText(f.months.length)}{withScenario ? ` и в сценарии «${f.scenarioName}»` : ""}.
        </div>
      )}

      <div className="card">
        <div className="screen-head">
          <h2>
            Остаток на конец месяца
            <Hint of="forecast.chart" />
          </h2>
          {withScenario && (
            <div className="fc-legend">
              <span className="fc-key base" /> как сейчас <span className="fc-key scenario" /> {f.scenarioName}
              {second?.scenarioName && (
                <>
                  <span className="fc-key second" /> {second.scenarioName}
                </>
              )}
            </div>
          )}
        </div>
        <ForecastChart f={f} second={second} showAmounts={showAmounts} />
        {f.goals.length > 0 && (
          <ul className="fc-goals" data-testid="fc-goals">
            {f.goals.map((g) => (
              <li key={g.id} className={g.free >= 0 ? "ok" : "over"}>
                <span className="fc-goal-key" /> {showAmounts ? goalText(g, f.currencySymbol, f.minorUnits) : `${g.name} к ${formatDate(g.deadline)} · сумма скрыта`}
              </li>
            ))}
          </ul>
        )}
      </div>

      <MonthsTable f={f} second={second} showAmounts={showAmounts} />
      <HowCounted f={f} />
    </>
  );
}

function lowestScenarioMonth(f: ForecastData): string {
  let best = f.months[0];
  for (const m of f.months) if ((m.scenario?.closing ?? m.closing) < (best.scenario?.closing ?? best.closing)) best = m;
  return best.month;
}

function closingOf(f: ForecastData, month: string, scenario: boolean): number | null {
  const m = f.months.find((x) => x.month === month);
  if (!m) return null;
  return scenario && m.scenario ? m.scenario.closing : m.closing;
}

const W = 900;
const H = 260;
const PAD_R = 12;
const PAD_T = 12;
const PAD_B = 24;

function ForecastChart({ f, second, showAmounts }: { f: ForecastData; second: ForecastData | null; showAmounts: boolean }) {
  const [month, setMonth] = useState<string | null>(null);
  const [showTip, setShowTip] = useState(false);
  const useCurrencyCode = useFine().code;
  const selected = month == null ? 0 : f.months.findIndex((item) => item.month === month) + 1;
  const selectStep = (step: number) => setMonth(step === 0 ? null : f.months[step - 1].month);
  const points = chartPoints(f);
  // Р16: второй сценарий — по тем же месяцам (прогноз тот же, другой сценарий поверх).
  const secondAt = (i: number): number | null => (!second ? null : i === 0 ? second.liquid : (second.months[i - 1]?.scenario?.closing ?? null));
  const values = [
    ...points.flatMap((p) => (p.scenario == null ? [p.base] : [p.base, p.scenario])),
    ...points.map((_, i) => secondAt(i)).filter((v): v is number => v != null),
    ...f.goals.map((g) => g.need),
  ];
  // Р15: при длинном горизонте подписываем не каждый месяц.
  const every = Math.ceil(points.length / 13);
  const { min, max, step } = netWorthScale(values);
  const ticks: number[] = [];
  for (let v = min; v <= max + step / 2; v += step) ticks.push(v);
  const short = (v: number) => (showAmounts ? axisLabel(v, f.minorUnits) : "•••");
  const PAD_L = axisPad(ticks.map(short));
  const plotW = W - PAD_L - PAD_R;
  const plotH = H - PAD_T - PAD_B;
  const slot = plotW / points.length;
  const x = (i: number) => PAD_L + slot * i + slot / 2;
  const y = (v: number) => PAD_T + plotH - ((v - min) / (max - min || 1)) * plotH;
  const path = (get: (i: number) => number) => points.map((_, i) => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(get(i)).toFixed(1)}`).join(" ");
  const base = path((i) => points[i].base);
  const area = `${base} L${x(points.length - 1).toFixed(1)} ${y(Math.max(min, 0)).toFixed(1)} L${x(0).toFixed(1)} ${y(Math.max(min, 0)).toFixed(1)} Z`;
  const scenario = f.scenarioId != null ? path((i) => points[i].scenario ?? points[i].base) : null;
  const secondLine = second ? path((i) => secondAt(i) ?? points[i].base) : null;
  const m: ForecastMonth | null = selected > 0 ? f.months[selected - 1] : null;
  const period = m ? monthTitle(m.month) : `Сейчас · ${formatDate(f.today)}`;
  const balances = [{ label: m ? "На конец месяца" : "Остаток", amount: points[selected].base }];
  if (m?.scenario) balances.push({ label: f.scenarioName ?? "Сценарий", amount: m.scenario.closing });
  const otherClosing = secondAt(selected);
  if (m && otherClosing != null) balances.push({ label: second?.scenarioName ?? "Второй сценарий", amount: otherClosing });
  const money = (amount: number) => formatMoney(amount, useCurrencyCode ? f.baseCurrency : f.currencySymbol, f.minorUnits);
  const spoken = showAmounts ? balances.map(({ label, amount }) => `${label} ${money(amount)}`).join(". ") : "Сумма скрыта";

  return (
    <div className="chart nw-chart fc-chart" data-testid="fc-chart">
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label="Прогноз остатка по месяцам"
        {...chartScrub(x(0), x(points.length - 1), points.length - 1, (step) => {
          selectStep(step);
          setShowTip(true);
        })}
        onPointerLeave={() => setShowTip(false)} onLostPointerCapture={() => setShowTip(false)}>
        {ticks.map((t) => (
          <g key={t}>
            <line x1={PAD_L} x2={W - PAD_R} y1={y(t)} y2={y(t)} className={t === 0 ? "grid zero" : "grid"} />
            <text x={PAD_L - 8} y={y(t) + 4} className="axis" textAnchor="end">
              {short(t)}
            </text>
          </g>
        ))}
        <path d={area} className="nw-area" />
        <path d={base} className="nw-line" pathLength={1} />
        {scenario && <path d={scenario} className="fc-scenario-line" />}
        {secondLine && <path d={secondLine} className="fc-second-line" data-testid="fc-second-line" />}
        {f.goals.map((g) => {
          const i = f.months.findIndex((m) => m.month === g.month) + 1;
          return (
            <g key={g.id} className={g.free >= 0 ? "fc-goal ok" : "fc-goal short"} data-testid="fc-goal-mark">
              <line x1={x(i)} x2={x(i)} y1={y(g.need)} y2={y(points[i].base)} />
              <path d={`M${x(i).toFixed(1)} ${(y(g.need) - 6).toFixed(1)} l6 6 l-6 6 l-6 -6 Z`} />
            </g>
          );
        })}
        {points.map((p, i) => (
          <g key={i}>
            {selected === i && <line className="fc-cursor" x1={x(i)} x2={x(i)} y1={PAD_T} y2={H - PAD_B} />}
            {(every === 1 || selected === i) && <circle cx={x(i)} cy={y(p.base)} r={selected === i ? 5 : 3} className={p.base < 0 ? "nw-dot neg" : "nw-dot"} />}
            {(every === 1 || selected === i) && p.scenario != null && i > 0 && <circle cx={x(i)} cy={y(p.scenario)} r={selected === i ? 5 : 3} className={p.scenario < 0 ? "fc-dot neg" : "fc-dot"} />}
            {i % every === 0 && (
              <text x={x(i)} y={H - 6} className="axis" textAnchor="middle">
                {every > 1 && i > 0 ? `${p.label} ${f.months[i - 1].month.slice(2, 4)}` : p.label}
              </text>
            )}
          </g>
        ))}
      </svg>
      <label className="fc-period">
        <span>{period}</span>
        <input type="range" aria-label="Месяц прогноза" data-testid="fc-month-slider" min={0} max={points.length - 1}
          step={1} value={selected} disabled={points.length < 2} aria-valuetext={`${period}. ${spoken}`}
          onChange={(event) => { setShowTip(false); selectStep(event.currentTarget.valueAsNumber); }} />
      </label>
      <div className="fc-period-balances" data-testid="fc-period-readout">
        {balances.map(({ label, amount }, index) => <span key={index}>{label} <b>{showAmounts ? money(amount) : HIDDEN_AMOUNT}</b></span>)}
      </div>
      {showTip && (
        <div className="tooltip nw-tip" style={{ left: `${Math.min(Math.max((x(selected) / W) * 100, 14), 86)}%` }} data-testid="fc-tip">
          {m ? (
            <>
              <div className="main">{monthTitle(m.month)}</div>
              <TipRow label="На начало" v={m.opening} />
              <TipRow label="Доходы" v={m.regularIncome + m.plannedIncome} />
              <TipRow label="Траты и платежи" v={-(m.regularExpense + m.plannedExpense)} />
              <div className="nw-tip-row total">
                <span>На конец</span>
                <M amount={m.closing} />
              </div>
              {m.scenario && (
                <div className="nw-tip-row scenario">
                  <span>{f.scenarioName}</span>
                  <M amount={m.scenario.closing} />
                </div>
              )}
              {otherClosing != null && (
                <div className="nw-tip-row second">
                  <span>{second?.scenarioName}</span>
                  <M amount={otherClosing} />
                </div>
              )}
              {f.goals
                .filter((g) => g.month === m.month)
                .map((g) => (
                  <div key={g.id} className={g.free >= 0 ? "nw-tip-row goal" : "nw-tip-row goal over"}>
                    <span>Цель «{g.name}»</span>
                    <M amount={g.need} />
                  </div>
                ))}
            </>
          ) : (
            <>
              <div className="main">Сейчас · {formatDate(f.today)}</div>
              <TipRow label="Наличные, карты и вклады" v={f.liquid} />
            </>
          )}
        </div>
      )}
    </div>
  );
}

function TipRow({ label, v }: { label: string; v: number }) {
  return (
    <div className="nw-tip-row">
      <span>{label}</span>
      <M amount={v} />
    </div>
  );
}

const ITEM_KIND: Record<ForecastItem["kind"], string> = {
  reminder: "напоминание",
  debt: "заём",
  planned: "запланировано",
  change: "сценарий",
};

function MonthsTable({ f, second, showAmounts }: { f: ForecastData; second: ForecastData | null; showAmounts: boolean }) {
  const [open, setOpen] = useState<string | null>(null);
  const detailPrefix = useId();
  const withScenario = f.scenarioId != null;
  return (
    <div className="card">
      <h2>
        По месяцам
        <Hint of="forecast.months" />
      </h2>
      <table className="table fc-table" data-testid="fc-table">
        <thead>
          <tr>
            <th>Месяц</th>
            <th className="num">Доходы</th>
            <th className="num">Траты и платежи</th>
            <th className="num">На конец</th>
            {withScenario && <th className="num">{f.scenarioName}</th>}
          </tr>
        </thead>
        <tbody>
          {f.months.map((m, i) => {
            const isOpen = open === m.month;
            const detailId = `${detailPrefix}-${m.month}`;
            const comparison = second?.months.find((month) => month.month === m.month)?.scenario;
            const season = (m.seasonIncome || m.seasonExpense) && (showAmounts
              ? seasonText(m.seasonIncome, m.seasonExpense, f.currencySymbol, f.minorUnits)
              : "как год назад. Сумма скрыта");
            const items = [...m.items, ...(m.scenario?.items ?? [])].sort((a, b) => a.date.localeCompare(b.date));
            return (
              <Fragment key={m.month}>
                <tr className={isOpen ? "clickable open" : "clickable"} data-testid="fc-row" onClick={(event) => {
                  // Щелчок по числу действует так же, как нажатие кнопки месяца.
                  if (event.target instanceof Element && !event.target.closest("button")) {
                    const button = event.currentTarget.querySelector("button");
                    button?.focus({ preventScroll: true });
                    button?.click();
                  }
                }}>
                  <td>
                    <button type="button" className="fc-month-toggle" aria-expanded={isOpen}
                      aria-controls={isOpen ? detailId : undefined} onClick={() => setOpen(isOpen ? null : m.month)}>
                      <span className="fc-caret">{isOpen ? <ChevronDown size={14} strokeWidth={2} aria-hidden="true" /> : <ChevronRight size={14} strokeWidth={2} aria-hidden="true" />}</span>
                      <span>{monthTitle(m.month)}{i === 0 && <span className="muted"> · с {formatDate(m.start)}</span>}</span>
                    </button>
                  </td>
                  <td className="num plus">
                    <M amount={m.regularIncome + m.plannedIncome} />
                  </td>
                  <td className="num">
                    <M amount={m.regularExpense + m.plannedExpense} />
                  </td>
                  <td className={m.closing < 0 ? "num over strong" : "num strong"}>
                    <M amount={m.closing} />
                  </td>
                  {withScenario && (
                    <td className={(m.scenario?.closing ?? 0) < 0 ? "num over" : "num"}>{m.scenario && <M amount={m.scenario.closing} />}</td>
                  )}
                </tr>
                {isOpen && (
                  <tr id={detailId} className="fc-detail">
                    <td colSpan={withScenario ? 5 : 4}>
                      <div className="fc-detail-grid">
                        <div>
                          <div className="fc-detail-row">
                            <span>На начало месяца</span>
                            <M amount={m.opening} />
                          </div>
                          {comparison && <div className="fc-detail-row" data-testid="fc-second-closing">
                            <span>{second?.scenarioName} · на конец месяца</span>
                            <M amount={comparison.closing} />
                          </div>}
                          {f.goals.filter((goal) => goal.month === m.month).map((goal) => (
                            <div className="fc-detail-row" key={goal.id}>
                              <span>Цель «{goal.name}»</span>
                              <M amount={goal.need} />
                            </div>
                          ))}
                          <div className="fc-detail-row">
                            <span>Обычные доходы {i === 0 ? "(ещё ожидаются)" : "(среднее)"}</span>
                            <M amount={m.regularIncome} />
                          </div>
                          <div className="fc-detail-row">
                            <span>Обычные траты {i === 0 ? "(ещё ожидаются)" : "(среднее)"}</span>
                            <M amount={-m.regularExpense} />
                          </div>
                          {!!season && (
                            <div className="hint" data-testid="fc-season">
                              Учтена сезонность, {season}
                            </div>
                          )}
                        </div>
                        <div>
                          {items.length === 0 ? (
                            <p className="muted">Платежей по датам нет.</p>
                          ) : (
                            items.map((it, k) => (
                              <div key={k} className={`fc-detail-row item ${it.kind}`}>
                                <span>
                                  {formatDate(it.date)} · {it.title} <span className="muted">· {ITEM_KIND[it.kind]}</span>
                                </span>
                                <M amount={it.amount} signed />
                              </div>
                            ))
                          )}
                        </div>
                      </div>
                    </td>
                  </tr>
                )}
              </Fragment>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function HowCounted({ f }: { f: ForecastData }) {
  return (
    <div className="card fc-how" data-testid="fc-how">
      <h2>Как считается</h2>
      <ul>
        <li>
          Старт — деньги на наличных, картах и вкладах «в общем балансе» сегодня: <M amount={f.liquid} />
          {f.excludedAccounts.length > 0 && <> (без {f.excludedAccounts.join(", ")})</>}.
        </li>
        <li>
          По датам: напоминания с суммой, платежи по графикам займов и запланированные операции.
        </li>
        {f.historyMonths > 0 ? (
          <li>
            Остальное — обычные доходы <M amount={f.avgIncome} /> и траты <M amount={f.avgExpense} /> в месяц: среднее за {monthsText(f.historyMonths)} без займов, поездок и событий
            {f.excludedCategories.length > 0 && <> и без категорий из напоминаний ({f.excludedCategories.join(", ")})</>}.
          </li>
        ) : (
          <li>Прошлых полных месяцев ещё нет: обычные доходы и траты появятся в прогнозе через месяц учёта.</li>
        )}
        {f.seasonal && (
          <li>
            Сезонность: учёт ведётся больше года, поэтому обычные доходы и траты за год разложены по месяцам так же, как год назад. Дорогой декабрь снова будет дороже, но не
            больше чем вдвое против обычного месяца, а за год сумма та же. Редкие и новые категории считаются ровно по среднему.
          </li>
        )}
        <li>Сценарий меняет только линию «что если», ваши данные он не трогает.</li>
      </ul>
      <AccountsPicker />
      {f.missingRates.length > 0 && <p className="hint warn">Нет курса для {f.missingRates.join(", ")}: такие суммы не вошли. Курс вводится в Настройках.</p>}
    </div>
  );
}

/** Какие быстрые счета входят в прогноз: по умолчанию все «в общем балансе». */
function AccountsPicker() {
  const list = useQuery({ queryKey: ["forecastAccounts"], queryFn: api.forecastAccounts }).data;
  const save = useAction(api.setForecastExcluded);
  if (!list || list.length < 2) return null;
  const left = list.filter((a) => a.included).length;
  const toggle = (id: string) => {
    const excluded = list.filter((a) => (a.id === id ? a.included : !a.included)).map((a) => a.id);
    if (excluded.length === list.length) return;
    save.run(excluded);
  };
  return (
    <div className="fc-accounts" data-testid="fc-accounts">
      <span className="hint">В прогнозе:</span>
      {list.map((a) => (
        <button
          key={a.id}
          className={a.included ? "fc-chip active" : "fc-chip"}
          onClick={() => toggle(a.id)}
          aria-pressed={a.included}
          // Последний счёт убрать нельзя: прогнозу не из чего считать. Кнопка не молчит, а объясняет.
          disabled={a.included && left === 1}
          title={a.included && left === 1 ? "Хотя бы один счёт должен остаться в прогнозе" : undefined}
          data-testid="fc-account"
        >
          {a.name}
        </button>
      ))}
      {left === 1 && <span className="hint">Хотя бы один счёт остаётся в прогнозе.</span>}
      <ErrorText error={save.error} />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Редактор сценария

function ScenarioForm({
  scenario,
  firstMonth,
  currency,
  onClose,
  onSaved,
  onDeleted,
}: {
  scenario: Scenario | null;
  firstMonth: string;
  currency: Pick<ForecastData, "baseCurrency" | "currencySymbol" | "minorUnits">;
  onClose: () => void;
  onSaved: (id: string) => void;
  onDeleted: () => void;
}) {
  const [name, setName] = useState(scenario?.name ?? "");
  const { minorUnits } = currency;
  const currencyLabel = useFine().code ? currency.baseCurrency : currency.currencySymbol;
  const settings = useSettings().data;
  const showAmounts = !!settings && settings.hide_amounts !== "1";
  const [rows, setRows] = useState<ScenarioRow[]>(() => scenario?.changes.map((c) => scenarioRow(c, minorUnits)) ?? []);
  const save = useAction(
    (input: { name: string; changes: ChangeInput[] }) => (scenario ? api.updateScenario(scenario.id, input).then(() => scenario.id) : api.createScenario(input)),
    (id) => {
      onSaved(id);
      onClose();
    },
    { singleSubmit: true },
  );
  const remove = useAction(
    () => api.deleteScenario(scenario!.id),
    () => {
      onDeleted();
      onClose();
    },
  );
  const set = (i: number, patch: Partial<ScenarioRow>) => setRows((rs) => rs.map((r, k) => (k === i ? { ...r, ...patch } : r)));
  const add = (c: ChangeInput) => {
    setRows((rs) => [...rs, scenarioRow(c, minorUnits)]);
    if (!name.trim()) setName(c.title);
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.run({ name, changes: rows.map((r) => scenarioChange(r, minorUnits)) });
  };

  return (
    <Modal title={scenario ? "Сценарий «что если»" : "Новый сценарий «что если»"} onClose={onClose} wide>
      <form onSubmit={submit} className="scenario-form" data-testid="scenario-form">
        <Field label="Название">{(id) => <input id={id} name="scenario-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="Например: ипотека с лета" autoFocus />}</Field>
        <div className="scenario-presets">
          <span className="muted">Быстро добавить:</span>
          {presets(firstMonth, minorUnits).map((p) => (
            <button type="button" key={p.label} className="fc-chip" onClick={() => add(p.change)} data-testid="scenario-preset">
              {p.label}
            </button>
          ))}
        </div>
        {rows.length === 0 && <p className="muted">Добавьте изменение кнопкой выше или «+ Изменение».</p>}
        {rows.map((r, i) => (
          <div key={i} className="scenario-row" data-testid="scenario-row">
            <select aria-label="Что меняется" value={r.kind} onChange={(e) => set(i, { kind: e.target.value as ChangeKind })}>
              {CHANGE_KINDS.map(([k, label]) => (
                <option key={k} value={k}>
                  {label}
                </option>
              ))}
            </select>
            <input aria-label="Подпись" className="scenario-title" value={r.title} onChange={(e) => set(i, { title: e.target.value })} placeholder="Подпись" />
            {r.kind === "once" || r.kind === "monthly" ? (
              <>
                <select aria-label="Трата или доход" value={r.sign} onChange={(e) => set(i, { sign: Number(e.target.value) as -1 | 1 })}>
                  <option value={-1}>трата</option>
                  <option value={1}>доход</option>
                </select>
                <label className="scenario-when">
                  <span className="sr-only">Сумма, </span>{currencyLabel}
                  {showAmounts ? (
                    <AmountInput name="scenario-amount" minorUnits={minorUnits} value={r.amount} onChange={(v) => set(i, { amount: v })} />
                  ) : (
                    <span className="amount-field"><input type="password" className="amount" name="scenario-amount" inputMode="decimal" autoComplete="off" value={r.amount} onChange={(e) => set(i, { amount: e.target.value })} /></span>
                  )}
                </label>
              </>
            ) : (
              <span className="scenario-pct">
                <input aria-label="Процент" name="scenario-percent" inputMode="decimal" value={r.percent} onChange={(e) => set(i, { percent: e.target.value })} placeholder="−100" />%
              </span>
            )}
            <label className="scenario-when">
              {r.kind === "once" ? "в" : "с"}
              <input type="month" aria-label="Месяц" value={r.startMonth} min={shiftMonth(firstMonth, -12)} onChange={(e) => set(i, { startMonth: e.target.value })} />
            </label>
            {r.kind !== "once" && (
              <label className="scenario-when">
                на
                <input aria-label="Сколько месяцев" inputMode="numeric" className="scenario-months" value={r.months} onChange={(e) => set(i, { months: e.target.value.replace(/\D/g, "") })} placeholder="все" />
                мес.
              </label>
            )}
            <button type="button" className="icon-btn" aria-label="Убрать изменение" onClick={() => setRows((rs) => rs.filter((_, k) => k !== i))}>
              <X size={16} strokeWidth={1.75} aria-hidden="true" />
            </button>
            <div className="scenario-desc muted">{previewText(scenarioChange(r, minorUnits), currencyLabel, minorUnits, showAmounts)}</div>
          </div>
        ))}
        <button
          type="button"
          className="btn small"
          onClick={() => setRows((rs) => [...rs, scenarioRow({ kind: "monthly", title: "", amount: null, percent: null, startMonth: firstMonth, months: null }, minorUnits)])}
          data-testid="scenario-add"
        >
          + Изменение
        </button>
        <ErrorText error={save.error ?? remove.error} />
        <div className="actions">
          {scenario && (
            <button type="button" className="btn danger" onClick={() => remove.run()} disabled={remove.busy}>
              Удалить
            </button>
          )}
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Отмена
          </button>
          <button type="submit" className="btn primary" aria-busy={save.busy} data-done={save.done || undefined} disabled={save.busy} data-testid="scenario-save">
            Сохранить
          </button>
        </div>
      </form>
    </Modal>
  );
}

function previewText(c: ChangeInput, currencyLabel: string, minorUnits: number, showAmounts: boolean): string {
  if ((c.kind === "once" || c.kind === "monthly") && !c.amount) return "";
  if ((c.kind === "income_pct" || c.kind === "expense_pct") && !c.percent) return "";
  return describeChange(c, currencyLabel, minorUnits, showAmounts);
}

// ---------------------------------------------------------------------------
// Поток денег

function FlowTab() {
  const current = useMonthOf(today()).data?.month;
  const [kind, setKind] = useState<"month" | "year">("month");
  const [month, setMonth] = useState<string | null>(null);
  useEffect(() => {
    // По умолчанию — прошлый полный месяц: текущий ещё не закончился.
    if (!month && current) setMonth(shiftMonth(current, -1));
  }, [current, month]);
  const q = useQuery({ queryKey: ["moneyFlow", kind, month], queryFn: () => api.moneyFlow(kind, month!), enabled: !!month });
  const step = kind === "month" ? 1 : 12;
  const title = month ? (kind === "month" ? monthTitle(month) : `${month.slice(0, 4)} год`) : "";

  return (
    <div className="card" data-testid="flow-card">
      <div className="screen-head">
        <h2>
          Поток денег
          <Hint of="forecast.flow" />
        </h2>
        <div className="period-nav">
          <div className="tabs small" role="tablist">
            <button role="tab" aria-selected={kind === "month"} className={kind === "month" ? "tab active" : "tab"} onClick={() => setKind("month")}>
              Месяц
            </button>
            <button role="tab" aria-selected={kind === "year"} className={kind === "year" ? "tab active" : "tab"} onClick={() => setKind("year")}>
              Год
            </button>
          </div>
          <button className="icon-btn" aria-label="Раньше" onClick={() => month && setMonth(shiftMonth(month, -step))}>
            <ChevronLeft size={18} strokeWidth={1.75} aria-hidden="true" />
          </button>
          <span className="period-title" data-testid="flow-title">
            {title}
          </span>
          <button className="icon-btn" aria-label="Позже" onClick={() => month && setMonth(shiftMonth(month, step))}>
            <ChevronRight size={18} strokeWidth={1.75} aria-hidden="true" />
          </button>
        </div>
      </div>
      {q.error && <p className="error">{String(q.error)}</p>}
      {q.data && <FlowChart f={q.data} />}
    </div>
  );
}

const FW = 900;
const FH = 340;
const NODE_W = 12;

function FlowChart({ f }: { f: MoneyFlow }) {
  const [hover, setHover] = useState<string | null>(null);
  const [group, setGroup] = useState<FlowBand | null>(null);
  const returnFocus = useRef<SVGElement | HTMLElement | null>(null);
  const showTransactions = useUi((s) => s.showTransactions);
  const settings = useSettings().data;
  const showAmounts = !!settings && settings.hide_amounts !== "1";
  const currencyLabel = useFine().code ? f.baseCurrency : f.currencySymbol;
  const missingRates = f.missingRates.length > 0 && <p className="hint warn">Нет курса для {f.missingRates.join(", ")}: такие суммы не вошли.</p>;
  if (flowIsEmpty(f)) return (
    <>
      <p className="muted" data-testid="flow-empty">
        {f.missingRates.length > 0 ? "За этот период нет сумм с доступным курсом." : "За этот период доходов, расходов и вложений нет."}
      </p>
      {missingRates}
    </>
  );
  const layout = flowLayout(f, FH - 20);
  const top = 10;
  const xl = 190;
  const xm = FW / 2 - NODE_W / 2;
  const xr = FW - 190 - NODE_W;
  const openCategory = (kind: "income" | "expense", id: string) => showTransactions({
    categoryId: id,
    dateFrom: f.period.start,
    dateTo: f.period.end,
    types: [kind],
    counted: true,
  });
  const activate = (b: FlowBand, trigger: SVGElement | HTMLElement) => {
    if (!b.node) return;
    if (b.node.children?.length) {
      returnFocus.current = trigger;
      setGroup(b);
    } else {
      openCategory(b.kind === "income" ? "income" : "expense", b.node.id);
    }
  };
  const closeGroup = () => {
    setGroup(null);
    returnFocus.current?.focus();
  };
  const actionLabel = (b: FlowBand) => b.node?.children?.length ? `Раскрыть состав «${b.name}»` : `Показать операции «${b.name}»`;
  const draw = (b: FlowBand, edge: "left" | "right") => {
    const left = edge === "left";
    const x = left ? xl : xr;
    const path = left
      ? ribbon(xl + NODE_W, top + b.y0, top + b.y1, xm, top + b.m0, top + b.m1)
      : ribbon(xm + NODE_W, top + b.m0, top + b.m1, xr, top + b.y0, top + b.y1);
    const state = hover == null || hover === b.key ? "" : " dim";
    return (
      <g
        key={b.key}
        className={b.node ? "flow-action" : undefined}
        role={b.node ? "button" : undefined}
        tabIndex={b.node ? 0 : undefined}
        aria-label={b.node ? actionLabel(b) : undefined}
        aria-haspopup={b.node?.children?.length ? "dialog" : undefined}
        onMouseEnter={() => setHover(b.key)}
        onFocus={() => setHover(b.key)}
        onBlur={() => setHover(null)}
        onClick={b.node ? (e) => activate(b, e.currentTarget) : undefined}
        onKeyDown={b.node ? (e) => {
          if (e.key !== "Enter" && e.key !== " ") return;
          e.preventDefault();
          activate(b, e.currentTarget);
        } : undefined}
      >
        <path d={path} className={`flow-band ${b.kind}${state}`} />
        <rect x={x} y={top + b.y0} width={NODE_W} height={Math.max(1, b.y1 - b.y0)} rx={3} className={`flow-node ${b.kind}`} />
        <FlowLabel x={left ? xl - 8 : xr + NODE_W + 8} y={top + (b.y0 + b.y1) / 2} anchor={left ? "end" : "start"} name={b.name}
          amount={showAmounts ? `${axisLabel(b.amount, f.minorUnits)} ${currencyLabel}` : HIDDEN_AMOUNT} />
      </g>
    );
  };
  const entries = [...layout.left.map((b) => ({ b, direction: "Откуда" })), ...layout.right.map((b) => ({ b, direction: "Куда" }))];

  return (
    <>
      <div className="flow-totals">
        <span>
          Доходы <M amount={f.totalIncome} />
        </span>
        <span>
          Расходы <M amount={f.totalExpense} />
        </span>
        {f.invested !== 0 && (
          <span>
            В инвестиции <M amount={f.invested} />
          </span>
        )}
        <span className={f.saved < 0 ? "over" : "plus"}>
          {f.saved < 0 ? "Из накоплений" : "Осталось"} <M amount={Math.abs(f.saved)} />
        </span>
      </div>
      <div className="chart flow-chart" data-testid="flow-chart" onMouseLeave={() => setHover(null)}>
        <svg viewBox={`0 0 ${FW} ${FH}`} role="group" aria-label="Диаграмма потока денег">
          {layout.left.map((b) => draw(b, "left"))}
          {layout.right.map((b) => draw(b, "right"))}
          <rect x={xm} y={top} width={NODE_W} height={FH - 20} rx={3} className="flow-node mid" />
        </svg>
      </div>
      {missingRates}
      <details className="flow-details">
        <summary>Таблица потока</summary>
        <table className="table" data-testid="flow-table">
          <caption className="sr-only">Поток денег с {formatDate(f.period.start)} по {formatDate(f.period.end)}</caption>
          <thead><tr><th scope="col">Направление</th><th scope="col">Статья</th><th scope="col" className="num">Сумма</th></tr></thead>
          <tbody>
            {entries.map(({ b, direction }) => (
              <tr key={b.key}>
                <td>{direction}</td>
                <th scope="row">
                  {b.node ? (
                    <button type="button" className="link" aria-label={actionLabel(b)} aria-haspopup={b.node.children?.length ? "dialog" : undefined} onClick={(e) => activate(b, e.currentTarget)}>
                      {b.name}
                    </button>
                  ) : b.name}
                </th>
                <td className="num"><M amount={b.amount} /></td>
              </tr>
            ))}
          </tbody>
        </table>
        <p className="hint">Суммы рассчитаны в основной валюте по датам учёта. «Осталось» и «Из накоплений» показывают разницу между доходами, расходами и чистыми переводами в инвестиции.</p>
      </details>
      {group?.node?.children && (
        <Modal title={group.name} onClose={closeGroup}>
          {group.kind === "refunds" && <p className="hint">На сколько возвраты выше расходов по каждой категории.</p>}
          <table className="table">
            <thead><tr><th scope="col">Категория</th><th scope="col" className="num">Сумма</th></tr></thead>
            <tbody>
              {group.node.children.map((node, i) => (
                <tr key={node.id}>
                  <th scope="row">
                    <button type="button" className="link" autoFocus={i === 0} onClick={() => openCategory(group.kind === "income" ? "income" : "expense", node.id)}>
                      {node.name}
                    </button>
                  </th>
                  <td className="num"><M amount={group.kind === "refunds" ? -node.amount : node.amount} /></td>
                </tr>
              ))}
            </tbody>
          </table>
        </Modal>
      )}
    </>
  );
}

function FlowLabel({ x, y, anchor, name, amount }: { x: number; y: number; anchor: "start" | "end"; name: string; amount: string }) {
  return (
    <text x={x} y={y} textAnchor={anchor} className="flow-label">
      <tspan x={x} dy="-0.15em">
        {name.length > 26 ? `${name.slice(0, 25)}…` : name}
      </tspan>
      <tspan x={x} dy="1.15em" className="flow-amount">
        {amount}
      </tspan>
    </text>
  );
}
