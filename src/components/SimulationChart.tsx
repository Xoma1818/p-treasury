import { useState } from "react";
import { formatDate } from "../lib/dates";
import { pointerMoved } from "../lib/chartPointer";
import { axisLabel, netWorthScale } from "../lib/netWorth";
import type { Simulation } from "../lib/simulation";

/** Одна шкала и одна подсказка для обеих линий. Дни доступны также в таблице. */
export function SimulationChart({ data, minorUnits, money }: {
  data: Simulation; minorUnits: number; money: (n: number) => string;
}) {
  const { before, after, shiftedDate, salaryDate } = data;
  const [picked, setPicked] = useState<number | null>(null);
  const days = after.days;
  const last = days.length - 1;
  const active = Math.max(0, Math.min(last, picked ??
    days.findIndex(d => d.date === (after.firstGap?.date ?? shiftedDate ?? salaryDate))));
  const d = days[active];
  const { min, max, step } = netWorthScale(days.flatMap((day, i) => [day.free, before.days[i].free]), 3);
  const ticks = Array.from({ length: Math.round((max - min) / step) + 1 }, (_, i) => min + step * i);
  const x = (index: number) => index / Math.max(1, last) * 800;
  const from = days.findIndex(day => day.date === salaryDate);
  const to = days.findIndex(day => day.date === shiftedDate);
  const y = (value: number) => 8 + (max - value) * 160 / (max - min);
  const path = (line: typeof days) => line.map((day, i) => `${i ? "L" : "M"}${x(i)},${y(day.free)}`).join("");
  const atPointer = (e: React.PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    if (box.width) setPicked(Math.round(Math.min(1, Math.max(0, (e.clientX - box.left) / box.width)) * last));
  };
  const plan = money(before.days[active].free);
  const trial = money(d.free);
  const date = formatDate(d.date);
  return <section className="sim-chart" data-testid="simulation-chart">
    <strong>Свободно к концу дня</strong>
    <div className="sim-key" data-testid="simulation-tip">
      <b>{date}</b><span>По плану <b>{plan}</b></span><span>По сценарию <b>{trial}</b></span>
    </div>
    <div className="sim-plot">
      <div className="sim-axis" aria-hidden="true">
        {ticks.map(t => <span key={t} style={{ top: y(t) }}>{axisLabel(t, minorUnits)}</span>)}
      </div>
      <div className="sim-series" role="slider" tabIndex={0} aria-label="Сравнить прогноз по дням"
        aria-valuemin={0} aria-valuemax={last} aria-valuenow={active}
        aria-valuetext={`${date}, по плану ${plan}, по сценарию ${trial}`}
        onPointerMove={e => { if (pointerMoved(e) || e.buttons) atPointer(e); }}
        onPointerDown={atPointer}
        onKeyDown={e => {
          switch (e.key) {
            case "ArrowLeft": case "ArrowDown": setPicked(Math.max(0, active - 1)); break;
            case "ArrowRight": case "ArrowUp": setPicked(Math.min(last, active + 1)); break;
            case "Home": setPicked(0); break;
            case "End": setPicked(last); break;
            default: return;
          }
          e.preventDefault();
        }}>
        <svg viewBox="0 0 800 176" preserveAspectRatio="none" aria-hidden="true">
          {from >= 0 && to > from && <rect x={x(from)} width={x(to) - x(from)} height="176" fill="var(--accent-soft)" />}
          {ticks.map(t => <line key={t} x1={0} x2={800} y1={y(t)} y2={y(t)}
            stroke={t === 0 ? "var(--border-strong)" : "var(--border)"} />)}
          <path d={path(days)} stroke="var(--accent)" strokeWidth={3} />
          <path d={path(before.days)} stroke="var(--muted)" strokeWidth={2} strokeDasharray="5 5" />
          <line x1={x(active)} x2={x(active)} y1={0} y2={176} stroke="var(--text)" strokeOpacity={0.45} />
        </svg>
        <i style={{ left: `${x(active) / 8}%`, top: y(before.days[active].free) }} />
        <i style={{ left: `${x(active) / 8}%`, top: y(d.free) }} />
      </div>
      <div className="sim-dates"><span>{formatDate(days[0].date)}</span><span>{formatDate(days[last].date)}</span></div>
    </div>
    {from >= 0 && to > from && <p className="hint">Полоса на графике показывает дни задержки зарплаты.</p>}
  </section>;
}
