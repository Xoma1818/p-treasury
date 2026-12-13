import { useQuery } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { api } from "../lib/api";
import { monthTitle, weekdays } from "../lib/dates";
import { useFine, weekdayIndex } from "../lib/fine";
import { heatLevel } from "../lib/heat";
import { heatDayLabel } from "../lib/pulseSpend";
import { plural } from "../lib/receipt";
import { useUi } from "../lib/store";
import { ChartStatus, MissingChartRates } from "./ChartStatus";

/** У прежней раскладки и «Пульса» один календарь с переходом в выбранный день. */
export function CalendarHeat({ date, hidden, title }: { date: string; hidden: boolean; title?: ReactNode }) {
  const month = date.slice(0, 7);
  const query = useQuery({ queryKey: ["calendar", month], queryFn: () => api.calendarMonth(month) });
  const fine = useFine();
  const open = useUi(s => s.openCalendarDay);
  const [focusDay, setFocusDay] = useState(date);
  const cal = query.data;
  const status = <ChartStatus query={query} loading="Загружаем календарь…" />;
  if (!cal) return status;
  const max = Math.max(0, ...cal.days.filter(d => d.date <= date).map(d => d.expense));
  const lead = weekdayIndex(new Date(month + "-01T00:00").getDay(), fine);
  const noSpend = cal.days.filter(d => d.noSpend).length;
  const count = <span className="muted small" data-testid="heat-count">
    {noSpend} {plural(noSpend, "день", "дня", "дней")} без трат
  </span>;
  return <>
    {title && <div className="notes-head">{title}{count}</div>}
    {status}
    <MissingChartRates rates={cal.missingRates} />
    <div className="heat" role="group"
      aria-label={monthTitle(month) + ". Стрелки выбирают день, Enter открывает его в календаре"}>
      {weekdays().map(w => <span key={w} className="heat-head" aria-hidden>{w}</span>)}
      {Array.from({ length: lead }, (_, i) => <span key={i} aria-hidden />)}
      {cal.days.map((d, i) => {
        const label = heatDayLabel(d, cal, date, hidden);
        return <button type="button" key={d.date} data-date={d.date} data-testid="heat-cell"
          className={d.date > date ? "heat-cell future" : "heat-cell l" + heatLevel(d.expense, max)}
          title={label} aria-label={label} aria-current={d.date === date ? "date" : undefined}
          tabIndex={d.date === (focusDay.startsWith(month) ? focusDay : date) ? 0 : -1}
          onFocus={() => setFocusDay(d.date)} onClick={() => open(d.date)}
          onKeyDown={e => {
            if (e.altKey || e.ctrlKey || e.metaKey) return;
            const target = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1
              : e.key === "ArrowUp" ? i - 7 : e.key === "ArrowDown" ? i + 7
              : e.key === "Home" ? 0 : e.key === "End" ? cal.days.length - 1 : null;
            if (target === null) return;
            e.preventDefault();
            e.currentTarget.parentElement?.querySelectorAll("button")[target]?.focus();
          }}>
          {Number(d.date.slice(8))}
        </button>;
      })}
    </div>
    <div className="heat-legend muted small">
      {!title && count}
      <span className="heat-scale" aria-hidden>
        меньше {[0, 1, 2, 3, 4].map(level => <i key={level} className={"heat-cell l" + level} />)} больше
      </span>
    </div>
  </>;
}
