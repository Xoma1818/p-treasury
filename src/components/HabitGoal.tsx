import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api } from "../lib/api";
import { formatDate } from "../lib/dates";
import { goalStatus, targetCount, type HabitGoal } from "../lib/habitGoal";
import type { TxnJump } from "../lib/store";
import { withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { CategoryMark } from "./CategoryMark";
import { plural } from "./Dashboard";
import { HabitAmountTable } from "./HabitGoalTable";
import { ErrorText, Modal } from "./Modal";
import { BaseMoney as M } from "./Money";
import "./HabitGoal.css";

const dates = (a: string, b: string) => a === b ? formatDate(a) : `${formatDate(a)} – ${formatDate(b)}`;
const purchases = (n: number) => `${n} ${plural(n, "покупка", "покупки", "покупок")}`;

function History({ goal }: { goal: HabitGoal }) {
  const preview = goal.state === "preview";
  const missing = goal.coverage.some(c => !c.previousCovered || (!preview && !c.currentCovered));
  return <>
    {!!goal.missingRates.length && <p className="hint warn" role="status">
      Нет курса для {goal.missingRates.join(", ")}. Добавьте курс на дату операции, чтобы учесть все покупки.
    </p>}
    {missing && <p className="hint warn" role="status">
      История может быть неполной. Обновите выписки по счетам или дополните журнал. Итог пока не засчитываем.
    </p>}
    {goal.coverage.length > 0 && <details className="habit-goal-history">
      <summary>Какие данные есть по счетам</summary>
      {goal.coverage.map((c, i) => <p key={i}>
        {c.name} · {c.bank ? "выписка" : "журнал"} · {c.first && c.last ? dates(c.first, c.last) : "нет операций"}
        {(!c.previousCovered || (!preview && !c.currentCovered)) && " · проверьте даты"}
      </p>)}
      <p className="hint">Показаны первая и последняя известные операции. Между ними могут быть пропуски.
        При повторной загрузке или исправлениях пересчитываются оба периода.</p>
    </details>}
  </>;
}

export function HabitGoalDialog({ generation, categoryId, now, fewer, onClose }: {
  generation: number; categoryId: string; now: string; fewer: number; onClose: () => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const query = useQuery({
    queryKey: ["habits", generation, "goalPreview", now, categoryId],
    queryFn: () => api.habitGoal(categoryId),
    retry: false,
  });
  const start = useAction((...args: Parameters<typeof api.startHabitGoal>) =>
    withBudgetWrite(generation, () => api.startHabitGoal(...args)), onClose, { singleSubmit: true });
  const goal = query.isError ? undefined : query.data;
  const count = goal?.previous.count ?? 0;
  const value = draft ?? String(Math.max(0, count - fewer));
  const target = targetCount(value, count);
  const ready = goal?.state === "preview" && goal.available && !goal.missingRates.length && count > 0;
  const disabled = !ready || target == null || start.busy || query.isFetching || query.isError;
  return <Modal title="Цель на 4 недели" onClose={onClose} dismissDisabled={start.busy}>
    {query.isLoading && <p role="status">Считаем покупки за 28 дней…</p>}
    {goal && goal.id !== null && <p role="status">В бюджете уже есть цель. Посмотрите её в «Привычках».</p>}
    {goal?.state === "preview" && <div className="habit-goal-form">
      <h3>{goal.categoryName} · {dates(goal.from, goal.to)}</h3>
      <p>За предыдущие 28 дней ({dates(goal.prevFrom, goal.prevTo)}) — {purchases(count)}.
        {goal.previous.average != null && <> Средний чек <M amount={goal.previous.average} currencyCode={goal.baseCurrency} />.</>}
      </p>
      <History goal={goal} />
      {ready && <label>Не больше покупок за 28 дней
        <input aria-label="Целевое число покупок" type="number" step={1} min={0} max={count - 1} value={value}
          aria-invalid={target == null} disabled={start.busy} onChange={e => setDraft(e.target.value)} />
      </label>}
      {ready && target == null && <p className="error" role="alert">Укажите целое число от 0 до {count - 1}.</p>}
      {!count && !goal.missingRates.length && <p className="hint">
        Для цели нужна хотя бы одна покупка в этой категории за предыдущие 28 дней.
      </p>}
      <p className="hint">Срок начинается сегодня независимо от периода отчёта. Цель не изменит лимиты, остатки и операции.</p>
    </div>}
    <ErrorText error={start.error ?? (query.error ? String(query.error) : null)} />
    <div className="actions">
      <button type="button" className="btn" disabled={start.busy} onClick={onClose}>Отмена</button>
      <button type="button" className="btn primary" data-testid="habit-goal-save" disabled={disabled}
        onClick={() => { if (!disabled && goal && target != null) start.run(categoryId, goal.from, target); }}>
        Начать сегодня
      </button>
    </div>
  </Modal>;
}

function Outcome({ goal }: { goal: HabitGoal }) {
  const money = (amount: number) => <M amount={amount} currencyCode={goal.baseCurrency} />;
  const { expenseChange, averageEffect, purchaseChange, expected, expectedSaving } = goal;
  return <>
    {expected !== null && expectedSaving !== null && (
      <p>При прежнем среднем чеке целевые покупки стоят {money(expected)}.
        {expectedSaving > 0 && <> Ожидаемое снижение — {money(expectedSaving)}.</>}
      </p>
    )}
    {expenseChange !== null && purchaseChange !== null && <p data-testid="habit-goal-result">
      <strong>{expenseChange === 0 ? "Расходы не изменились."
        : <>Потратили на {money(Math.abs(expenseChange))} {expenseChange > 0 ? "больше" : "меньше"}.</>}</strong>
      {averageEffect != null && averageEffect !== 0 && <> Изменение среднего чека {averageEffect > 0 ? "увеличило" : "уменьшило"} стоимость покупок на {money(Math.abs(averageEffect))}.</>}
      {expenseChange !== purchaseChange && <> Изменение стоимости самих покупок <M amount={purchaseChange} signed currencyCode={goal.baseCurrency} />. Другие составляющие показаны в таблице.</>}
    </p>}
    {goal.state === "stopped" && <p className="hint">За неполный срок результат не засчитываем.</p>}
    {goal.state === "finished" && goal.previous.count === 0 && <p className="hint warn">
      За предыдущие 28 дней нет покупок для сравнения. Проверьте выписку и категорию.
    </p>}
  </>;
}

export function HabitGoalPanel({ generation, goal, openOperations }: {
  generation: number; goal: HabitGoal; openOperations: (filter: TxnJump, source: string) => void;
}) {
  const [action, setAction] = useState<"cancel" | "stop" | null>(null);
  const finish = useAction((...args: Parameters<typeof api.finishHabitGoal>) =>
    withBudgetWrite(generation, () => api.finishHabitGoal(...args)), () => setAction(null), { singleSubmit: true });
  const active = goal.state === "active";
  const usable = goal.available && goal.through !== null;
  const title = active ? "Отказаться от цели" : "Убрать цель";
  const open = (confirm: "cancel" | "stop") => {
    finish.setError(null);
    setAction(confirm);
  };
  const total = (before: boolean) => {
    const source = before ? "habit-goal-previous" : "habit-goal-current";
    return <button type="button" className="link" data-report-source={source}
      title={before ? "Открыть расходы за предыдущие 28 дней" : "Открыть расходы за время цели"}
      onClick={() => goal.categoryId && goal.through && openOperations({
        dateFrom: before ? goal.prevFrom : goal.from,
        dateTo: before ? goal.prevTo : goal.through,
        categoryId: goal.categoryId, counted: true, types: ["expense"],
      }, source)}>
      <M amount={before ? goal.previous.total : goal.current.total} currencyCode={goal.baseCurrency} />
    </button>;
  };
  return <section className="card habit-goal" data-testid="habit-goal" aria-label="Моя цель по привычке">
    <div className="habit-header">
      <h2>{goalStatus(goal)}</h2>
      <span className="habit-goal-name">{goal.categoryId && <CategoryMark id={goal.categoryId} size={22} />}{goal.categoryName}</span>
    </div>
    {!goal.available && <p className="hint warn">Категория перемещена, удалена или в архиве. Проверьте категории перед новой целью.</p>}
    {goal.available && !goal.through && <p>Цель начнётся {formatDate(goal.from)}. Проверьте дату компьютера.</p>}
    {usable && <div className="habit-columns">
      <div>
        <p>Цель с {formatDate(goal.from)} по {formatDate(goal.to)} · не больше {goal.target} покупок</p>
        <p className="hint">До цели · {dates(goal.prevFrom, goal.prevTo)}<br />
          За время цели · {dates(goal.from, goal.through ?? goal.from)}</p>
        {active && <div className="habit-goal-progress">
          День {goal.days} из 28
          <progress aria-label="Дни цели" value={goal.days} max={28} />
          {goal.days === 28 && <small>Итог появится завтра, когда закончится последний день.</small>}
        </div>}
        <History goal={goal} />
      </div>
      {!goal.missingRates.length && <div>
        <HabitAmountTable previous={goal.previous} current={goal.current} total={total}
          currency={goal.baseCurrency} headings={["До цели", "За время цели"]} />
        <Outcome goal={goal} />
      </div>}
    </div>}
    <div className="habit-goal-actions">
      {active && usable && <button className="btn small" type="button" onClick={() => open("stop")}>Завершить раньше</button>}
      <button className="link" type="button" onClick={() => open("cancel")}>{title}</button>
    </div>
    {action && <Modal title={action === "cancel" ? title : "Завершить раньше"} onClose={() => setAction(null)} dismissDisabled={finish.busy}>
      <p>{action === "cancel" ? "Уберём цель из отчёта. Все операции сохранятся, можно будет выбрать новую цель."
        : "В отчёте останутся данные по сегодняшний день. Результат за четыре недели не засчитаем."}</p>
      <ErrorText error={finish.error} />
      <div className="actions">
        <button type="button" className="btn" disabled={finish.busy} onClick={() => setAction(null)}>Назад</button>
        <button type="button" className="btn primary" disabled={finish.busy || !goal.id}
          onClick={() => goal.id && finish.run(goal.id, action === "cancel")}>
          {action === "cancel" ? title : "Завершить"}
        </button>
      </div>
    </Modal>}
  </section>;
}
