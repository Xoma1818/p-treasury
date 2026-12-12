import { useState } from "react";
import { formatDate } from "../lib/dates";
import type { HabitCheckpoint, HabitGoal } from "../lib/habitGoal";
import { plural } from "./Dashboard";
import { HabitAmountTable } from "./HabitGoalTable";
import { BaseMoney as M } from "./Money";

export const dates = (a: string, b: string) => a === b ? formatDate(a) : `${formatDate(a)} – ${formatDate(b)}`;
export const purchases = (n: number) => `${n} ${plural(n, "покупка", "покупки", "покупок")}`;
const days = (n: number) => `${n} ${plural(n, "день", "дня", "дней")}`;

export function Effects({ data, currency }: {
  data: Pick<HabitCheckpoint, "expenseChange" | "frequencyEffect" | "averageEffect">;
  currency: string;
}) {
  const { expenseChange, frequencyEffect, averageEffect } = data;
  if (expenseChange === null) return null;
  const money = (amount: number) => <M amount={Math.abs(amount)} currencyCode={currency} />;
  return <p>
    <strong>{expenseChange === 0 ? "Расходы не изменились."
      : <>Потратили на {money(expenseChange)} {expenseChange > 0 ? "больше" : "меньше"}.</>}</strong>
    {frequencyEffect === null && " В начале прошлого цикла не было покупок для сравнения среднего чека."}
    {frequencyEffect != null && frequencyEffect !== 0 && <> При прежнем среднем чеке из-за числа покупок потратили бы на {money(frequencyEffect)} {frequencyEffect > 0 ? "больше" : "меньше"}.</>}
    {averageEffect != null && averageEffect !== 0 && <> {averageEffect > 0 ? "Рост среднего чека увеличил" : "Снижение среднего чека уменьшило"} расходы на {money(averageEffect)}.</>}
  </p>;
}

export function Pauses({ goal }: { goal: HabitGoal }) {
  if (!goal.pauses.length) return null;
  return <div className="habit-pauses">
    {goal.pauses.map(p => <p className="hint" key={p.pausedOn}>
      Пауза с {formatDate(p.pausedOn)}{p.resumedOn && <> · продолжили {formatDate(p.resumedOn)}</>}{p.reason && <> · {p.reason}</>}
    </p>)}
    <p className="hint">Дни паузы и расходы за эти дни пропущены только в расчёте цели.</p>
  </div>;
}

export function Checkpoints({ goal }: { goal: HabitGoal }) {
  const [selected, select] = useState<number>();
  const last = goal.checkpoints.at(-1);
  if (!last) return goal.state === "active" ? <p className="hint">После 7, 14 и 21 полного дня сравним покупки с теми же днями прошлого цикла.</p> : null;
  const item = goal.checkpoints.find(c => c.days === selected) ?? last;
  const currency = goal.baseCurrency;
  return <section className="habit-milestones" aria-label="Промежуточные итоги" data-testid="habit-checkpoints">
    <div className="habit-header">
      <h3>Промежуточные итоги</h3>
      <div className="habit-checkpoint-options" role="group" aria-label="Сравнить с началом прошлого цикла">
        {goal.checkpoints.map(c => <button key={c.days} type="button" className="chip-btn"
          aria-pressed={c === item} onClick={() => select(c.days)}>{days(c.days)}</button>)}
      </div>
    </div>
    <div className="habit-columns">
      <div aria-live="polite">
        <p>С начала каждого цикла · {days(item.days)}<br />{dates(goal.prevFrom, item.prevTo)} → {dates(goal.from, item.through)}</p>
        {!item.covered && <p className="hint warn">История за этот отрезок неполная. Разницу пока не оцениваем.</p>}
        {!!item.missingRates.length && <p className="hint warn">Для сравнения не хватает курса {item.missingRates.join(", ")}.</p>}
        <Effects data={item} currency={currency} />
        {goal.projectedCount != null && goal.projectedPurchases != null && item === last && (
          <p className="hint">При таком темпе за 28 дней выйдет примерно {purchases(goal.projectedCount)} на <M amount={goal.projectedPurchases} currencyCode={currency} />.
            Оценка по оплаченным покупкам до возвратов, без будущих списаний.</p>
        )}
      </div>
      {!item.missingRates.length && <HabitAmountTable previous={item.previous} current={item.current} currency={currency}
        total={before => <M amount={before ? item.previous.total : item.current.total} currencyCode={currency} />} />}
    </div>
  </section>;
}
