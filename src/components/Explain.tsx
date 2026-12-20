import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api } from "../lib/api";
import { useAccounts, useCurrencies, useSettings } from "../lib/queries";
import { freeBalanceQuery } from "../lib/purchase";
import { formatRate, rateSource } from "../lib/rates";
import { useUi } from "../lib/store";
import { Modal } from "./Modal";
import { BaseMoney, Money } from "./Money";
import { BalanceBridge } from "./BalanceBridge";
import { addDays, formatDate, today } from "../lib/dates";
import "./Explain.css";

export type ExplainKind = "balance" | "income" | "expense" | "saldo" | "free";

const TITLE: Record<ExplainKind, string> = {
  balance: "Как посчитан общий баланс",
  income: "Из чего сложились доходы",
  expense: "Из чего сложились расходы",
  saldo: "Как посчитан итог за период",
  free: "Как посчитан свободный остаток",
};

/** «Как посчитано»: составляющие итога Главной и что в него не вошло. */
export function ExplainDialog({ kind, on, from, to, onClose }: { kind: ExplainKind; on: string; from: string; to: string; onClose: () => void }) {
  return (
    <Modal title={TITLE[kind]} onClose={onClose} wide>
      <div data-testid="explain" data-kind={kind}>
        {kind === "free" ? <FreeParts on={on} /> : kind === "balance" ? <BalanceParts on={on} onClose={onClose} /> : kind === "saldo" ? <Saldo from={from} to={to} onClose={onClose} /> : <PeriodParts kind={kind} from={from} to={to} onClose={onClose} />}
      </div>
      <div className="actions">
        <span className="spacer" />
        <button className="btn" onClick={onClose}>
          Закрыть
        </button>
      </div>
    </Modal>
  );
}

/** Какими курсами пересчитано: «1 $ = 90,50 ₽ (ЦБ РФ, с 05.11.2026)». */
function RatesUsed({ codes, on, lead }: { codes: string[]; on: string; lead: string }) {
  const overview = useQuery({ queryKey: ["ratesOverview", on], queryFn: () => api.ratesOverview(on), enabled: codes.length > 0 }).data;
  const currencies = useCurrencies().data ?? [];
  if (codes.length === 0 || !overview) return null;
  const sym = (code: string) => currencies.find((c) => c.code === code)?.symbol ?? code;
  const parts = codes
    .map((code) => overview.rates.find((r) => r.code === code))
    .filter((r): r is NonNullable<typeof r> => !!r?.rate && !!r.date)
    .map((r) => `1 ${sym(r.code)} = ${formatRate(r.rate)} ${sym(overview.base)} (${rateSource(r.source ?? "")}, с ${formatDate(r.date!)})`);
  if (parts.length === 0) return null;
  return (
    <p className="hint" data-testid="explain-rates">
      {lead} {parts.join("; ")}.
    </p>
  );
}

function BalanceParts({ on, onClose }: { on: string; onClose: () => void }) {
  const [expanded, setExpanded] = useState(false);
  const { data, error } = useQuery({ queryKey: ["explainBalance", on], queryFn: () => api.explainBalance(on) });
  const balances = useQuery({ queryKey: ["reportBalances", on], queryFn: () => api.reportBalances(on) });
  const showTransactions = useUi((s) => s.showTransactions);
  if (error) return <p role="alert" className="error">{String(error)}</p>;
  if (!data) return <p role="status">Считаем общий баланс…</p>;
  const why = { in: "", excluded: "не учитывается в общем балансе (настройка счёта)", no_rate: "нет курса валюты — не вошёл" };
  return (
    <>
      <p className="muted">Сумма остатков всех счетов на сегодня в основной валюте по курсу на эту дату. Брокерские счета — по последней оценке.</p>
      <table className="table explain-table">
        <tbody>
          {data.accounts.map((a) => (
            <tr key={a.id} className={a.status === "in" ? undefined : "dup"} data-testid="explain-row" data-status={a.status}>
              <td>
                <button className="link" onClick={() => (showTransactions({ accountId: a.id, dateTo: on }), onClose())}>
                  {a.name}
                </button>
                {a.status !== "in" && <div className="hint">{why[a.status]}</div>}
              </td>
              <td className="num">{a.currency !== data.baseCurrency && <BaseMoney amount={a.balance} currencyCode={a.currency} />}</td>
              <td className="num">{a.converted !== null ? <BaseMoney amount={a.converted} currencyCode={data.baseCurrency} /> : "—"}</td>
            </tr>
          ))}
        </tbody>
        <tfoot>
          <tr>
            <th>Итого</th>
            <th />
            <th className="num" data-testid="explain-total">
              <BaseMoney amount={data.total} currencyCode={data.baseCurrency} />
            </th>
          </tr>
        </tfoot>
      </table>
      <RatesUsed codes={[...new Set(data.accounts.filter((a) => a.status !== "excluded" && a.currency !== data.baseCurrency).map((a) => a.currency))].sort()} on={on} lead={`Курсы на ${formatDate(on)}:`} />
      {balances.data?.valuation.total === data.total && balances.data.baseCurrency === data.baseCurrency &&
        <BalanceBridge report={balances.data} home />}
      {balances.isError && <p className="hint warn">Не удалось загрузить расшифровку оценок. <button className="link" onClick={() => void balances.refetch()}>Повторить</button></p>}
      <details className="balance-available" onToggle={event => setExpanded(event.currentTarget.open)}>
        <summary>Сколько из этой суммы можно потратить?</summary>
        <p className="hint">Для прогноза берём только выбранные счета. Оценка инвестиций и кредитный лимит не увеличивают доступную сумму.</p>
        {expanded && <FreeParts on={on} />}
      </details>
    </>
  );
}

function PeriodParts({ kind, from, to, onClose }: { kind: "income" | "expense"; from: string; to: string; onClose: () => void }) {
  const data = useQuery({ queryKey: ["explainPeriod", from, to, kind], queryFn: () => api.explainPeriod(from, to, kind) }).data;
  const showTransactions = useUi((s) => s.showTransactions);
  const outside = (useAccounts().data ?? []).filter((a) => !a.includeInTotal).map((a) => `«${a.name}»`);
  const startDay = useSettings().data?.month_start_day ?? "1";
  if (!data) return null;
  const openRelated = (categoryId?: string) => {
    showTransactions({ dateFrom: from, dateTo: to, types: [kind], counted: true, categoryId });
    onClose();
  };
  const notes: string[] = [];
  if (startDay !== "1") notes.push(`Месяц считается с ${startDay}-го числа (Настройки → «Бюджет и валюта» → «Начало бюджетного месяца»).`);
  if (outside.length > 0) notes.push(`Счета вне общего баланса (${outside.join(", ")}) здесь учтены: их ${kind === "income" ? "доходы" : "расходы"} тоже ваши.`);
  if (data.spreadParts > 0) notes.push(`В итог вошли части трат «по месяцам» (${data.spreadParts}). В «Операциях» видны исходные суммы и даты, поэтому список может отличаться.`);
  if (data.splitParts > 0) notes.push(`Разбитые чеки: каждая часть (${data.splitParts}) — в своей категории.`);
  if (data.transfers > 0) notes.push(`Переводы между своими счетами (${data.transfers}) не доход и не расход — не вошли.`);
  if (data.planned > 0) notes.push(`Запланированные, ещё не проведённые операции (${data.planned}) не вошли.`);
  if (data.adjustments !== 0) notes.push("Корректировки при сверке баланса не входят в доходы и расходы.");
  if (data.missingRates.length > 0) notes.push(`Нет курса для ${data.missingRates.join(", ")}: такие операции не вошли.`);
  return (
    <>
      <p className="muted">
        Проведённые {kind === "income" ? "доходы" : "расходы"} с {from.split("-").reverse().join(".")} по {to.split("-").reverse().join(".")} в основной валюте по курсу дня операции: {data.count} операций.
      </p>
      <table className="table explain-table">
        <tbody>
          {data.categories.map((c) => (
            <tr key={c.categoryId} data-testid="explain-row">
              <td>
                {c.categoryId ? (
                  <button type="button" className="link" title="Открыть операции категории и её подкатегорий" onClick={() => openRelated(c.categoryId)}>
                    {c.name}
                  </button>
                ) : c.name || "Без категории"}
              </td>
              <td className="num muted">{c.count}</td>
              <td className="num">
                <BaseMoney amount={c.amount} currencyCode={data.baseCurrency} />
              </td>
            </tr>
          ))}
        </tbody>
        <tfoot>
          <tr>
            <th>Итого</th>
            <th />
            <th className="num" data-testid="explain-total">
              <BaseMoney amount={data.total} currencyCode={data.baseCurrency} />
            </th>
          </tr>
        </tfoot>
      </table>
      <button type="button" className="btn" onClick={() => openRelated()}>
        {kind === "income" ? "Открыть доходы за период" : "Открыть расходы и возвраты за период"}
      </button>
      {notes.length > 0 && (
        <ul className="explain-notes" data-testid="explain-notes">
          {notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      )}
      <RatesUsed codes={data.currencies} on={to < today() ? to : today()} lead={`Операции в ${data.currencies.join(", ")} пересчитаны по курсу своего дня. Последний курс:`} />
    </>
  );
}

function Saldo({ from, to, onClose }: { from: string; to: string; onClose: () => void }) {
  const inc = useQuery({ queryKey: ["explainPeriod", from, to, "income"], queryFn: () => api.explainPeriod(from, to, "income") }).data;
  const exp = useQuery({ queryKey: ["explainPeriod", from, to, "expense"], queryFn: () => api.explainPeriod(from, to, "expense") }).data;
  const showTransactions = useUi((s) => s.showTransactions);
  if (!inc || !exp) return null;
  return (
    <>
      <p className="muted">Доходы минус расходы с {formatDate(from)} по {formatDate(to)}. Переводы между своими счетами и корректировки баланса в итог не входят.</p>
      <table className="table explain-table">
        <tbody>
          <tr data-testid="explain-row">
            <td>
              <button className="link" onClick={() => (showTransactions({ dateFrom: from, dateTo: to, types: ["income"], counted: true }), onClose())}>
                Доходы
              </button>
            </td>
            <td className="num">
              <BaseMoney amount={inc.total} currencyCode={inc.baseCurrency} signed />
            </td>
          </tr>
          <tr data-testid="explain-row">
            <td>
              <button className="link" title="Открыть расходы и возвраты за период" onClick={() => (showTransactions({ dateFrom: from, dateTo: to, types: ["expense"], counted: true }), onClose())}>
                Расходы
              </button>
            </td>
            <td className="num">
              <BaseMoney amount={-exp.total} currencyCode={inc.baseCurrency} />
            </td>
          </tr>
        </tbody>
        <tfoot>
          <tr>
            <th>Сальдо</th>
            <th className="num" data-testid="explain-total">
              <BaseMoney amount={inc.total - exp.total} currencyCode={inc.baseCurrency} signed />
            </th>
          </tr>
        </tfoot>
      </table>
    </>
  );
}

function FreeParts({ on }: { on: string }) {
  const plan = useQuery(freeBalanceQuery(on));
  const settings = useSettings().data;
  const visible = settings && settings.hide_amounts !== "1";
  const data = plan.data?.before;
  const currencies = useCurrencies();
  const currency = currencies.data?.find((c) => c.code === data?.baseCurrency);
  const error = plan.error ?? currencies.error;
  if (error) return <p className="error" role="alert">{String(error)}</p>;
  if (!data || !plan.data || currencies.isPending) return <p className="muted" role="status">Считаем свободный остаток…</p>;
  if (!currency) return <p className="error" role="alert">Не удалось определить основную валюту.</p>;
  const money = { symbol: currency.symbol, currencyCode: data.baseCurrency, minorUnits: currency.minorUnits };
  const end = addDays(data.until, -1);
  const { inflows, salaryTitle, dailyPlan } = plan.data;
  const hasDetails = inflows.length + data.payments.length + data.reserves.length > 0;
  return (
    <div className="explain-free">
      <p data-testid="explain-period">
        <strong>С {formatDate(data.today)} по {formatDate(end)} · {data.days} дн.</strong>{" "}
        {salaryTitle !== null
          ? `Выплата${visible ? ` «${salaryTitle}»` : ""} ожидается ${formatDate(data.until)}. День выплаты в расчёт не входит.`
          : "В ближайшие 62 дня зарплата не запланирована. Считаем до конца бюджетного месяца."}
      </p>
      {data.missingRates.length > 0 && <p className="hint warn">Неполный расчёт. Нет курса для {data.missingRates.join(", ")}. Суммы в этих валютах не вошли в итог.</p>}
      <dl className="explain-free-summary">
        <div data-testid="explain-group" data-kind="liquid">
          <dt>На счетах прогноза</dt><dd><Money amount={data.liquid} {...money} /></dd>
        </div>
        <div data-testid="explain-group" data-kind="inflow">
          <dt>Поступления</dt><dd><Money amount={data.inflowTotal} {...money} signed /></dd>
        </div>
        <div data-testid="explain-group" data-kind="payments">
          <dt>Обязательства</dt><dd><Money amount={-data.paymentsTotal} {...money} /></dd>
        </div>
        <div data-testid="explain-group" data-kind="reserve">
          <dt>Резерв к концу срока</dt><dd><Money amount={-data.reservedTotal} {...money} /></dd>
        </div>
        <div className="explain-free-total">
          <dt>Свободно</dt><dd data-testid="explain-total"><Money amount={data.free} {...money} /></dd>
        </div>
        <div>
          <dt>В среднем в день</dt><dd data-testid="explain-per-day"><Money amount={data.perDay} {...money} /></dd>
        </div>
        <div>
          <dt>Разовый максимум сегодня</dt>
          <dd data-testid="explain-today">{plan.data.todayAvailable == null ? "Неполный прогноз"
            : <Money amount={plan.data.todayAvailable} {...money} wholeUnits={false} />}</dd>
        </div>
      </dl>
      {dailyPlan && <>
        <dl className="explain-free-summary" data-testid="explain-daily-plan">
          <div><dt>Дневной ориентир</dt><dd><Money amount={dailyPlan.amount} {...money} wholeUnits={false} /></dd></div>
          <div><dt>Потрачено сегодня</dt><dd><Money amount={dailyPlan.spent} {...money} wholeUnits={false} /></dd></div>
          <div><dt>Осталось на сегодня</dt><dd><Money amount={dailyPlan.remaining} {...money} wholeUnits={false} /></dd></div>
        </dl>
        <p className="hint">Для каждого дня делим доступную к нему сумму на число дней с сегодняшнего включительно.
          Берём наименьшее значение.{visible && ` В этом прогнозе оно приходится на ${formatDate(dailyPlan.limitingDate)}.`}
          На сегодняшние платежи оставляем деньги сразу. Ожидаемые поступления можно использовать с даты зачисления,
          а сегодняшние — после получения.</p>
        <p className="hint">При расчёте полного дневного плана учитываем уже потраченное за сегодня.
          В остатке на счетах эти траты уже списаны. Берём расходы на счетах прогноза по дате списания,
          без переводов и с учётом возвратов. Распределённые покупки учитываем целиком.</p>
      </>}
      <p className="hint">{plan.data.todayAvailable == null
        ? "Чтобы уточнить дневной ориентир и разовый максимум, проверьте курсы, сверку, открытие счетов и платежи без привязки к счёту."
        : "Для разового максимума оставляем деньги на платежи и резервы до конца срока. Сегодняшние поступления станут доступны, когда деньги придут. Перед оплатой проверьте выбранную карту."}</p>
      <p className="muted">
        К остаткам наличных, дебетовых и накопительных счетов, включённых в прогноз, прибавляем ожидаемые поступления. Вычитаем платежи и резервы. Валютные суммы пересчитываем по курсу на сегодня.
      </p>
      {hasDetails && <table className="table explain-table" aria-label="Подробности расчёта">
        {inflows.length > 0 && <tbody>
          <tr><th colSpan={2} scope="rowgroup">Поступления</th></tr>
          {inflows.map((p, i) => (
            <tr key={i} data-testid="explain-row" data-kind="inflow">
              <td>{p.title} <span className="muted">{formatDate(p.date)}</span></td>
              <td className="num">
                <Money amount={p.amount} {...money} signed />
              </td>
            </tr>
          ))}
        </tbody>}
        {data.payments.length > 0 && <tbody>
          <tr><th colSpan={2} scope="rowgroup">Обязательства</th></tr>
          {data.payments.map((p, i) => (
            <tr key={`p${i}`} data-testid="explain-row" data-kind="payment">
              <td>
                {p.title} <span className="muted">{formatDate(p.date)}</span>
              </td>
              <td className="num">
                <Money amount={-p.amount} {...money} />
              </td>
            </tr>
          ))}
        </tbody>}
        {data.reserves.length > 0 && <tbody>
          <tr><th colSpan={2} scope="rowgroup">Резерв к концу срока</th></tr>
          {data.reserves.map((r) => (
            <tr key={r.goalId} data-testid="explain-row" data-kind="reserve">
              <td>
                Резерв «{r.name}» <span className="muted">на «{r.account}»</span>
              </td>
              <td className="num">
                <Money amount={-r.amount} {...money} />
              </td>
            </tr>
          ))}
        </tbody>}
      </table>}
      <p className="hint">Если вы выбрали категории зарплаты, учитываем только их и подкатегории.
        При автовыборе ищем зарплату и аванс по названию дохода или категории в операциях и напоминаниях.</p>
    </div>
  );
}
