import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api } from "../lib/api";
import { formatDate } from "../lib/dates";
import { goalOperations, goalStatus, targetCount, type GoalDraft, type HabitGoal, type HabitScope } from "../lib/habitGoal";
import type { TxnJump } from "../lib/store";
import { withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { useDebounced } from "../lib/useDebounced";
import { useCategories } from "../lib/queries";
import { Checkpoints, dates, Effects, Pauses, purchases } from "./HabitGoalProgress";
import { CategoryMark } from "./CategoryMark";
import { HabitAmountTable } from "./HabitGoalTable";
import { ErrorText, Modal } from "./Modal";
import { BaseMoney as M } from "./Money";
import "./HabitGoal.css";

function Coverage({ goal }: { goal: HabitGoal }) {
  const preview = goal.state === "preview" || !goal.through;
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

const labels = { category: "Категория", payee: "Магазин", tag: "Тег" };

export function HabitGoalDialog({ generation, initial, now, fewer, onClose }: {
  generation: number; initial: GoalDraft; now: string; fewer: number; onClose: () => void;
}) {
  const [scope, setScope] = useState(initial.scope);
  const origin = initial.replaceId ?? initial.historyId;
  const [draft, setDraft] = useState<string | null>(initial.target == null ? null : String(initial.target));
  const categories = useCategories();
  const tags = useQuery({ queryKey: ["habits", generation, "tags"], queryFn: api.listTags, enabled: scope.kind === "tag" });
  const term = useDebounced(scope.key.trim());
  const hints = useQuery({
    queryKey: ["habits", generation, "payees", term],
    queryFn: () => api.payeeHints("expense", term),
    enabled: scope.kind === "payee" && term === scope.key.trim(),
  });
  const valid = !!scope.key.trim() && (scope.kind !== "payee" || scope.key.trim() === term);
  const query = useQuery({
    queryKey: ["habits", generation, "goalPreview", now, scope, origin],
    queryFn: () => api.previewHabitGoal(scope, origin),
    enabled: valid,
    retry: false,
  });
  const start = useAction((...args: Parameters<typeof api.createHabitGoal>) =>
    withBudgetWrite(generation, () => api.createHabitGoal(...args)), onClose, { singleSubmit: true });
  const change = (next: HabitScope) => { setScope(next); setDraft(null); start.setError(null); };
  const goal = query.isError || !valid ? undefined : query.data;
  const count = goal?.previous.count ?? 0;
  const value = draft ?? String(Math.max(0, count - fewer));
  const keep = goal?.repeatTarget;
  const target = targetCount(value, count, keep);
  const ready = goal?.state === "preview" && goal.available && !goal.missingRates.length && (count > 0 || keep != null);
  const disabled = !ready || target == null || start.busy || query.isFetching || query.isError;
  const choices = scope.kind === "tag" ? tags.data : categories.data?.filter(c => c.kind === "expense" && !c.parentId);
  const choiceError = scope.kind === "tag" ? tags.error : scope.kind === "category" ? categories.error : hints.error;
  return <Modal title={initial.target != null ? "Повторить цель" : "Цель на 4 недели"} onClose={onClose} dismissDisabled={start.busy}>
    <div className="habit-scope">
      <label>Что отслеживать
        <select value={scope.kind} disabled={start.busy} onChange={e => change({ kind: e.target.value as HabitScope["kind"], key: "" })}>
          {Object.entries(labels).map(([k, label]) => <option key={k} value={k}>{label}</option>)}
        </select>
      </label>
      {scope.kind === "payee" ? <label>Магазин из журнала
        <input value={scope.key} placeholder="Начните вводить название" list="habit-payees"
          onChange={e => change({ ...scope, key: e.target.value })} disabled={start.busy} />
        <datalist id="habit-payees">{hints.data?.map(h => <option key={h.payee} value={h.payee} />)}</datalist>
      </label> : <label>{labels[scope.kind]}
        <select value={scope.key} disabled={start.busy} onChange={e => change({ ...scope, key: e.target.value })}>
          <option value="">Выберите из списка</option>
          {choices?.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}
        </select>
      </label>}
    </div>
    {scope.kind === "tag" && !tags.isError && tags.data?.length === 0 && <p className="hint">Сначала добавьте тег к покупкам в журнале.</p>}
    {scope.kind === "payee" && <p className="hint">Берём целое название получателя без учёта регистра.</p>}
    <ErrorText error={choiceError ? String(choiceError) : null} />
    {query.isLoading && <p role="status">Считаем покупки за 28 дней…</p>}
    {goal?.state === "preview" && <div className="habit-goal-form">
      <h3>{goal.categoryName} · {dates(goal.from, goal.to)}</h3>
      <p>За предыдущие 28 дней ({dates(goal.prevFrom, goal.prevTo)}) — {purchases(count)}.
        {goal.previous.average != null && <> Средний чек <M amount={goal.previous.average} currencyCode={goal.baseCurrency} />.</>}
      </p>
      <Coverage goal={goal} />
      {ready && keep != null && <p className="hint">Можно сохранить достигнутый лимит · {purchases(keep)}.</p>}
      {ready && <label>Не больше покупок за 28 дней
        <input aria-label="Целевое число покупок" type="number" step={1} min={0} max={Math.max(count - 1, keep ?? 0)} value={value}
          aria-invalid={target == null} disabled={start.busy} onChange={e => setDraft(e.target.value)} />
      </label>}
      {ready && target == null && <p className="error" role="alert">
        {count ? <>Укажите целое число от 0 до {count - 1}{keep != null && keep >= count && <> или прежний лимит {keep}</>}.</>
          : <>Можно повторить только прежний лимит {keep}.</>}
      </p>}
      {!count && keep == null && !goal.missingRates.length && <p className="hint">
        Для цели нужна хотя бы одна покупка по выбранному условию за предыдущие 28 дней.
      </p>}
      <p className="hint">Срок начинается сегодня независимо от периода отчёта. Цель не изменит лимиты, остатки и операции.</p>
    </div>}
    {initial.replaceId && <p className="hint">Когда начнёте новый цикл, текущий результат сохранится в истории.</p>}
    <ErrorText error={start.error ?? (query.error ? String(query.error) : null)} />
    <div className="actions">
      <button type="button" className="btn" disabled={start.busy} onClick={onClose}>Отмена</button>
      <button type="button" className="btn primary" data-testid="habit-goal-save" disabled={disabled}
        onClick={() => { if (!disabled && goal && target != null) start.run(scope, goal.from, target, origin); }}>
        Начать сегодня
      </button>
    </div>
  </Modal>;
}

function Outcome({ goal }: { goal: HabitGoal }) {
  const money = (amount: number) => <M amount={amount} currencyCode={goal.baseCurrency} />;
  const { expenseChange, purchaseChange, expected, expectedSaving } = goal;
  return <>
    {expected !== null && expectedSaving !== null && (
      <p>При прежнем среднем чеке целевые покупки стоят {money(expected)}.
        {expectedSaving > 0 && <> Ожидаемое снижение — {money(expectedSaving)}.</>}
      </p>
    )}
    {expenseChange !== null && purchaseChange !== null && <div data-testid="habit-goal-result">
      <Effects data={goal} currency={goal.baseCurrency} />
      {expenseChange !== purchaseChange && <p> Изменение стоимости самих покупок <M amount={purchaseChange} signed currencyCode={goal.baseCurrency} />. Другие составляющие показаны в таблице.</p>}
    </div>}
    {goal.state === "stopped" && <p className="hint">За неполный срок результат не засчитываем.</p>}
    {goal.state === "finished" && goal.previous.count === 0 && <p className="hint">
      За предыдущие 28 дней не было покупок для расчёта среднего чека.
    </p>}
  </>;
}

type Repeat = (draft: GoalDraft) => void;

function RepeatButton({ goal, repeat, replaceId }: { goal: HabitGoal; repeat: Repeat; replaceId?: string }) {
  return <button className="btn small" type="button" onClick={() =>
    repeat({ scope: goal.scope, target: goal.target ?? undefined, replaceId, historyId: goal.id ?? undefined })}>Повторить цель</button>;
}

export function HabitGoalHistory({ generation, repeat }: { generation: number; repeat?: Repeat }) {
  const history = useQuery({ queryKey: ["habits", generation, "history"], queryFn: api.habitGoalHistory });
  if (history.isError) return <ErrorText error={String(history.error)} />;
  if (!history.data?.length) return null;
  return <details className="card habit-archive" data-testid="habit-goal-history">
    <summary>История целей · {history.data.length}</summary>
    <p className="hint">Показаны суммы на момент сохранения. Исправления в журнале их не меняют.</p>
    {history.data.map(g => <details key={g.id} className="habit-snapshot">
      <summary>{g.categoryName} · {dates(g.from, g.through ?? g.to)} · {goalStatus(g)}</summary>
      <p>{labels[g.scope.kind]} · {g.categoryName} · лимит {g.target} · {g.days} из 28 дней</p>
      <Pauses goal={g} />
      {g.available && !g.missingRates.length && <>
        <HabitAmountTable previous={g.previous} current={g.current} headings={["До цели", "За время цели"]}
          currency={g.baseCurrency} total={before => <M amount={before ? g.previous.total : g.current.total} currencyCode={g.baseCurrency} />} />
        <Outcome goal={g} />
      </>}
      {!!g.missingRates.length && <p className="hint warn">На момент сохранения не было курсов для {g.missingRates.join(", ")}.</p>}
      {g.available && g.state === "finished" && g.met == null && !g.missingRates.length && <p className="hint warn">Для итога не хватило данных за оба периода.</p>}
      {g.available && <Checkpoints goal={g} />}
      {repeat && <div className="habit-goal-actions"><RepeatButton goal={g} repeat={repeat} /></div>}
    </details>)}
  </details>;
}

type Action = "cancel" | "stop" | "pause" | "resume";

export function HabitGoalPanel({ generation, goal, openOperations, repeat }: {
  generation: number; goal: HabitGoal; openOperations: (filter: TxnJump, source: string) => void; repeat: Repeat;
}) {
  const [action, setAction] = useState<Action | null>(null);
  const [reason, setReason] = useState("");
  const change = useAction((choice: Action, id: string) => withBudgetWrite(generation, () =>
    choice === "pause" || choice === "resume" ? api.pauseHabitGoal(id, choice === "pause", reason)
      : api.finishHabitGoal(id, choice === "cancel")), () => setAction(null), { singleSubmit: true });
  const active = goal.state === "active";
  const paused = goal.state === "paused";
  const ended = goal.state === "finished" || goal.state === "stopped";
  const usable = goal.available && !!goal.through;
  const titles = { cancel: ended ? "Убрать цель" : "Отказаться от цели", stop: "Завершить раньше", pause: "Поставить на паузу", resume: "Продолжить цель" };
  const open = (confirm: Action) => {
    change.setError(null);
    setReason("");
    setAction(confirm);
  };
  const total = (before: boolean) => {
    const source = before ? "habit-goal-previous" : "habit-goal-current";
    return <button type="button" className="link" data-report-source={source}
      title={before ? "Открыть расходы за предыдущие 28 дней" : "Открыть расходы за время цели"}
      onClick={() => openOperations(goalOperations(goal, before), source)}>
      <M amount={before ? goal.previous.total : goal.current.total} currencyCode={goal.baseCurrency} />
    </button>;
  };
  return <section className="card habit-goal" data-testid="habit-goal" aria-label="Моя цель по привычке">
    <div className="habit-header">
      <h2>{goalStatus(goal)}</h2>
      <span className="habit-goal-name">{goal.categoryId && <CategoryMark id={goal.categoryId} size={22} />}
        {goal.scope && labels[goal.scope.kind]} · {goal.categoryName}
      </span>
    </div>
    {!goal.available && <p className="hint warn">{goal.scope?.kind === "tag" ? "Тег удалён." : "Категория перемещена, удалена или в архиве."} Выберите другое условие для новой цели.</p>}
    {goal.available && !goal.through && !paused && <p>Цель начнётся {formatDate(goal.from)}. Проверьте дату компьютера.</p>}
    {goal.available && <Pauses goal={goal} />}
    {paused && <p>Отсчёт остановлен. Прошло {goal.days} из 28 дней. Новая дата окончания появится после продолжения.</p>}
    {usable && <div className="habit-columns">
      <div>
        <p>Цель с {formatDate(goal.from)}{!paused && <> по {formatDate(goal.to)}</>} · лимит {goal.target}</p>
        <p className="hint">До цели · {dates(goal.prevFrom, goal.prevTo)}<br />
          За время цели · {dates(goal.from, goal.through ?? goal.from)}</p>
        {active && <div className="habit-goal-progress">
          День {goal.days} из 28
          <progress aria-label="Дни цели" value={goal.days} max={28} />
          {goal.days === 28 && <small>Итог появится завтра, когда закончится последний день.</small>}
        </div>}
        {!ended && goal.remaining != null && goal.target != null && <p data-testid="habit-goal-remaining">
          По записям в журнале · {goal.current.count} из {goal.target} покупок.
          {" "}{goal.current.count > goal.target ? `Сверх лимита — ${purchases(goal.current.count - goal.target)}.`
            : goal.remaining ? `До лимита — ${purchases(goal.remaining)}.` : "Лимит исчерпан."}
        </p>}
        <Coverage goal={goal} />
      </div>
      {!goal.missingRates.length && <div>
        <HabitAmountTable previous={goal.previous} current={goal.current} total={total}
          currency={goal.baseCurrency} headings={["До цели · 28 дней", "За время цели"]} />
        <Outcome goal={goal} />
      </div>}
    </div>}
    {usable && <Checkpoints goal={goal} />}
    <div className="habit-goal-actions">
      {ended && goal.id && <RepeatButton goal={goal} repeat={repeat} replaceId={goal.id} />}
      {active && usable && <button className="btn small" type="button" onClick={() => open("pause")}>{titles.pause}</button>}
      {paused && <button className="btn small" type="button" onClick={() => open("resume")}>{titles.resume}</button>}
      {active && usable && <button className="btn small" type="button" onClick={() => open("stop")}>{titles.stop}</button>}
      <button className="link" type="button" onClick={() => open("cancel")}>{titles.cancel}</button>
    </div>
    {action && <Modal title={titles[action]} onClose={() => setAction(null)} dismissDisabled={change.busy}>
      {action === "cancel" && <p>{ended ? "Сохраним текущий результат в истории целей. После этого можно начать новую цель."
        : "Уберём цель без сохранения результата. Все операции сохранятся, можно будет выбрать новую цель."}</p>}
      {action === "stop" && <p>В отчёте останутся данные по сегодняшний день. Результат за четыре недели не засчитаем.</p>}
      {action === "pause" && <>
        <p>С сегодняшнего дня приостановим отсчёт. Покупки в дни паузы останутся в журнале и бюджете. Срок цели продлится.</p>
        <label className="habit-pause-reason">Причина паузы, по желанию
          <input type="text" maxLength={200} disabled={change.busy} value={reason} onChange={e => setReason(e.target.value)} />
        </label>
      </>}
      {action === "resume" && <p>Сегодняшние покупки войдут в цель. Осталось дней с учётом сегодняшнего — {28 - goal.days}.</p>}
      <ErrorText error={change.error} />
      <div className="actions">
        <button type="button" className="btn" disabled={change.busy} onClick={() => setAction(null)}>Назад</button>
        <button type="button" className="btn primary" disabled={change.busy || !goal.id}
          onClick={() => goal.id && change.run(action, goal.id)}>
          {action === "stop" ? "Завершить" : titles[action]}
        </button>
      </div>
    </Modal>}
  </section>;
}
