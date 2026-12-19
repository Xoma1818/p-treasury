import { useEffect, useRef, useState } from "react";
import { api, type ImportChanges, type ImportImpact, type ImportImpactRequest } from "../lib/api";
import { BaseMoney, Money } from "./Money";

type Result = { request: ImportImpactRequest; data: ImportImpact } | { request: ImportImpactRequest; error: string };

/** В одном диалоге одновременно работаем только с одним снимком базы.
 * Устаревший ответ не показываем даже на один кадр. */
export function useImportImpact(request: ImportImpactRequest | null) {
  const running = useRef(Promise.resolve());
  const [last, setLast] = useState<Result | null>(null);
  useEffect(() => {
    if (!request) {
      setLast(null);
      return;
    }
    let valid = true;
    const timeout = window.setTimeout(() => {
      running.current = running.current.then(async () => {
        if (!valid) return;
        try {
          const data = await api.importImpact(request);
          if (valid) setLast({ request, data });
        } catch (e) {
          if (valid) setLast({ request, error: String(e) });
        }
      });
    }, 180);
    return () => {
      valid = false;
      window.clearTimeout(timeout);
    };
  }, [request]);
  return !request ? null : last?.request === request ? last : "pending";
}

function AccountChanges({ rows }: { rows: ImportChanges["accounts"] }) {
  if (!rows.length) return <p className="hint">Остатки на счетах не изменятся.</p>;
  const amounts = rows.map(a => {
    const unit = { symbol: a.currencyCode, currencyCode: a.currencyCode, minorUnits: a.minorUnits, wholeUnits: false };
    return <li key={a.id}>
      <strong>{a.name}</strong>
      <span className="impact-balance">
        <span><span className="sr-only">Было </span><Money amount={a.before} {...unit} /></span>
        <span aria-hidden>→</span>
        <span><span className="sr-only">Станет </span><Money amount={a.after} {...unit} /></span>
        <span className="muted" data-testid="import-balance-delta">(<Money amount={a.delta} signed {...unit} />)</span>
      </span>
    </li>;
  });
  return <>
    <ul>{amounts.slice(0, 3)}</ul>
    {rows.length > 3 && <details>
      <summary>Остальные счета · {rows.length - 3}</summary>
      <ul>{amounts.slice(3)}</ul>
    </details>}
  </>;
}

export function ImportImpactPanel({ result, unresolved }: {
  result: ReturnType<typeof useImportImpact>;
  unresolved: number;
}) {
  if (!result) return null;
  if (result === "pending" || "error" in result) return (
    <div className="import-impact import-impact-status" role="status" tabIndex={result === "pending" ? undefined : 0}>
      {result === "pending"
        ? <p className="hint">Считаем изменения на копии бюджета…</p>
        : <p className="hint warn">Не удалось рассчитать изменения. {result.error}</p>}
    </div>
  );

  const row = result.data.ifAdded;
  const changes = row ?? result.data.totals;
  const { baseCurrency, income, expense, missingRates } = changes;
  return (
    <section className="import-impact" data-testid={row ? "import-impact-row" : "import-impact"}
      aria-label={row ? "Изменения от одной строки" : "Изменения после загрузки"} tabIndex={0} aria-live="polite">
      <div className="impact-summary">
        <strong>{row ? "Если добавить отдельно" : "Что изменится после загрузки"}</strong>
        <span data-testid="import-expense-delta">Траты <BaseMoney amount={expense} currencyCode={baseCurrency} wholeUnits={false} signed /></span>
        <span data-testid="import-income-delta">Доходы <BaseMoney amount={income} currencyCode={baseCurrency} wholeUnits={false} signed /></span>
      </div>
      {missingRates.length > 0 && <p className="hint warn">Неполный итог журнала. Нет курса для {missingRates.join(", ")}.</p>}
      <AccountChanges rows={changes.accounts} />
      {row
        ? <p className="hint">Сравнение с пропуском строки. Если пропустить, сумма этой строки не изменит остатки, траты и доходы.</p>
        : <p className="hint">Журнал Kazna за всё время без своих переводов. Остатки учитывают все проведённые операции, включая переводы и округления. Строки с ошибками пропускаем.{unresolved > 0 && " Строки без решения пока не включены."}</p>}
    </section>
  );
}
