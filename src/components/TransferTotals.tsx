import { useQuery } from "@tanstack/react-query";
import { api, type BankSums, type Sums, type TxnFilter } from "../lib/api";
import { AGGREGATE_STALE_MS } from "../lib/queryPolicy";
import { BankTransferSettings } from "./BankTransferSettings";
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
      title="Убрать из итогов переводы между своими счетами. Переводы другим людям и от них учитываются. Все строки остаются в журнале."
      onClick={() => { if (!busy) onChange(!checked); }}>
      <span className="switch" aria-hidden="true" /> Без переводов
    </button>
  );
}

export function BankSwitch({ checked, onChange, screen, transfers = false, disabled }: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  screen: "txn" | "home";
  transfers?: boolean;
  disabled?: boolean;
}) {
  const toggle = <button type="button" className="btn small transfer-totals-switch" role="switch" aria-checked={checked}
    data-testid={screen + (transfers ? "-bank-without-transfers" : "-bank-mode")} disabled={disabled}
    title={transfers ? "Исключить из итогов банковскую категорию «Переводы». Строки останутся видны." : "Использовать отметку «Учёт в аналитике» и вашу категорию из выписки."}
    onClick={() => onChange(!checked)}>
    <span className="switch" aria-hidden="true" /> {transfers ? "Без переводов" : "Как в банке"}
  </button>;
  if (!transfers) return toggle;
  return <div className="bank-transfer-controls">
    {toggle}
    <BankTransferSettings screen={screen} withoutTransfers={checked} disabled={disabled} />
  </div>;
}

export function useFlowSums(filter: TxnFilter, includeOwnTransfers: boolean, bankWithoutTransfers: boolean, daily: boolean, enabled = true) {
  const key = filter.bankMode ? ["bankSums", filter, !bankWithoutTransfers] : includeOwnTransfers ? ["sumFiltered", filter, "includeOwnTransfers"] : ["sumFiltered", filter];
  return useQuery<Sums | BankSums>({
    queryKey: daily ? [...key, "daily"] : key,
    queryFn: () => filter.bankMode ? api.bankSums(filter, !bankWithoutTransfers, daily) : api.sumFiltered(filter, includeOwnTransfers, daily),
    staleTime: AGGREGATE_STALE_MS,
    enabled,
  });
}

export function TransferTotals({ filter, includeOwnTransfers = false, bankWithoutTransfers = false, screen, daily = false }: {
  filter: TxnFilter;
  daily?: boolean;
  includeOwnTransfers?: boolean;
  bankWithoutTransfers?: boolean;
  screen: "txn" | "home";
}) {
  const sums = useFlowSums(filter, includeOwnTransfers, bankWithoutTransfers, daily);
  if (sums.isPending) return <p className="hint" role="status">Считаем итоги…</p>;
  if (sums.isError) return <p className="error" role="alert">Не удалось посчитать итоги. <button type="button" className="link" onClick={() => void sums.refetch()}>Повторить</button></p>;
  const { income, expense, total, baseCurrency, missingRates } = sums.data;
  const bank = "sourceRows" in sums.data ? sums.data : null;
  const turnover = !bank && includeOwnTransfers;
  return (
    <div className="transfer-totals">
      <dl className="flow-summary" data-testid={screen + "-flow-summary"} aria-label={bank ? "Итоги банковской аналитики" : includeOwnTransfers ? "Итоги со своими переводами" : "Итоги без своих переводов"}>
        <div><dt>{turnover ? "Доходы + входящие переводы" : "Доходы"}</dt><dd data-testid={screen + "-flow-income"}><BaseMoney amount={income} currencyCode={baseCurrency} animate /></dd></div>
        <div><dt>{turnover ? "Расходы + исходящие переводы" : "Расходы"}</dt><dd data-testid={screen + "-flow-expense"}><BaseMoney amount={expense} currencyCode={baseCurrency} animate /></dd></div>
        {(screen === "txn" || bank) && <div><dt>Разница</dt><dd data-testid={screen + "-flow-net"}><BaseMoney amount={total} currencyCode={baseCurrency} signed animate /></dd></div>}
      </dl>
      {bank && <p className="hint bank-coverage" data-testid={screen + "-bank-coverage"}>
        {bank.sourceRows > 0 && `Строк выписки в выборке — ${bank.sourceRows}, из них учтено отдельной суммой — ${bank.countedRows}. `}
        {bank.manualRows > 0 && `Строк вне выписки, учтённых отдельной суммой, — ${bank.manualRows}. `}
        {!bank.sourceRows && !bank.manualRows && "В этой выборке нет отдельных сумм. "}
        Учтённый возврат по покупке уменьшает траты на дату покупки. В журнале он виден на дату зачисления.
      </p>}
      {missingRates.length > 0 && <p className="warn">Итоги неполные. Добавьте курсы для {missingRates.join(", ")}.</p>}
    </div>
  );
}
