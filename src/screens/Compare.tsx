import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { ExportButton, useExport } from "../components/DataTools";
import { ErrorText } from "../components/Modal";
import { BaseMoney as M, useTableMoney } from "../components/Money";
import { LookMark, useCategoryMap } from "../components/CategoryMark";
import { lookOf } from "../lib/categoryLook";
import { api, type CategoryKind, type CompareBy, type ComparePeriods, type CompareRow, type ReportPeriodKind } from "../lib/api";
import { barWidth, equalDays, formatChange, hasNewAmount, isBetter, periodDays, periodJump, rowJump, splitRows, type CompareSide } from "../lib/compare";
import { shiftMonth, today } from "../lib/dates";
import { useMonthOf, useSettings } from "../lib/queries";
import type { ReportContext, TxnJump } from "../lib/store";
import "./compare.css";

/** Готовые пары периодов: тип периода и на сколько месяцев назад первый период. */
const PRESETS: [string, ReportPeriodKind, number, boolean?][] = [
  ["Месяц к прошлому", "month", 1],
  ["За одинаковое число дней", "month", 1, true],
  ["Месяц к тому же год назад", "month", 12],
  ["Квартал к прошлому", "quarter", 3],
  ["Год к прошлому", "year", 12],
];

const BY: [CompareBy, string][] = [
  ["category", "Категории"],
  ["payee", "Получатели"],
  ["account", "Счета"],
];

/** Вкладка «Сравнение» в Отчётах: два любых периода, что выросло и что уменьшилось. */
type ComparisonView = NonNullable<ReportContext["comparison"]>;
type OpenComparison = (filter: TxnJump, source: string, view: ComparisonView) => void;

export function Compare({ restored, openOperations }: { restored?: ComparisonView; openOperations: OpenComparison }) {
  const day = today();
  const currentMonth = useMonthOf(day);
  const current = currentMonth.data;
  const [custom, setCustom] = useState<ComparePeriods | null>(restored?.periods ?? null);
  const [kind, setKind] = useState<CategoryKind>(restored?.kind ?? "expense");
  const [by, setBy] = useState<CompareBy>(restored?.by ?? "category");
  const [preset, setPreset] = useState(restored?.preset ?? 0);
  const [expanded, setExpanded] = useState<string[]>(restored?.expanded ?? []);
  const settings = useSettings().data;
  const hide = !settings || settings.hide_amounts === "1";
  const sameDays = PRESETS[preset]?.[3];
  // При быстром выборе нескольких пар поздний ответ относится только к
  // своему ключу. Ручные даты и вернувшийся из журнала вид не перезаписываем.
  const pair = useQuery({
    queryKey: ["comparePair", preset, current, day],
    enabled: (!!current || !!sameDays) && !custom && preset >= 0,
    queryFn: async () => {
      if (sameDays) return equalDays(day);
      const [, k, back] = PRESETS[preset];
      const [b, a] = await Promise.all([api.reportPeriod(k, current!.month), api.reportPeriod(k, shiftMonth(current!.month, -back))]);
      return { aFrom: a.start, aTo: a.end, bFrom: b.start, bTo: b.end };
    },
  });
  const periods = custom ?? pair.data;

  const valid = !!periods && periods.aFrom <= periods.aTo && periods.bFrom <= periods.bTo;
  const cmp = useQuery({
    queryKey: ["comparePeriods", kind, by, periods],
    queryFn: () => api.comparePeriods(kind, by, periods!),
    enabled: valid,
  });
  const exp = useExport(`Kazna — сравнение ${periods ? `${periods.aFrom} — ${periods.aTo} и ${periods.bFrom} — ${periods.bTo}` : ""}`, async (path) => {
    if (periods) await api.exportComparison(kind, by, periods, path);
  });
  const edit = (k: keyof ComparePeriods, v: string) => {
    if (!v || !periods) return;
    setPreset(-1);
    setCustom({ ...periods, [k]: v });
  };
  const c = cmp.data;
  const error = exp.error ?? cmp.error ?? (custom ? null : pair.error ?? currentMonth.error);
  const open = (filter: TxnJump, source: string) => {
    if (periods) openOperations(filter, source, { periods, kind, by, preset, expanded });
  };
  const tileProps = { periods, open, hide };

  return (
    <div className="compare" data-testid="compare">
      <div className="card compare-head">
        <div className="presets" role="group" aria-label="Готовые пары периодов">
          {PRESETS.map(([label], i) => (
            <button key={label} aria-pressed={preset === i} className={preset === i ? "chip-btn active" : "chip-btn"} onClick={() => { setCustom(null); setPreset(i); }}>
              {label}
            </button>
          ))}
        </div>
        {periods && (
          <div className="compare-periods">
            <PeriodBox n={1} from={periods.aFrom} to={periods.aTo} onFrom={(v) => edit("aFrom", v)} onTo={(v) => edit("aTo", v)} />
            <span className="vs muted" aria-hidden>→</span>
            <PeriodBox n={2} from={periods.bFrom} to={periods.bTo} onFrom={(v) => edit("bFrom", v)} onTo={(v) => edit("bTo", v)} />
            <ExportButton exp={exp} disabled={!valid} title="Сравнение в CSV или Excel" />
          </div>
        )}
        {periods && !valid && <p className="error">Конец периода раньше начала.</p>}
        {periods && sameDays && <p className="hint" data-testid="cmp-equal-days">
          С начала каждого календарного месяца · дней в сравнении — {periodDays(periods.bFrom, periods.bTo)}.
          {periods.bTo < day && " Прошлый месяц короче, поэтому последние дни текущего месяца пропущены."}
        </p>}
        {periods && !sameDays && periods.bTo >= day && periods.bFrom <= day && (
          <p className="hint">Период 2 ещё идёт: суммы в нём могут вырасти до конца периода.</p>
        )}
        {exp.done && (
          <p className="ok" data-testid="export-done">
            Выгружено: {exp.done}
          </p>
        )}
        <ErrorText error={error ? String(error) : null} />
        {error && !exp.error && <button className="link" onClick={() => {
          if (cmp.error) void cmp.refetch();
          else if (currentMonth.error) void currentMonth.refetch();
          else void pair.refetch();
        }}>Попробовать снова</button>}
      </div>

      {c && (
        <div className="tiles three">
          <Tile {...tileProps} kind="income" label="Доходы" a={c.summaryA.income} b={c.summaryB.income} better={(d) => d > 0} testid="cmp-income" />
          <Tile {...tileProps} kind="expense" label="Расходы" a={c.summaryA.expense} b={c.summaryB.expense} better={(d) => d < 0} testid="cmp-expense" />
          <Tile
            {...tileProps} kind="balance"
            label="Сальдо"
            a={c.summaryA.income - c.summaryA.expense}
            b={c.summaryB.income - c.summaryB.expense}
            better={(d) => d > 0}
            testid="cmp-balance"
            signed
          />
        </div>
      )}

      <div className="card">
        <div className="screen-head">
          <h2>{kind === "expense" ? "Что изменилось в расходах" : "Что изменилось в доходах"}</h2>
          <div className="compare-switches">
            <div className="tabs small">
              {(["expense", "income"] as CategoryKind[]).map((k) => (
                <button key={k} className={kind === k ? "tab active" : "tab"} onClick={() => setKind(k)}>
                  {k === "expense" ? "Расходы" : "Доходы"}
                </button>
              ))}
            </div>
            <div className="tabs small" aria-label="Сравнивать по">
              {BY.map(([k, label]) => (
                <button key={k} className={by === k ? "tab active" : "tab"} onClick={() => setBy(k)}>
                  {label}
                </button>
              ))}
            </div>
          </div>
        </div>
        {c && periods && <Changes c={c.rows} kind={kind} by={by} periods={periods} total={[c.totalA, c.totalB, c.diff, c.percent]}
          expanded={expanded} toggle={key => setExpanded(prev => prev.includes(key) ? prev.filter(k => k !== key) : [...prev, key])}
          hide={hide} openOperations={open} />}
        {c && c.missingRates.length > 0 && <p className="hint warn">Нет курса для {c.missingRates.join(", ")}: такие операции не вошли.</p>}
      </div>
    </div>
  );
}

function PeriodBox({ n, from, to, onFrom, onTo }: { n: number; from: string; to: string; onFrom: (v: string) => void; onTo: (v: string) => void }) {
  return (
    <div className={`period-box p${n}`} data-testid={`period-${n}`}>
      <div className="tile-label">Период {n}</div>
      <div className="period-dates">
        <input type="date" name={`cmp${n}From`} aria-label={`Период ${n}: с даты`} value={from} onChange={(e) => onFrom(e.target.value)} />
        <span className="muted">—</span>
        <input type="date" name={`cmp${n}To`} aria-label={`Период ${n}: по дату`} value={to} onChange={(e) => onTo(e.target.value)} />
      </div>
    </div>
  );
}

type Jump = (filter: TxnJump, source: string) => void;

function Tile({ label, a, b, better, testid, signed, periods, kind, open, hide }: {
  label: string; a: number; b: number; better: (d: number) => boolean; testid: string; signed?: boolean;
  periods?: ComparePeriods; kind: CategoryKind | "balance"; open: Jump; hide: boolean;
}) {
  const d = b - a;
  const pct = a && !hide ? Math.round((d / Math.abs(a)) * 100) : null;
  const cell = (side: CompareSide) => {
    const source = `${testid}-${side}`;
    return <button className="cmp-value" data-report-source={source} title={`${label} за период ${side === "a" ? 1 : 2} · открыть операции`}
      onClick={() => periods && open(periodJump(periods, side, kind), source)}>
      <M amount={side === "a" ? a : b} signed={signed} />
    </button>;
  };
  return (
    <div className="card tile" data-testid={testid}>
      <div className="tile-label">{label}</div>
      <div className="tile-value">{cell("b")}</div>
      <div className="hint">было {cell("a")}</div>
      <div className={d === 0 ? "change" : better(d) ? "change better" : "change worse"} data-testid={`${testid}-diff`}>
        {d === 0 ? "без изменений" : <><M amount={d} signed />{pct != null && ` (${formatChange(pct)})`}</>}
      </div>
    </div>
  );
}

type Total = [number, number, number, number | null];

function SpendingDetail({ data }: { data: NonNullable<CompareRow["spending"]> }) {
  const average = (v: number | null) => v == null ? "—" : <M amount={v} />;
  return <div className="cmp-breakdown" data-testid="cmp-breakdown">
    <div><span className="muted">Число покупок</span><strong>{data.countA} → {data.countB}</strong>
      {data.frequencyEffect != null && <span>Вклад <M amount={data.frequencyEffect} signed /></span>}</div>
    <div><span className="muted">Средний чек</span><strong>{average(data.averageA)} → {average(data.averageB)}</strong>
      {data.checkEffect != null && <span>Вклад <M amount={data.checkEffect} signed /></span>}</div>
    {data.otherEffect !== 0 && <div><span className="muted">Возвраты, проценты и доли</span><strong><M amount={data.otherEffect} signed /></strong></div>}
    <p className="hint">{data.frequencyEffect == null
      ? "В первом периоде нет покупок. Сравнить средний чек пока нельзя."
      : "Изменение числа покупок оценили по среднему чеку первого периода. Остальную разницу в покупках даёт изменение среднего чека."}</p>
  </div>;
}

function Changes({ c, kind, by, periods, total, openOperations, expanded, toggle, hide }: {
  c: CompareRow[]; kind: CategoryKind; by: CompareBy; periods: ComparePeriods; total: Total;
  openOperations: Jump; expanded: string[]; toggle: (key: string) => void; hide: boolean;
}) {
  const open = new Set(expanded);
  const categories = useCategoryMap();
  const { baseMoney } = useTableMoney();
  if (c.length === 0) return <p className="muted">В обоих периодах операций нет.</p>;
  const groups = splitRows(c);
  const max = hide ? 0 : c.reduce((v, r) => Math.max(v, Math.abs(r.diff)), 0);
  const appeared = c.filter((r) => r.presence === "onlyB").length;
  const gone = c.filter((r) => r.presence === "onlyA").length;
  const equalLength = periodDays(periods.aFrom, periods.aTo) === periodDays(periods.bFrom, periods.bTo);

  const line = (r: CompareRow, parent?: string) => {
    const child = parent !== undefined;
    const source = `compare-${by}-${child ? "child" : "row"}`;
    const labelSource = `${source}-name-${r.key}`;
    const preferred = r.presence === "onlyA" ? "a" : "b";
    const go = (side: CompareSide, from: string) => openOperations(rowJump(periods, kind, by, r, side, parent), from);
    const amount = (side: CompareSide) => {
      const period = side === "a" ? 1 : 2;
      const testid = `cmp-${side}`;
      const origin = `${source}-${side}-${r.key}`;
      const absent = r.presence === (side === "a" ? "onlyB" : "onlyA");
      if (absent) return <span className="num muted" data-testid={testid} title={`Нет операций за период ${period}`}>—</span>;
      return <button className={side === "a" ? "num cmp-value muted" : "num cmp-value"}
        title={`${r.name} · операции за период ${period}`} data-report-source={origin} data-testid={testid}
        onClick={() => go(side, origin)}>{baseMoney({ amount: r[side] })}</button>;
    };
    const tone = r.diff === 0 ? "" : isBetter(kind, r.diff) ? "better" : "worse";
    const newAmount = hasNewAmount(r);
    const w = barWidth(r.diff, max);
    const mark = by === "category" && <LookMark look={lookOf(r.key, categories)} size={20} />;
    const savings = equalLength && r.diff < 0 && r.spending && r.spending.countA > 0 && r.spending.otherEffect === 0;
    const show = open.has(r.key);
    return (
      <li key={child ? `c-${r.key}` : r.key} className={child ? "cmp-row child" : "cmp-row"} data-testid={child ? "cmp-child" : "cmp-row"} data-name={r.name} data-presence={r.presence}>
        <span className="cat-name">
          {!child && (r.children.length > 0 || r.spending) ? (
            <button className="icon-btn small" aria-label={`${show ? "Свернуть" : "Раскрыть"} детали · ${r.name}`} aria-expanded={show} onClick={() => toggle(r.key)}>
              {show ? <ChevronDown size={14} strokeWidth={2} aria-hidden="true" /> : <ChevronRight size={14} strokeWidth={2} aria-hidden="true" />}
            </button>
          ) : (
            <span className="icon-gap" />
          )}
          <span className="cmp-label">
            <button className="link cat-link" title={`Операции периода ${preferred === "a" ? 1 : 2}`} data-report-source={labelSource} onClick={() => go(preferred, labelSource)}>
              {mark}
              {r.name}
            </button>
            {r.presence === "onlyB" && <span className="badge">{newAmount ? "новое" : "только в периоде 2"}</span>}
            {r.presence === "onlyA" && <span className="badge">нет в периоде 2</span>}
            {savings && <span className="badge good" title="За равное число дней расходы на покупки снизились">экономия</span>}
          </span>
        </span>
        {amount("a")}
        {amount("b")}
        <span className="diverge" aria-hidden>
          <span className="axis" />
          {w > 0 && <span className={`dbar ${r.diff > 0 ? "up" : "down"} ${tone}`} style={{ width: `${w / 2}%` }} />}
        </span>
        <span className={`num change ${tone}`} data-testid="cmp-diff">
          {r.diff === 0 ? "—" : baseMoney({ amount: r.diff, signed: true })}
        </span>
        <span className={`num change ${tone}`} data-testid="cmp-percent">
          {hide ? "—" : newAmount ? "новое" : formatChange(r.percent)}
        </span>
        {r.spending && show && <SpendingDetail data={r.spending} />}
      </li>
    );
  };
  const section = (title: string, rows: CompareRow[], testid: string) =>
    rows.length > 0 && (
      <div className="cmp-section" data-testid={testid}>
        <h3>
          {title} <span className="muted">({rows.length})</span>
        </h3>
        <ul className="cmp-list">{rows.map((r) => [line(r), ...(open.has(r.key) ? r.children.map((x) => line(x, r.key)) : [])])}</ul>
      </div>
    );

  const totalButton = (side: CompareSide) => {
    const source = "cmp-total-" + side;
    return <button className="cmp-value" data-report-source={source} title={`Операции периода ${side === "a" ? 1 : 2}`}
      onClick={() => openOperations(periodJump(periods, side, kind), source)}>
      <M amount={side === "a" ? total[0] : total[1]} />
    </button>;
  };

  return (
    <>
      <div className="cmp-legend muted">
        <span>
          <i className="swatch better" /> {kind === "expense" ? "тратите меньше" : "получаете больше"}
          <i className="swatch worse" /> {kind === "expense" ? "тратите больше" : "получаете меньше"}
        </span>
        {(appeared > 0 || gone > 0) && (
          <span data-testid="cmp-presence">
            Новых позиций: {appeared}, пропало: {gone}
          </span>
        )}
      </div>
      {kind === "expense" && by === "category" && c.some(r => r.spending) && <p className="hint">
        Раскройте категорию, чтобы сравнить число покупок и средний чек.
      </p>}
      <div className="cmp-row head muted" aria-hidden>
        <span>{by === "category" ? "Категория" : by === "payee" ? "Получатель" : "Счёт"}</span>
        <span className="num">Период 1</span>
        <span className="num">Период 2</span>
        <span className="diverge-head">
          <span>меньше</span>
          <span>больше</span>
        </span>
        <span className="num">Изменение</span>
        <span className="num">%</span>
      </div>
      {section("Стало больше", groups.up, "cmp-up")}
      {section("Стало меньше", groups.down, "cmp-down")}
      {section("Без изменений", groups.same, "cmp-same")}
      <div className="table-foot cmp-total" data-testid="cmp-total">
        Итого: {totalButton("a")} → {totalButton("b")}, изменение <M amount={total[2]} signed />{!hide && total[3] != null && ` (${formatChange(total[3])})`}. Нажмите на сумму нужного периода, чтобы открыть его операции.
      </div>
    </>
  );
}
