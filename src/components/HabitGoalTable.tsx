import type { ReactNode } from "react";
import type { HabitSpending } from "../lib/habits";
import { BaseMoney as M } from "./Money";

/** В обоих сравнениях расходы показаны с поправками, средний чек — до них. */
export function HabitAmountTable({ previous, current, total, currency, headings = ["Было", "Стало"] }: {
  previous?: HabitSpending;
  current: HabitSpending;
  total: (before: boolean) => ReactNode;
  currency: string;
  headings?: [string, string];
}) {
  const money = (amount: number, signed = false) => <M amount={amount} signed={signed} currencyCode={currency} />;
  const row = (label: string, render: (s: HabitSpending) => ReactNode) => (
    <tr><th scope="row">{label}</th>{previous && <td>{render(previous)}</td>}<td>{render(current)}</td></tr>
  );
  const refunds = !!(previous?.refunds || current.refunds);
  const allocation = !!(previous?.allocationAdjustment || current.allocationAdjustment);
  const interest = !!(previous?.interest || current.interest);
  return (
    <table className="habit-comparison">
      <thead><tr><th scope="col">Показатель</th>{previous && <th scope="col">{headings[0]}</th>}<th scope="col">{headings[1]}</th></tr></thead>
      <tbody>
        <tr><th scope="row">Расходы</th>{previous && <td>{total(true)}</td>}<td>{total(false)}</td></tr>
        {row("Чеков", s => s.count)}
        {row("Средний чек", s => s.average == null ? "—" : money(s.average))}
        {(refunds || allocation || interest) && row("Покупки", s => money(s.purchases))}
        {refunds && row("Возвраты", s => money(-s.refunds))}
        {allocation && row("Распределение", s => money(s.allocationAdjustment, true))}
        {interest && row("Проценты", s => money(s.interest))}
      </tbody>
    </table>
  );
}
