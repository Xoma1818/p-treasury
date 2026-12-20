import type { DailyImpact as Impact } from "../lib/purchase";
import "./DailyImpact.css";

/** Учитываем одну и ту же подборку возможных списаний в обеих колонках.
 * Превышение ориентира не означает, что на счёте возникнет минус. */
export function DailyImpact({ impact, money, future, withSeries }: {
  impact: Impact; money: (n: number) => string; future?: boolean; withSeries?: boolean;
}) {
  const { remainingBefore, remainingAfter, excessBefore, excessAfter, tomorrowBefore, tomorrowAfter } = impact;
  const moreDays = tomorrowBefore !== null && tomorrowAfter !== null;
  return <section className="daily-impact" data-testid="purchase-daily">
    <table>
      <thead><tr>
        <th scope="col">План на день</th><th scope="col">Без покупки</th><th scope="col">С покупкой</th>
      </tr></thead>
      <tbody>
        <tr><th scope="row">Осталось сегодня</th><td>{money(remainingBefore)}</td><td>{money(remainingAfter)}</td></tr>
        {excessAfter > 0 && <tr className="warn">
          <th scope="row">Сверх ориентира сегодня</th><td>{money(excessBefore)}</td><td>{money(excessAfter)}</td>
        </tr>}
        {moreDays && <tr><th scope="row">В день с завтрашнего дня</th>
          <td>{money(tomorrowBefore)}</td><td>{money(tomorrowAfter)}</td></tr>}
      </tbody>
    </table>
    {excessAfter > 0 && <p className="hint">Превышение дневного ориентира и нехватку денег на платежи считаем отдельно.</p>}
    {future && <p className="hint">Для будущей покупки заранее оставляем деньги в плане. В прогнозе вычитаем цену в выбранную дату.</p>}
    {moreDays && <p className="hint">Завтрашний ориентир рассчитан при условии, что других трат сегодня не будет.</p>}
    {withSeries && <p className="hint">В обоих вариантах учли выбранные регулярные списания.</p>}
  </section>;
}
