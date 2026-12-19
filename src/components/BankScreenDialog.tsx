import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../lib/api";
import { formatDate } from "../lib/dates";
import type { BankScreen } from "../lib/guidance";
import { parseAmount, formatMoney } from "../lib/money";
import { useAccounts, useCurrencies, useSettings } from "../lib/queries";
import { useUi } from "../lib/store";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { AmountInput, Field } from "./Fields";
import { FormAmountsToggle, useFormAmounts } from "./FormAmounts";
import { Modal } from "./Modal";
import "./guidance.css";

type Props = {
  scope: { accountId?: string | null; from?: string | null; to?: string | null };
  withoutTransfers: boolean;
  onClose: () => void;
};

export function BankScreenDialog({ scope, withoutTransfers, onClose }: Props) {
  const [generation] = useState(currentBudgetGeneration);
  const base = useSettings().data?.base_currency;
  const currencies = useCurrencies();
  const currency = currencies.data?.find(c => c.code === base);
  const accounts = useAccounts(true);
  const selectable = accounts.data ?? [];
  const [ids, select] = useState<string[] | null>(scope.accountId ? [scope.accountId] : null);
  const selected = ids ?? selectable.map(a => a.id);
  const [start, setStart] = useState(scope.from ?? "");
  const [end, setEnd] = useState(scope.to ?? "");
  const [transfers, exclude] = useState(withoutTransfers);
  const [whole, round] = useState(true);
  const [cost, setCost] = useState("");
  const [received, setReceived] = useState("");
  const [submitted, submit] = useState<BankScreen | null>(null);
  const [attempt, retry] = useState(0);
  const [error, fail] = useState("");
  const privacy = useFormAmounts("bank-screen");
  const show = useUi(s => s.showTransactions);
  const comparison = useQuery({ queryKey: ["bankScreen", generation, submitted, attempt], enabled: !!submitted && !privacy.concealed,
    queryFn: () => api.compareBankScreen(submitted!), gcTime: 0, retry: false });
  const result = submitted && currency?.code === submitted.currency && !privacy.concealed && !comparison.isError ? comparison.data : null;
  const reset = () => { submit(null); fail(""); };
  const money = (value: number) => currency ? formatMoney(value, currency.symbol, currency.minorUnits, whole) : "—";
  const check = () => {
    reset();
    if (!currency || selected.length === 0 || (start && end && start > end)) return fail("Выберите счета и проверьте даты.");
    const expense = parseAmount(cost, currency.minorUnits);
    const income = parseAmount(received, currency.minorUnits);
    if (income == null || expense == null || income < 0 || expense < 0) return fail("Введите обе суммы, включая нулевые.");
    if (whole && [income, expense].some(value => value % 10 ** currency.minorUnits !== 0)) return fail("Снимите отметку «Без дробной части» для сравнения с копейками.");
    retry(n => n + 1);
    submit({ accounts: selected, currency: currency.code, from: start || "0001-01-01", to: end || "9999-12-31",
      withoutTransfers: transfers, whole, expense, income });
  };
  return <Modal title="Сравнить с банком" wide onClose={onClose}>
    <div className="guidance" data-testid="bank-screen">
      <p className="hint">Откройте те же даты и счета в банке. Введите суммы с карточек «Траты» и «Доходы» в основной валюте.
        Режим «Как в банке» использует ваши настройки переводов. Сверка ничего не меняет.</p>
      <FormAmountsToggle privacy={privacy}/>
      {accounts.isError || currencies.isError ? <p role="alert">Не удалось загрузить счета или валюту.</p> : <>
        <div className="guide-grid">
          <Field label="С даты">{id => <input id={id} type="date" name="controlFrom" value={start} onChange={e => { reset(); setStart(e.target.value); }}/>}</Field>
          <Field label="По дату">{id => <input id={id} type="date" name="controlTo" value={end} onChange={e => { reset(); setEnd(e.target.value); }}/>}</Field>
        </div>
        {(!start || !end) && <p className="hint">Пустая дата не ограничивает период. Оставьте обе даты пустыми для сверки за всё время.</p>}
        <fieldset className="guide-card"><legend>Счета · {selected.length}</legend>
          <div className="guide-tabs">
            {selectable.map(a => <button key={a.id} className="btn small" type="button" aria-pressed={selected.includes(a.id)}
              onClick={() => { reset(); select(selected.includes(a.id) ? selected.filter(id => id !== a.id) : [...selected, a.id]); }}>{a.name} · {a.currencyCode}{a.archived && " · архив"}</button>)}
            <button type="button" className="link" onClick={() => {reset(); select(null);}}>Все</button>
            <button type="button" className="link" onClick={() => {reset(); select([]);}}>Снять выбор</button>
          </div>
        </fieldset>
        <div className="guide-tabs">
          <label className="check"><input type="checkbox" checked={transfers} onChange={e => {reset(); exclude(e.target.checked);}}/>Без переводов</label>
          <label className="check"><input type="checkbox" checked={whole} onChange={e => {reset(); round(e.target.checked);}}/>Без дробной части</label>
        </div>
        <div className="guide-grid">
          <Field label={"Траты, " + (base ?? "")}>{id => <AmountInput id={id} name="controlExpense" value={cost} minorUnits={currency?.minorUnits}
            concealed={privacy.concealed} onChange={v => {reset(); setCost(v);}}/>}</Field>
          <Field label={"Доходы, " + (base ?? "")}>{id => <AmountInput id={id} name="controlIncome" value={received} minorUnits={currency?.minorUnits}
            concealed={privacy.concealed} onChange={v => {reset(); setReceived(v);}}/>}</Field>
        </div>
        {whole && <p className="hint">Как на карточке банка. Для сравнения отбрасываем дробную часть итогов. Например, 125,90 и 125 совпадут. Суммы операций сохраняются точно.</p>}
        <button type="button" className="btn primary" data-testid="bank-screen-check" onClick={check} disabled={privacy.concealed || !currency || comparison.isFetching}>Сверить итоги</button>
      </>}
      {error && <p role="alert">{error}</p>}
      {submitted && comparison.isError && <p role="alert">Не удалось проверить итоги. Проверьте даты, счета и основную валюту.</p>}
      {comparison.isFetching && <p role="status">Сравниваем операции…</p>}
      {result && submitted && !comparison.isFetching && <section className="guide-card" role="status" data-testid="bank-screen-result">
        <h3>{start || end ? (start ? formatDate(start) : "С начала") + " — " + (end ? formatDate(end) : "до конца") : "За всё время"} · {transfers ? "без переводов" : "с переводами"}</h3>
        {!result.sourceRows ? <p className="warn">За этот период нет строк банковской выписки.</p>
          : result.missing.length ? <p className="warn">Сверка неполная. Нет курсов для {result.missing.join(", ")}.</p> : <>
          <div className="guide-table">
            <table className="table"><thead><tr><th>Итог</th><th>Банк</th><th>Kazna</th><th>Kazna минус банк</th></tr></thead>
              <tbody><tr><th>Траты</th><td>{money(submitted.expense)}</td><td>{money(result.expense)}</td><td>{money(result.expenseGap)}</td></tr>
                <tr><th>Доходы</th><td>{money(submitted.income)}</td><td>{money(result.income)}</td><td>{money(result.incomeGap)}</td></tr></tbody>
            </table>
          </div>
          {result.unknown > 0 && <p className="warn">Не у всех строк есть отметка «Учёт в аналитике». Без отметки · {result.unknown}. Сверка неполная.</p>}
          {!result.expenseGap && !result.incomeGap ? result.unknown ? null : <p className="ok-text">{whole ? "Оба итога совпали без дробной части." : "Оба итога совпали точно."}</p> : <>
            <p className="hint">Проверьте период, состав счетов, отметки банка и пропуски при загрузке. Совпадение сумм само по себе не доказывает причину.</p>
            {result.hints.map((h,i) => <div className="guide-highlight" key={i}>
              <strong>{h.label}{h.matches ? " — обе суммы совпадут" : ""}</strong>
              <p>Траты {money(h.expense)} · доходы {money(h.income)}</p>
              <button className="link" onClick={() => {
                if (currentBudgetGeneration() !== generation) return;
                onClose(); show({ paymentIds: h.ids });
              }}>Посмотреть операции ({h.ids.length})</button>
            </div>)}
          </>}
        </>}
      </section>}
    </div>
  </Modal>;
}
