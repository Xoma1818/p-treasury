import type { Account, Currency } from "../lib/api";
import type { BankPreview, BankTotals } from "../lib/bankPreview";
import { formatDate } from "../lib/dates";
import { formatMoney } from "../lib/money";
import { modeTitle } from "./BankCardCheck";
import { TxnOperationLink } from "./TxnOperationLink";
import "./bankRefunds.css";

type Money = (n: number) => string;

export function BankModes({ data, money, preview }: {
  data: BankPreview;
  money: Money;
  preview: boolean;
}) {
  const row = (label: string, values: BankTotals) => <tr>
    <th scope="row">{label}</th>
    {values.missing.length > 0
      ? <td colSpan={preview ? 3 : 2}>Нет курсов для {values.missing.join(", ")}</td>
      : <>
        <td>{money(values.income)}</td>
        <td>{money(values.expense)}</td>
        {preview && <td>{money(values.afterExpense)}</td>}
      </>}
  </tr>;
  return <div className="guide-table bank-modes" data-testid="bank-modes">
    <table className="table">
      <caption>Как в банке · те же счета и даты</caption>
      <thead><tr><th>Режим</th><th>Доходы</th><th>Траты сейчас</th>{preview && <th>После вычета</th>}</tr></thead>
      <tbody>{row("С переводами", data.withTransfers)}{row("Без переводов", data.withoutTransfers)}</tbody>
    </table>
  </div>;
}

export function BankRefunds({ data, without, accounts, currencies, chosen, update, inspect, busy, pending, confirm, money }: {
  data: BankPreview;
  without: boolean;
  accounts: Account[];
  currencies: Currency[];
  chosen: string[];
  update: (ids: string[]) => void;
  inspect: (ids: string[], key: string) => void;
  busy: boolean;
  pending: boolean;
  confirm: () => void;
  money: Money;
}) {
  const blocked = data.withTransfers.missing.length > 0 || data.withoutTransfers.missing.length > 0;
  const account = (id: string) => accounts.find(a => a.id === id)?.name ?? "Счёт";
  const native = (value: number, code: string) => {
    const cur = currencies.find(c => c.code === code);
    return cur ? formatMoney(value, cur.symbol, cur.minorUnits, false) : "—";
  };
  return <fieldset className="bank-refunds" data-testid="bank-refunds" disabled={busy}>
    <legend>Неучтённые возвраты · {data.refunds.length}</legend>
    <p>Проверьте каждую связь по чеку и зачислению. Совпадение итогов не подтверждает связь.</p>
    <p className="hint">В «Как в банке» вычет относится к дате покупки. В журнале и на счёте деньги поступают в день зачисления.</p>
    {data.refunds.map(row => {
      const checked = chosen.includes(row.id);
      const key = "refund-" + row.id;
      const price = (value: number) => native(value, row.purchaseCurrency);
      return <article className="bank-refund" data-testid="bank-refund" key={row.id + "/" + row.accountId}>
        <div className="guide-grid">
          <div>
            <TxnOperationLink id={row.purchaseId}>Покупка · {formatDate(row.purchaseDate)}</TxnOperationLink>
            <strong>{price(row.purchase)}</strong>
            <span>{row.purchasePayee || "Покупка"} · {account(row.purchaseAccountId)}</span>
          </div>
          <div>
            <TxnOperationLink id={row.id}>Зачисление · {formatDate(row.date)}</TxnOperationLink>
            <strong>{native(row.amount, row.currency)}</strong>
            <span>{row.payee || "Возврат"} · {account(row.accountId)}</span>
          </div>
        </div>
        <p>{row.reason}. В выписке «Учёт в аналитике» — {row.bankFlag === null ? "нет отметки" : row.bankFlag ? "да" : "нет"}.</p>
        <button type="button" className="link" data-bank-source={key} disabled={busy}
          onClick={() => inspect(row.ids, key)}>Показать вместе в журнале</button>
        {row.blocked ? <p className="warn">{row.blocked}</p> :
          <label className="check"><input type="checkbox" checked={checked} disabled={busy || blocked}
            aria-label={`Учесть возврат ${native(row.amount, row.currency)} от ${formatDate(row.date)} · ${row.purchasePayee}`}
            onChange={() => update(checked ? chosen.filter(id => id !== row.id) : [...chosen, row.id])} />
            Учесть возврат к этой покупке
          </label>}
        {checked && !pending && <p className="hint">
          Траты по чеку со всеми выбранными возвратами · {price(row.remaining)} → {price(row.after)}
        </p>}
      </article>;
    })}
    {chosen.length > 0 && <div className="guide-highlight" data-testid="bank-refund-preview">
      <strong>Предпросмотр · выбрано {chosen.length}</strong>
      {!pending && !blocked && <>
        <BankModes data={data} money={money} preview />
        <p>Разница с тратами банка после вычета</p>
        <p>{modeTitle(without)} · {money(data.afterGap)}</p>
        {data.otherAfterGap != null && <p>{modeTitle(!without)} · {money(data.otherAfterGap)}</p>}
      </>}
      <p className="hint">Личная отметка действует и в обычной аналитике. Остатки и строки выписки сохранятся. Изменение можно отменить через Ctrl+Z.</p>
      <div className="guide-tabs">
        <button className="btn" type="button" data-testid="bank-refund-cancel" disabled={busy} onClick={() => update([])}>Отмена</button>
        <button className="btn primary" type="button" data-testid="bank-refund-confirm"
          disabled={busy || pending || blocked} onClick={confirm}>Подтвердить вычет</button>
      </div>
    </div>}
  </fieldset>;
}
