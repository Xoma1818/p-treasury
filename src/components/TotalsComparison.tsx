import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { api, TXN_TYPES, type ComparisonInput, type ComparisonRow, type Currency, type TotalsComparison, type Txn } from "../lib/api";
import { formatDate } from "../lib/dates";
import { useAccounts, useCurrencies, useSettings } from "../lib/queries";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { Modal } from "./Modal";
import { Money } from "./Money";
import "./totalsComparison.css";

type Group = { reason: string; rows: ComparisonRow[]; income: number; expense: number };
const PAGE = 20;

// Курсы, доли и возвраты уже применены ядром. Складываем только показанные
// разницы в минимальных единицах, в том числе когда они взаимно погашаются.
export function comparisonGroups(rows: ComparisonRow[]): Group[] | null {
  const groups = new Map<string, ComparisonRow[]>();
  for (const row of rows) {
    if (![row.bankIncome, row.bankExpense, row.regularIncome, row.regularExpense].every(Number.isSafeInteger)) return null;
    const entries = groups.get(row.reason) ?? [];
    entries.push(row);
    groups.set(row.reason, entries);
  }
  const result = Array.from(groups, ([reason, entries]) => ({
    reason, rows: entries,
    income: Number(entries.reduce((sum, r) => sum + BigInt(r.bankIncome) - BigInt(r.regularIncome), 0n)),
    expense: Number(entries.reduce((sum, r) => sum + BigInt(r.bankExpense) - BigInt(r.regularExpense), 0n)),
  }));
  return result.every(g => Number.isSafeInteger(g.income) && Number.isSafeInteger(g.expense)) ? result : null;
}

function period({ from, to }: ComparisonInput) {
  if (from && to) return from === to ? formatDate(from) : formatDate(from) + " – " + formatDate(to);
  return from ? "С " + formatDate(from) : to ? "По " + formatDate(to) : "За всё время";
}

export function TotalsComparisonDialog({ input, onClose }: { input: ComparisonInput; onClose: () => void }) {
  const result = useQuery({
    queryKey: ["compareTotals", currentBudgetGeneration(), input],
    queryFn: () => api.compareTotals(input), retry: false, gcTime: 0,
  });
  const accounts = useAccounts(true);
  const currencies = useCurrencies();
  const settings = useSettings().data;
  const name = input.accountId ? accounts.data?.find(a => a.id === input.accountId)?.name : "Все счета";
  const currency = currencies.data?.find(c => c.code === result.data?.regular.baseCurrency);
  const failed = result.isError || currencies.isError || (!!input.accountId && accounts.isError);
  const retry = () => {
    void result.refetch();
    if (currencies.isError) void currencies.refetch();
    if (accounts.isError) void accounts.refetch();
  };
  return <Modal title="Почему отличаются итоги?" wide onClose={onClose}>
    <div className="totals-comparison" data-testid="totals-comparison">
      <strong>{name ?? "Выбранный счёт"} · {period(input)}</strong>
      <p className="hint">
        {input.counted ? "В Kazna действуют даты учёта и доли расходов." : "В журнале Kazna учитывает даты движения денег."}
        {" "}В режиме «Как в банке» действуют даты и отметки выписки. Учтённый возврат уменьшает расход в день покупки.
      </p>
      <p className="hint">{input.withoutTransfers
        ? "«Без переводов» исключает свои переводы в Kazna и всю категорию «Переводы» в режиме «Как в банке»."
        : "В Kazna включены свои переводы. В режиме «Как в банке» действуют ваши настройки переводов."}</p>
      {failed ? <p role="alert" className="error">
        {settings && settings.hide_amounts !== "1" && result.error ? String(result.error) : "Не удалось сравнить итоги."}{" "}
        <button className="link" type="button" disabled={result.isFetching} onClick={retry}>Повторить</button>
      </p> : result.isPending || currencies.isPending || (input.accountId && accounts.isPending) ?
        <p role="status">Сравниваем операции…</p> :
        !name || !currency || currency.code !== result.data.bank.baseCurrency ?
          <p role="alert" className="warn">Не удалось определить общий счёт и валюту. Проверьте выбор счетов.</p> :
          <ComparisonBody data={result.data} currency={currency} input={input} />}
    </div>
    <div className="actions"><span className="spacer" />
      <button type="button" className="btn" onClick={onClose}>Закрыть</button>
    </div>
  </Modal>;
}

function exact(currency: Currency, amount: number, signed = false) {
  return <Money amount={amount} symbol={currency.symbol} currencyCode={currency.code}
    minorUnits={currency.minorUnits} wholeUnits={false} signed={signed} />;
}

function ComparisonBody({ data, currency, input }: { data: TotalsComparison; currency: Currency; input: ComparisonInput }) {
  const groups = useMemo(() => comparisonGroups(data.rows), [data.rows]);
  const { regular, bank } = data;
  const missing = [...new Set([...regular.missingRates, ...bank.missingRates])];
  const metrics = [
    { label: "Доходы", regular: regular.income, bank: bank.income },
    { label: "Расходы", regular: regular.expense, bank: bank.expense },
  ];
  if (!groups || metrics.some(m => ![m.regular, m.bank, m.bank - m.regular].every(Number.isSafeInteger))) {
    return <p role="alert" className="warn">Сумма выходит за допустимые пределы.</p>;
  }
  return <>
    {missing.length > 0 && <p className="warn" role="alert">Итоги неполные. Добавьте курсы для {missing.join(", ")}.</p>}
    <div className="comparison-table">
      <table className="table" aria-label="Сравнение итогов">
        <thead><tr><th>Показатель</th><th>Kazna</th><th>Как в банке</th><th>Разница</th></tr></thead>
        <tbody>{metrics.map(m => <tr key={m.label}>
          <th scope="row">{m.label}</th>
          <td>{exact(currency, m.regular)}</td>
          <td>{exact(currency, m.bank)}</td>
          <td>{exact(currency, m.bank - m.regular, true)}</td>
        </tr>)}</tbody>
      </table>
    </div>
    <p className="hint">Разница равна итогу «Как в банке» за вычетом итога Kazna. На остатки счетов это сравнение не влияет.</p>
    {!groups.length && !missing.length && <p className="ok">Итоги и учтённые суммы по операциям совпадают.</p>}
    {groups.length > 0 && <p>Откройте причину, чтобы увидеть операции. Части чека и связанные возвраты показаны вместе.</p>}
    {groups.map(g => <ReasonGroup key={g.reason} group={g} currency={currency} input={input} />)}
  </>;
}

function ReasonGroup({ group, currency, input }: { group: Group; currency: Currency; input: ComparisonInput }) {
  const [open, setOpen] = useState(false);
  const [page, setPage] = useState(0);
  const offset = Math.min(page, Math.ceil(group.rows.length / PAGE) - 1) * PAGE;
  const rows = group.rows.slice(offset, offset + PAGE);
  return <section className="comparison-reason" data-testid="comparison-reason">
    <button className="comparison-heading" type="button" aria-expanded={open} onClick={() => setOpen(!open)}>
      <span>{group.reason}{"\u00a0·\u00a0"}{group.rows.length}</span>
      <span><small>Доходы</small>{exact(currency, group.income, true)}</span>
      <span><small>Расходы</small>{exact(currency, group.expense, true)}</span>
    </button>
    {open && <div className="comparison-list">
      {group.rows.length > PAGE && <Pages offset={offset} total={group.rows.length} setPage={setPage} />}
      {rows.map(row => <Contribution key={row.ids[0]} row={row} currency={currency} input={input} />)}
    </div>}
  </section>;
}

function Pages({ offset, total, setPage }: { offset: number; total: number; setPage: (page: number) => void }) {
  return <div className="comparison-pages">
    <button type="button" className="link" disabled={!offset} onClick={() => setPage(offset / PAGE - 1)}>Назад</button>
    <span role="status">{offset + 1}–{Math.min(offset + PAGE, total)} из {total}</span>
    <button type="button" className="link" disabled={offset + PAGE >= total} onClick={() => setPage(offset / PAGE + 1)}>Далее</button>
  </div>;
}

function Contribution({ row, currency, input }: { row: ComparisonRow; currency: Currency; input: ComparisonInput }) {
  const [open, setOpen] = useState(false);
  return <div className="comparison-contribution" data-testid="comparison-position">
    <button type="button" className="link" aria-expanded={open} onClick={() => setOpen(!open)}>
      {formatDate(row.date)} · {row.payee || "Операция"} · {open ? "Скрыть записи" : "Показать записи"} ({row.ids.length})
    </button>
    <div className="comparison-pair">
      <span>Kazna</span>
      <span>Доходы {exact(currency, row.regularIncome)}</span>
      <span>Расходы {exact(currency, row.regularExpense)}</span>
    </div>
    <div className="comparison-pair">
      <span>Как в банке</span>
      <span>Доходы {exact(currency, row.bankIncome)}</span>
      <span>Расходы {exact(currency, row.bankExpense)}</span>
    </div>
    {open && <ComparisonEntries ids={row.ids} input={input} />}
  </div>;
}

export function ComparisonEntries({ ids, input }: { ids: string[]; input: ComparisonInput }) {
  const [page, setPage] = useState(0);
  // Счёт и даты не ограничиваем. Возврат мог прийти позже или на другую карту.
  const offset = Math.min(page, Math.ceil(ids.length / PAGE) - 1) * PAGE;
  const filter = { paymentIds: ids.slice(offset, offset + PAGE), bankMode: true };
  const rows = useQuery({
    queryKey: ["comparisonEntries", currentBudgetGeneration(), filter],
    queryFn: () => api.listTransactions(filter), gcTime: 0, retry: false,
  });
  return <div className="comparison-entries">
    {ids.length > PAGE && <Pages offset={offset} total={ids.length} setPage={setPage} />}
    {rows.isError ? <p role="alert">Не удалось получить операции.{" "}
      <button type="button" className="link" disabled={rows.isFetching} onClick={() => void rows.refetch()}>Повторить</button>
    </p> : !rows.data ? <p role="status">Загружаем записи…</p> : <>
      {rows.data.items.length !== filter.paymentIds.length && <p className="warn">Состав операций изменился. Откройте сравнение заново.</p>}
      {rows.data.items.map(item => <Entry key={item.id} item={item} input={input} />)}
    </>}
  </div>;
}

function Entry({ item, input }: { item: Txn; input: ComparisonInput }) {
  const accounts = useAccounts(true);
  const outside = (input.from && item.date < input.from) || (input.to && item.date > input.to);
  const label = item.refund ? "Возврат" : item.unpairedOwnTransfer ? "Свой перевод" : TXN_TYPES[item.type];
  const amount = item.type === "expense" || item.type === "transfer" ? -item.amount : item.amount;
  return <div data-testid="comparison-entry">
    <div className="comparison-entry-heading">
      <span>{formatDate(item.date)} · {label}{outside && " · вне периода"}</span>
      <strong>{Number.isSafeInteger(amount) ? <Money amount={amount} symbol={item.currencySymbol}
        currencyCode={item.currencyCode} minorUnits={item.minorUnits} wholeUnits={false} signed /> : "—"}
        {item.toAmount !== null && Number.isSafeInteger(item.toAmount) && item.toCurrencySymbol && item.toMinorUnits !== null &&
          <> → <Money amount={item.toAmount} symbol={item.toCurrencySymbol} minorUnits={item.toMinorUnits} wholeUnits={false} signed /></>}
      </strong>
    </div>
    <div>{item.accountName}{item.toAccountName && " → " + item.toAccountName}
      {item.payee && " · " + item.payee}{item.categoryName && " · " + item.categoryName}</div>
    {item.bankLegs?.map((leg, index) => {
      const account = accounts.data?.find(a => a.id === leg.accountId);
      return <p className="hint" key={index}>
        {[leg.isManual ? "Без строки выписки" : "Выписка от " + formatDate(leg.date), account?.name,
        leg.category, leg.inclusionOverride !== null ? leg.inclusionOverride ? "учёт включён вручную" : "учёт выключен вручную" :
          !leg.isManual && (leg.inAnalytics === null ? "нет отметки банка" : leg.inAnalytics ? "учёт включён" : "учёт выключен"),
        leg.isTransfer && input.withoutTransfers ? "исключён фильтром переводов" :
          leg.excludedByTransferSettings && "исключён настройками переводов",
        leg.refundPurchaseDate && "к покупке от " + formatDate(leg.refundPurchaseDate),
        leg.refundPurchaseIncluded === false && "покупка исключена из итогов"].filter(Boolean).join(" · ")}
        {!leg.isManual && account && Number.isSafeInteger(leg.signedAmount) &&
          <> · {item.splitId && "чек целиком "}<Money amount={leg.signedAmount} signed wholeUnits={false}
            currencyCode={account.currencyCode} symbol={account.currencySymbol} minorUnits={account.minorUnits} /></>}
      </p>;
    })}
  </div>;
}
