import { useEffect, useState } from "react";
import { queueImportImpact } from "../lib/importImpactQueue";
import { api, type BankImportDecision, type ImportChanges, type ImportImpact, type ImportImpactRequest } from "../lib/api";
import { BaseMoney, Money } from "./Money";

type Result = { request: ImportImpactRequest; data: ImportImpact } |
  { request: ImportImpactRequest; error: string; retry: () => void };

/** Устаревший ответ не показываем даже на один кадр. */
export function useImportImpact(request: ImportImpactRequest | null) {
  const [last, setLast] = useState<Result | null>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!request) {
      setLast(null);
      return;
    }
    let valid = true;
    const timeout = window.setTimeout(async () => {
      try {
        const data = await queueImportImpact(() => valid, () => api.importImpact(request));
        if (valid && data) setLast({ request, data });
      } catch (e) {
        if (valid) setLast({ request, error: String(e), retry: () => {
          setLast(null);
          setAttempt(n => n + 1);
        } });
      }
    }, 180);
    return () => {
      valid = false;
      window.clearTimeout(timeout);
    };
  }, [request, attempt]);
  return !request ? null : last?.request === request ? last : "pending";
}

function AccountChanges({ rows, prefix }: { rows: ImportChanges["accounts"]; prefix: string }) {
  if (!rows.length) return <p className="hint">Остатки на счетах не изменятся.</p>;
  const amounts = rows.map(a => {
    const unit = { symbol: a.currencyCode, currencyCode: a.currencyCode, minorUnits: a.minorUnits, wholeUnits: false };
    return <li key={a.id}>
      <strong>{a.name}</strong>
      <span className="impact-balance">
        <span><span className="sr-only">Было </span><Money amount={a.before} {...unit} /></span>
        <span aria-hidden>→</span>
        <span><span className="sr-only">Станет </span><Money amount={a.after} {...unit} /></span>
        <span className="muted" data-testid={prefix + "-balance-delta"}>(<Money amount={a.delta} signed {...unit} />)</span>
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

function Figures({ changes, prefix = "import" }: { changes: ImportChanges; prefix?: string }) {
  const { baseCurrency, bank } = changes;
  const totals = (label: string, values: Pick<ImportChanges, "income" | "expense" | "missingRates">, id: string) => <>
    <div className="impact-summary">
      <strong>{label}</strong>
      <span data-testid={id + "-expense-delta"}>Траты <BaseMoney amount={values.expense} currencyCode={baseCurrency} wholeUnits={false} signed /></span>
      <span data-testid={id + "-income-delta"}>Доходы <BaseMoney amount={values.income} currencyCode={baseCurrency} wholeUnits={false} signed /></span>
    </div>
    {values.missingRates.length > 0 && <p className="hint warn">Неполный итог. Нет курса для {values.missingRates.join(", ")}.</p>}
  </>;
  return <>
    {totals("Журнал Kazna", changes, prefix)}
    {bank && totals(bank.withoutTransfers ? "Как в банке · без переводов" : "Как в банке · с учётом настроек переводов", bank, prefix + "-bank")}
    <AccountChanges rows={changes.accounts} prefix={prefix} />
  </>;
}

function rowHeading(action?: BankImportDecision["action"]) {
  if (action === "link") return "Если связать с выбранной записью";
  if (action === "skip" || action === "rememberSkip") return "Если пропустить строку";
  return "Если добавить отдельно";
}

export function ImportImpactPanel({ result, unresolved }: {
  result: ReturnType<typeof useImportImpact>;
  unresolved: number;
}) {
  if (!result) return null;
  if (result === "pending" || "error" in result) return (
    <div className="import-impact import-impact-status" role="status" tabIndex={result === "pending" ? undefined : 0}>
      {result === "pending"
        ? <>
          <strong>Считаем изменения на копии бюджета…</strong>
          <p className="hint">Для большого бюджета Kazna использует временный файл. После расчёта копия удалится. Операции пока не загружены.</p>
        </>
        : <>
          <p className="hint warn">Не удалось рассчитать изменения. {result.error}</p>
          <div><button type="button" className="btn small" onClick={result.retry}>Повторить расчёт</button></div>
        </>}
    </div>
  );

  const { row, totals } = result.data;
  const choice = result.request.reviewLine === null ? undefined : result.request.bankDecisions[result.request.reviewLine];
  const fileHint = <p className="hint">За всё время. В журнале Kazna свои переводы не входят в траты и доходы. Остатки учитывают переводы и округления. Строки с ошибками пропускаем.{unresolved > 0 && " Строки без решения пока не включены."}</p>;
  return (
    <section className="import-impact" data-testid={row ? "import-impact-row" : "import-impact"}
      aria-label={row ? "Изменения от одной строки" : "Изменения после загрузки"} tabIndex={0} aria-live="polite">
      <strong>{row ? rowHeading(choice?.action) : "Что изменится после загрузки"}</strong>
      <Figures changes={row ?? totals} />
      {row ? <>
        <p className="hint">Только эта строка по сравнению с её пропуском.</p>
        <details data-testid="import-impact-file">
          <summary>Итог по всему файлу {choice ? "с этим решением" : "без этой строки"}</summary>
          <Figures changes={totals} prefix="import-file" />
          {fileHint}
        </details>
      </> : fileHint}
    </section>
  );
}
