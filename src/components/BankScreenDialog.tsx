import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../lib/api";
import type { BankOrigin } from "../lib/bankPreview";
import { formatDate } from "../lib/dates";
import type { BankScreen } from "../lib/guidance";
import { parseAmount, formatMoney } from "../lib/money";
import { useAccounts, useCurrencies, useSettings } from "../lib/queries";
import { useUi, type TxnJump } from "../lib/store";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { BankModes, BankRefunds } from "./BankRefunds";
import { AmountInput, Field } from "./Fields";
import { FormAmountsToggle, useFormAmounts } from "./FormAmounts";
import { Modal } from "./Modal";
import "./guidance.css";

type Props = {
  scope: { accountId?: string | null; from?: string | null; to?: string | null };
  withoutTransfers: boolean;
  journal?: TxnJump;
  restored?: BankOrigin | null;
  onClose: () => void;
};

export function BankScreenDialog({ scope, withoutTransfers, journal, restored, onClose }: Props) {
  const [generation] = useState(currentBudgetGeneration);
  const base = useSettings().data?.base_currency;
  const currencies = useCurrencies();
  const currency = currencies.data?.find(c => c.code === base);
  const accounts = useAccounts(true);
  const selectable = accounts.data ?? [];
  const initial = restored?.input;
  const [ids, select] = useState<string[] | null>(initial?.accounts ?? (scope.accountId ? [scope.accountId] : null));
  const selected = ids ?? selectable.map(a => a.id);
  const [start, setStart] = useState(initial?.from === "0001-01-01" ? "" : initial?.from ?? scope.from ?? "");
  const [end, setEnd] = useState(initial?.to === "9999-12-31" ? "" : initial?.to ?? scope.to ?? "");
  const [transfers, exclude] = useState(initial?.withoutTransfers ?? withoutTransfers);
  const [whole, round] = useState(initial?.whole ?? true);
  const [cost, setCost] = useState(restored?.cost ?? "");
  const [received, setReceived] = useState(restored?.received ?? "");
  const [submitted, submit] = useState<BankScreen | null>(initial ?? null);
  const [chosen, choose] = useState<string[]>(restored?.selected ?? []);
  const [saved, savedCount] = useState(0);
  const [attempt, retry] = useState(0);
  const [error, fail] = useState("");
  const privacy = useFormAmounts("bank-screen");
  const show = useUi(s => s.openBankOperations);
  const content = useRef<HTMLDivElement>(null);
  const focus = useRef(restored);
  const save = useAction(
    (input: BankScreen, selectedIds: string[], revision: string) =>
      withBudgetWrite(generation, () => api.confirmBankRefunds(input, selectedIds, revision)),
    () => { savedCount(chosen.length); choose([]); retry(n => n + 1); },
    { singleSubmit: true, networkMode: "always" },
  );
  const comparison = useQuery({
    queryKey: ["bankScreen", generation, submitted, attempt, chosen],
    enabled: !!submitted && !privacy.concealed && !save.busy,
    queryFn: () => api.previewBankRefunds(submitted!, chosen),
    placeholderData: (data, old) => old?.queryKey[1] === generation && old?.queryKey[2] === submitted
      && old?.queryKey[3] === attempt ? data : undefined,
    gcTime: 0, retry: false, networkMode: "always",
  });
  const preview = submitted && currency?.code === submitted.currency && !privacy.concealed && !comparison.isError ? comparison.data : null;
  const result = preview?.result;
  const pending = comparison.isFetching || comparison.isPlaceholderData;
  useEffect(() => {
    if (!focus.current || pending || !content.current || (!result && !comparison.isError)) return;
    const origin = focus.current;
    focus.current = null;
    const modal = content.current.closest<HTMLElement>('[role="dialog"]');
    if (modal) modal.scrollTop = origin.scrollTop;
    const links = content.current.querySelectorAll<HTMLButtonElement>("[data-bank-source]");
    const target = Array.from(links).find(button => button.dataset.bankSource === origin.source)
      ?? content.current.querySelector<HTMLButtonElement>('[data-testid="bank-screen-check"]');
    target?.focus({ preventScroll: true });
    target?.scrollIntoView({ block: "nearest" });
  }, [result, pending, comparison.isError]);
  const update = (values: string[]) => { save.setError(null); savedCount(0); choose(values); };
  const reset = () => { submit(null); fail(""); update([]); };
  const money = (value: number) => currency ? formatMoney(value, currency.symbol, currency.minorUnits, false) : "—";
  const inspect = (paymentIds: string[], source: string) => {
    if (!submitted || generation === null || currentBudgetGeneration() !== generation || save.busy) return;
    const scrollTop = content.current?.closest('[role="dialog"]')?.scrollTop ?? 0;
    onClose();
    show({ input: submitted, generation, section: journal ? "transactions" : "home", journal,
      selected: chosen, source, scrollTop, cost, received }, paymentIds);
  };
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
  return <Modal title="Сравнить с банком" wide onClose={onClose} dismissDisabled={save.busy}>
    <div className="guidance" data-testid="bank-screen" ref={content}>
      <p className="hint">Откройте те же даты и счета в банке. Введите суммы с карточек «Траты» и «Доходы» в основной валюте.
        Режим «Как в банке» использует ваши настройки переводов. Суммы банка относятся только к выбранному режиму. Предпросмотр ничего не меняет.</p>
      <FormAmountsToggle privacy={privacy}/>
      {accounts.isError || currencies.isError ? <p role="alert">Не удалось загрузить счета или валюту.</p> :
      <fieldset className="bank-control guidance" disabled={save.busy}>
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
      </fieldset>}
      {error && <p role="alert">{error}</p>}
      {submitted && comparison.isError && !privacy.concealed && <p role="alert">
        Не удалось проверить итоги. {chosen.length ? "Возвраты могли измениться. Нажмите «Сверить итоги» для нового выбора." : "Проверьте даты, счета и основную валюту."}
      </p>}
      {pending && <p role="status">Сравниваем операции…</p>}
      {saved > 0 && !privacy.concealed && <p role="status" className="ok-text">Учтено возвратов · {saved}. Остатки не изменились.</p>}
      {result && preview && submitted && <section className="guide-card" data-testid="bank-screen-result">
        <h3>{start || end ? (start ? formatDate(start) : "С начала") + " — " + (end ? formatDate(end) : "до конца") : "За всё время"} · {transfers ? "без переводов" : "с переводами"}</h3>
        {result.sourceRows > 0 && <BankModes data={preview} money={money} preview={false} />}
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
              <button type="button" className="link" data-bank-source={"hint-" + i} disabled={save.busy}
                onClick={() => inspect(h.ids, "hint-" + i)}>Посмотреть операции ({h.ids.length})</button>
            </div>)}
          </>}
        </>}
        {result.sourceRows > 0 && preview.refunds.length > 0 &&
          <BankRefunds data={preview} accounts={selectable} currencies={currencies.data ?? []}
            money={money} chosen={chosen} update={update} inspect={inspect} busy={save.busy} pending={pending}
            confirm={() => save.run(submitted, chosen, preview.revision)} />}
      </section>}
      {save.busy && <p role="status">Сохраняем отметки…</p>}
      {save.error && !privacy.concealed && <p role="alert">{save.error}</p>}
    </div>
  </Modal>;
}
