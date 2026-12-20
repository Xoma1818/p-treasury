import type { BalancesReport } from "../lib/api";
import { formatDate } from "../lib/dates";
import { BaseMoney } from "./Money";
import "./BalanceBridge.css";

/** Оба итога получены из одного снимка в основной валюте на выбранную дату. */
export function BalanceBridge({ report, home = false }: { report: BalancesReport; home?: boolean }) {
  const { investments, archivedAdjustment, change, total } = report.valuation;
  if (!investments.length && !archivedAdjustment) return null;
  const money = (amount: number, signed = false) =>
    <BaseMoney amount={amount} currencyCode={report.baseCurrency} wholeUnits={false} signed={signed} animate />;
  return (
    <section className="balance-bridge" data-testid="balance-bridge" aria-label="Состав общего баланса">
      <h3>Общий баланс на {formatDate(report.date)}</h3>
      <dl>
        <div><dt>По операциям</dt><dd>{money(report.total)}</dd></div>
        {archivedAdjustment !== 0 && <div><dt>Исключаем закрытые счета</dt><dd>{money(archivedAdjustment, true)}</dd></div>}
        {investments.length > 0 && <div><dt>Переоценка инвестиций</dt><dd data-testid="valuation-delta">{money(change, true)}</dd></div>}
        <div className="valuation-total"><dt>С учётом оценки</dt><dd data-testid="valuation-total">{money(total)}</dd></div>
      </dl>
      {report.missingRates.length > 0 && home && <p className="hint warn">Счета без курса пропущены в обоих итогах.</p>}
      {!!investments.length && <details>
        <summary>Как учтены инвестиции</summary>
        <p className="hint">К последней оценке прибавляем пополнения и вычитаем списания после неё. Переоценка не меняет бюджет и доступные для трат деньги.</p>
        {investments.map(row => <div key={row.accountId} className="valuation-account">
          <strong>{row.name}</strong>
          <p className="hint">{row.date ? "Оценка от " + formatDate(row.date) : "Оценки пока нет. Берём остаток по операциям."}</p>
          <dl>
            <div><dt>По операциям</dt><dd>{money(row.book)}</dd></div>
            <div><dt>Стоимость на выбранную дату</dt><dd>{money(row.market)}</dd></div>
            <div><dt>Разница</dt><dd>{money(row.change, true)}</dd></div>
          </dl>
        </div>)}
      </details>}
    </section>
  );
}
