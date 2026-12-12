import { useState } from "react";
import { changeSelection } from "../lib/balanceChange";
import { formatDate } from "../lib/dates";
import type { MonthAmounts, MonthChange, MonthComparison, MonthTotals } from "../lib/monthComparison";
import { useAccounts } from "../lib/queries";
import { Money } from "./Money";
import "./monthSnapshot.css";

const modes = [["report", "Kazna"], ["bank", "Как в банке"]] as const;
const lines = [["income", "Доходы"], ["expense", "Расходы"]] as const;
const labels: Record<string, string> = {
  toOwnBank: "Себе в другие банки и на ИП",
  toMarketplace: "Себе на маркетплейсы",
  toPeople: "Другим людям",
  fromOwnBank: "Себе из других банков",
  fromPeople: "От других людей",
};

function rules(totals: MonthTotals) {
  if (totals.withoutTransfers) return "Без переводов";
  const groups = Object.keys(labels).filter(key => totals.transferSettings[key]);
  return groups.length === 5 ? "Все пять групп" : groups.map(key => labels[key]).join(", ") || "Все пять групп выключены";
}

function money(totals: MonthTotals, value: number, signed = false) {
  return <Money amount={value} currencyCode={totals.baseCurrency} symbol={totals.currencySymbol}
    minorUnits={totals.minorUnits} wholeUnits={false} signed={signed} />;
}

function comparable(before: MonthTotals, now: MonthTotals) {
  return before.baseCurrency === now.baseCurrency && before.minorUnits === now.minorUnits;
}

function totalsFor(totals: MonthTotals, amounts: MonthAmounts, key: "income" | "expense") {
  return amounts.incomplete ? "—" : money(totals, amounts[key]);
}

function MissingRates({ totals, title }: { totals: MonthTotals; title: string }) {
  const missing = [...new Set([...totals.reportMissing, ...totals.bankMissing])];
  if (!missing.length) return null;
  return <p className="hint warn">{title} не хватило курсов {missing.join(", ")}. Неполные итоги скрыты.</p>;
}

function ChangeRow({ row, before, now, onOpen, busy }: {
  row: MonthChange; before: MonthTotals; now: MonthTotals;
  onOpen: (ids: string[]) => void; busy: boolean;
}) {
  const values = [
    ["Kazna", row.reportBefore, row.reportNow],
    ["Как в банке", row.bankBefore, row.bankNow],
  ] as const;
  return <li className="month-source" data-testid="month-source">
    <strong>{row.reasons.join(" · ")}</strong>
    <div className="hint">
      {row.previousDate && <>Было {formatDate(row.previousDate)} · </>}
      По счёту {formatDate(row.date)}
      {row.countedDate && row.countedDate !== row.date && <> · в Kazna учтено {formatDate(row.countedDate)}</>}
      {row.refundDates.length > 0
        ? <> · покупка в банке {formatDate(row.bankDate ?? row.date)} · зачисление возврата {row.refundDates.map(formatDate).join(", ")}</>
        : row.bankDate && row.bankDate !== row.date && <> · в банке {formatDate(row.bankDate)}</>}
    </div>
    {values.map(([mode, old, current]) => lines.map(([key, title]) =>
      (old[key] !== current[key] || old.incomplete !== current.incomplete) &&
        <div className="month-contribution" key={mode + key}>
          <span>{mode} · {title}</span>
          <span>{totalsFor(before, old, key)} → {totalsFor(now, current, key)}</span>
        </div>,
    ))}
    {row.ids.length > 0 && <button type="button" className="link" disabled={busy} onClick={() => onOpen(row.ids)}>
      {row.ids.length > 1 ? "Открыть связанные операции" : "Открыть операцию"}
    </button>}
  </li>;
}

export function MonthSnapshot({ comparison, closed, busy, pending, onSelect, onOpen }: {
  comparison: MonthComparison | null; closed: boolean; busy: boolean; pending: boolean;
  onSelect: (ids: string[] | null) => void; onOpen: (ids: string[]) => void;
}) {
  const [limit, setLimit] = useState(10);
  const accounts = useAccounts(true);
  if (!comparison) {
    return closed ? <p className="hint" data-testid="month-no-snapshot">
      При закрытии этого месяца суммы не сохранялись. Сравнить их с текущими итогами нельзя.
    </p> : null;
  }
  const { before, now, changes } = comparison;
  const selection = now.accountIds;
  const byId = new Map(accounts.data?.map(account => [account.id, account]));
  const ruleChanged = before && (before.withoutTransfers !== now.withoutTransfers ||
    Object.keys(labels).some(key => before.transferSettings[key] !== now.transferSettings[key]));
  return <section className="month-snapshot" aria-label="Сравнение итогов" data-testid="month-snapshot" aria-busy={pending}>
    <h3>{closed ? "Что изменилось после закрытия" : "Какие итоги сохранить"}</h3>
    <div className="hint">
      {formatDate(now.start)} – {formatDate(now.end)} · {now.baseCurrency} · счетов {selection.length}
    </div>
    {before && before.startDay !== now.startDay && <p className="hint">
      Начало месяца изменилось с {before.startDay} на {now.startDay} число. Сравниваем по датам при закрытии.
    </p>}
    {before && !comparable(before, now) && <p className="hint warn">Основная валюта изменилась. Разницу не считаем.</p>}
    <details className="month-scope">
      <summary>{closed ? "Счета и правила расчёта" : "Выбрать счета для сравнения"}</summary>
      {accounts.isError ? <button className="link" type="button" onClick={() => void accounts.refetch()}>Загрузить счета заново</button>
        : !accounts.data ? <span>Загружаем счета…</span>
        : closed ? <p>{selection.map(id => byId.get(id)?.name ?? "Счёт удалён").join(" · ")}</p>
        : <div className="change-scope" role="group" aria-label="Счета для сравнения">
          {accounts.data.map(account => <button type="button" key={account.id}
            className={selection.includes(account.id) ? "chip-btn active" : "chip-btn"}
            aria-pressed={selection.includes(account.id)} disabled={busy || (selection.length === 1 && selection[0] === account.id)}
            onClick={() => onSelect(changeSelection(selection, account.id))}>
            {account.name} · {account.currencyCode}{account.archived && " · архив"}
          </button>)}
          <button type="button" className="link" disabled={busy} onClick={() => onSelect(null)}>Все счета</button>
        </div>}
      <p className="hint">В Kazna учитываем доли расходов и возвраты на дату учёта. Собственные переводы не входят.</p>
      <p className="hint">В «Как в банке» учитываем отметки в выписке и ваш выбор. Связанный возврат уменьшает расход на дату покупки.</p>
      <p className="hint">Переводы в банковском итоге · {rules(now)}</p>
    </details>
    {before && ruleChanged && <p className="hint warn" data-testid="month-rules">
      Изменились настройки переводов. При закрытии · {rules(before)}. Сейчас · {rules(now)}.
    </p>}
    {pending ? <p role="status">Пересчитываем итоги…</p> : <>
      <div className="month-table-wrap">
        <table className="explain">
          <thead><tr>
            <th>Итоги</th>
            {before && <th className="num">При закрытии</th>}
            <th className="num">Сейчас</th>
            {before && <th className="num">Разница</th>}
          </tr></thead>
          <tbody>{modes.map(([mode, label]) => lines.map(([key, title]) => {
            const delta = before && comparable(before, now) && !before[mode].incomplete && !now[mode].incomplete
              ? now[mode][key] - before[mode][key] : null;
            return <tr key={mode + key} data-testid={"month-" + mode + "-" + key}>
              <td>{label} · {title}</td>
              {before && <td className="num">{totalsFor(before, before[mode], key)}</td>}
              <td className="num">{totalsFor(now, now[mode], key)}</td>
              {before && <td className="num">{delta !== null && Number.isSafeInteger(delta) ? money(now, delta, true) : "—"}</td>}
            </tr>;
          }))}</tbody>
        </table>
      </div>
      {before && <MissingRates title="При закрытии" totals={before} />}
      <MissingRates title="Сейчас" totals={now} />
      {now.bankRows === 0 && !now.bank.incomplete &&
        <p className="hint">В банковский итог не вошло ни одной строки. Проверьте выписку и настройки операций.</p>}
      {closed && (!changes.length ? <p className="hint">Вклад операций в итоги не изменился.</p> :
        <div>
          <strong>Изменений · {changes.length}</strong>
          <ul className="month-sources">
            {before && changes.slice(0, limit).map((row, i) =>
              <ChangeRow key={i} row={row} before={before} now={now} onOpen={onOpen} busy={busy} />)}
          </ul>
          {changes.length > limit && <button type="button" className="link" onClick={() => setLimit(n => n + 10)}>Показать ещё</button>}
        </div>)}
    </>}
    <p className="hint">{closed ? "Если открыть месяц снова, снимок сбросится. При следующем закрытии сохраним новые итоги."
      : "Выбор счетов действует только для сравнения. При закрытии запомним оба расчёта."}</p>
  </section>;
}
