import { pointerMoved } from "../lib/chartPointer";
import { useId, useLayoutEffect, useRef, useState } from "react";
import type { MonthsReport } from "../lib/api";
import { monthTitle } from "../lib/dates";
import { axisLabel, axisPad, netWorthScale } from "../lib/netWorth";
import { useCurrencies, useSettings } from "../lib/queries";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { BaseMoney as M } from "./Money";
import { MissingChartRates } from "./ChartStatus";
import { animateMonthlySeries, type ChartHistory } from "./monthlyChartMotion";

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
