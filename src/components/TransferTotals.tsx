import { useQuery } from "@tanstack/react-query";
import { api, type TxnFilter } from "../lib/api";
import { AGGREGATE_STALE_MS } from "../lib/queryPolicy";
import { BaseMoney } from "./Money";
import "./transferTotals.css";

export function TransferTotalsSwitch({ checked, onChange, testId, disabled, busy }: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  testId: string;
  disabled?: boolean;
  busy?: boolean;
}) {
  return (
    <button type="button" className="btn small transfer-totals-switch" role="switch" aria-checked={checked}
      disabled={disabled} aria-busy={busy || undefined} aria-disabled={busy || undefined} data-testid={testId}
      title="Прибавить к итогам переводы между своими счетами. Переводы другим людям и от них учитываются в обоих режимах."
      onClick={() => { if (!busy) onChange(!checked); }}>
      <span className="switch" aria-hidden="true" /> Свои переводы в итогах
    </button>
  );
}

export function TransferTotals({ filter, includeOwnTransfers, screen }: {
  filter: TxnFilter;
  includeOwnTransfers: boolean;
  screen: "txn" | "home";
}) {
  const sums = useQuery({
    queryKey: includeOwnTransfers ? ["sumFiltered", filter, "includeOwnTransfers"] : ["sumFiltered", filter],
    queryFn: () => api.sumFiltered(filter, includeOwnTransfers),
    staleTime: AGGREGATE_STALE_MS,
  });
  if (sums.isPending) return <p className="hint" role="status">Считаем итоги…</p>;
  if (sums.isError) return <p className="error" role="alert">Не удалось посчитать итоги. <button type="button" className="link" onClick={() => void sums.refetch()}>Повторить</button></p>;
  const { income, expense, total, baseCurrency, missingRates } = sums.data;
  return (
    <div className="transfer-totals">
      <dl className="flow-summary" data-testid={screen + "-flow-summary"} aria-label={includeOwnTransfers ? "Итоги со своими переводами" : "Итоги без своих переводов"}>
        <div><dt>{includeOwnTransfers ? "Доходы + входящие переводы" : "Доходы"}</dt><dd data-testid={screen + "-flow-income"}><BaseMoney amount={income} currencyCode={baseCurrency} /></dd></div>
        <div><dt>{includeOwnTransfers ? "Расходы + исходящие переводы" : "Расходы"}</dt><dd data-testid={screen + "-flow-expense"}><BaseMoney amount={expense} currencyCode={baseCurrency} /></dd></div>
        {screen === "txn" && <div><dt>Разница</dt><dd data-testid="txn-flow-net"><BaseMoney amount={total} currencyCode={baseCurrency} signed /></dd></div>}
      </dl>
      {missingRates.length > 0 && <p className="warn">Итоги неполные. Добавьте курсы для {missingRates.join(", ")}.</p>}
    </div>
  );
}
