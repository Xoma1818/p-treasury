import type { BankCard, BankMatch } from "../lib/guidance";
import { parseAmount } from "../lib/money";
import { AmountInput, Field } from "./Fields";

export type Draft = { cost: string; received: string; whole: boolean };
export const blankCard: Draft = { cost: "", received: "", whole: true };
export const modeTitle = (without: boolean) => without ? "Без переводов" : "С переводами";

export function readCard(draft: Draft, units: number): BankCard | string | null {
  if (!draft.cost.trim() && !draft.received.trim()) return null;
  const expense = parseAmount(draft.cost, units);
  const income = parseAmount(draft.received, units);
  if (income == null || expense == null || income < 0 || expense < 0)
    return "Введите обе суммы, включая нулевые.";
  if (draft.whole && [income, expense].some(value => value % 10 ** units !== 0))
    return "Снимите отметку «Без дробной части» для сравнения с копейками.";
  return { expense, income, whole: draft.whole };
}

export function BankCardFields({ without, draft, change, concealed, units, code }: {
  without: boolean; draft: Draft; change: (value: Draft) => void; concealed: boolean; units?: number; code?: string;
}) {
  const prefix = without ? "controlNo" : "control";
  return <fieldset className="guide-card bank-card-inputs" data-testid={prefix + "Card"}>
    <legend>{modeTitle(without)}</legend>
    <Field label={"Траты, " + (code ?? "")}>{id => <AmountInput id={id} name={prefix + "Expense"}
      value={draft.cost} minorUnits={units} concealed={concealed} onChange={cost => change({ ...draft, cost })}/>}</Field>
    <Field label={"Доходы, " + (code ?? "")}>{id => <AmountInput id={id} name={prefix + "Income"}
      value={draft.received} minorUnits={units} concealed={concealed} onChange={received => change({ ...draft, received })}/>}</Field>
    <label className="check"><input type="checkbox" name={prefix + "Whole"} checked={draft.whole}
      onChange={e => change({ ...draft, whole: e.target.checked })}/>Без дробной части</label>
  </fieldset>;
}

export function BankCardResult({ card, result, without, money, inspect, busy }: {
  card?: BankCard; result?: BankMatch | null; without: boolean; money: (n: number) => string;
  inspect: (ids: string[], source: string, without: boolean) => void; busy: boolean;
}) {
  const key = without ? "without" : "with";
  const title = modeTitle(without);
  if (!card || !result) return <p className="hint" data-testid={"card-" + key}>{title} · Нет данных банка</p>;
  const gap = result.expenseGap !== 0 || result.incomeGap !== 0;
  return <section className="bank-card-result" data-testid={"card-" + key}>
    <h4>{title}</h4>
    {!result.sourceRows ? <p className="warn">За этот период нет строк банковской выписки.</p>
      : result.missing.length ? <p className="warn">Сверка неполная. Нет курсов для {result.missing.join(", ")}.</p> : <>
        {result.unknown > 0 && <p className="warn">Сверка неполная. Без отметки «Учёт в аналитике» · {result.unknown}.</p>}
        {!gap && !result.unknown ? <p className="ok-text">{card.whole
          ? "Оба итога совпали без дробной части." : "Оба итога совпали точно."}</p> : null}
        {gap && <p className="warn">Есть расхождение. Проверьте даты, счета и отметки в выписке.</p>}
        <div className="guide-table">
          <table className="table"><thead><tr><th>Итог</th><th>Банк</th><th>Kazna</th><th>Kazna минус банк</th></tr></thead>
            <tbody><tr><th>Траты</th><td>{money(card.expense)}</td><td>{money(result.expense)}</td><td>{money(result.expenseGap)}</td></tr>
              <tr><th>Доходы</th><td>{money(card.income)}</td><td>{money(result.income)}</td><td>{money(result.incomeGap)}</td></tr></tbody>
          </table>
        </div>
        {result.hints.map((h,i) => <div className="guide-highlight" key={i}>
          <strong>{h.label}{h.matches ? " — обе суммы совпадут" : ""}</strong>
          <p>Траты {money(h.expense)} · доходы {money(h.income)}</p>
          <button type="button" className="link" data-bank-source={key + "-hint-" + i} disabled={busy}
            onClick={() => inspect(h.ids, key + "-hint-" + i, without)}>Посмотреть операции ({h.ids.length})</button>
        </div>)}
      </>}
  </section>;
}
