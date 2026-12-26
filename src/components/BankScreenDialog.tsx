import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../lib/api";
import type { BankOrigin } from "../lib/bankPreview";
import { formatDate } from "../lib/dates";
import type { BankScreen } from "../lib/guidance";
import { formatMoney } from "../lib/money";
import { useAccounts, useCurrencies, useSettings } from "../lib/queries";
import { useUi, type TxnJump } from "../lib/store";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { BankModes, BankRefunds } from "./BankRefunds";
import { Field } from "./Fields";
import { BankCardFields, BankCardResult, blankCard, modeTitle, readCard, type Draft } from "./BankCardCheck";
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
  const [cards, setCards] = useState<Draft[]>(() => {
    const pair = { cost: restored?.cost ?? "", received: restored?.received ?? "", whole: initial?.whole ?? true };
    const other = { cost: restored?.otherCost ?? "", received: restored?.otherReceived ?? "", whole: initial?.other?.whole ?? true };
    return initial?.withoutTransfers ? [other, pair] : [pair, other];
  });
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
  const rescope = () => { reset(); setCards([blankCard, blankCard]); };
  const money = (value: number) => currency ? formatMoney(value, currency.symbol, currency.minorUnits, false) : "—";
  const inspect = (paymentIds: string[], source: string, inspectWithoutTransfers?: boolean) => {
    if (!submitted || generation === null || currentBudgetGeneration() !== generation || save.busy) return;
    const scrollTop = content.current?.closest('[role="dialog"]')?.scrollTop ?? 0;
    const main = cards[Number(submitted.withoutTransfers)];
    const other = cards[Number(!submitted.withoutTransfers)];
    onClose();
    show({ input: submitted, generation, section: journal ? "transactions" : "home", journal,
      selected: chosen, source, scrollTop, cost: main.cost, received: main.received, inspectWithoutTransfers,
      otherCost: other.cost, otherReceived: other.received }, paymentIds);
  };
  const check = () => {
    reset();
    if (!currency || selected.length === 0 || (start && end && start > end)) return fail("Выберите счета и проверьте даты.");
    const [withCard, withoutCard] = cards.map(c => readCard(c, currency.minorUnits));
    if (typeof withCard === "string") return fail("С переводами. " + withCard);
    if (typeof withoutCard === "string") return fail("Без переводов. " + withoutCard);
    const primaryWithout = withoutCard != null && (withoutTransfers || withCard == null);
    const main = primaryWithout ? withoutCard : withCard;
    if (!main) return fail("Введите обе суммы хотя бы для одного режима.");
    retry(n => n + 1);
    submit({ accounts: selected, currency: currency.code, from: start || "0001-01-01", to: end || "9999-12-31",
      withoutTransfers: primaryWithout, ...main, other: (primaryWithout ? withCard : withoutCard) ?? undefined });
  };
  return <Modal title="Сравнить с банком" wide onClose={onClose} dismissDisabled={save.busy}>
    <div className="guidance" data-testid="bank-screen" ref={content}>
      <p className="hint">Откройте те же даты и счета в банке. Введите суммы с карточек «Траты» и «Доходы» в основной валюте.
        Можно заполнить один режим или оба. При смене дат или счетов суммы сбросятся. Предпросмотр ничего не меняет.</p>
      <FormAmountsToggle privacy={privacy}/>
      {accounts.isError || currencies.isError ? <p role="alert">Не удалось загрузить счета или валюту.</p> :
      <fieldset className="bank-control guidance" disabled={save.busy}>
        <div className="guide-grid">
          <Field label="С даты">{id => <input id={id} type="date" name="controlFrom" value={start} onChange={e => { rescope(); setStart(e.target.value); }}/>}</Field>
          <Field label="По дату">{id => <input id={id} type="date" name="controlTo" value={end} onChange={e => { rescope(); setEnd(e.target.value); }}/>}</Field>
        </div>
        {(!start || !end) && <p className="hint">Пустая дата не ограничивает период. Оставьте обе даты пустыми для сверки за всё время.</p>}
        <fieldset className="guide-card"><legend>Счета · {selected.length}</legend>
          <div className="guide-tabs">
            {selectable.map(a => <button key={a.id} className="btn small" type="button" aria-pressed={selected.includes(a.id)}
              onClick={() => { rescope(); select(selected.includes(a.id) ? selected.filter(id => id !== a.id) : [...selected, a.id]); }}>{a.name} · {a.currencyCode}{a.archived && " · архив"}</button>)}
            <button type="button" className="link" onClick={() => {rescope(); select(null);}}>Все</button>
            <button type="button" className="link" onClick={() => {rescope(); select([]);}}>Снять выбор</button>
          </div>
        </fieldset>
        <div className="guide-grid">
          {cards.map((draft, i) => <BankCardFields key={i} without={!!i} draft={draft} code={base}
            units={currency?.minorUnits} concealed={privacy.concealed}
            change={next => { reset(); setCards(cards.map((c, j) => i === j ? next : c)); }}/>)}
        </div>
        {cards.some(c => c.whole) && <p className="hint">«Без дробной части» отбрасывает копейки только в итоге. Например, 125,90 и 125 совпадут. Ноль нужно ввести явно.</p>}
        <button type="button" className="btn primary" data-testid="bank-screen-check" onClick={check} disabled={privacy.concealed || !currency || comparison.isFetching}>Сверить итоги</button>
      </fieldset>}
      {error && <p role="alert">{error}</p>}
      {submitted && comparison.isError && !privacy.concealed && <p role="alert">
        Не удалось проверить итоги. {chosen.length ? "Возвраты могли измениться. Нажмите «Сверить итоги» для нового выбора." : "Проверьте даты, счета и основную валюту."}
      </p>}
      {pending && <p role="status">Сравниваем операции…</p>}
      {saved > 0 && !privacy.concealed && <p role="status" className="ok-text">Учтено возвратов · {saved}. Остатки не изменились.</p>}
      {result && preview && submitted && <section className="guide-card" data-testid="bank-screen-result">
        <h3>{start || end ? (start ? formatDate(start) : "С начала") + " — " + (end ? formatDate(end) : "до конца") : "За всё время"}</h3>
        {result.sourceRows > 0 && <BankModes data={preview} money={money} preview={false} />}
        {[false, true].map(without => <BankCardResult key={modeTitle(without)} without={without}
          card={without === submitted.withoutTransfers ? submitted : submitted.other}
          result={without === submitted.withoutTransfers ? result : preview.other}
          money={money} inspect={inspect} busy={save.busy}/>)}
        {result.sourceRows > 0 && preview.refunds.length > 0 &&
          <BankRefunds data={preview} without={submitted.withoutTransfers} accounts={selectable} currencies={currencies.data ?? []}
            money={money} chosen={chosen} update={update} inspect={inspect} busy={save.busy} pending={pending}
            confirm={() => save.run(submitted, chosen, preview.revision)} />}
      </section>}
      {save.busy && <p role="status">Сохраняем отметки…</p>}
      {save.error && !privacy.concealed && <p role="alert">{save.error}</p>}
    </div>
  </Modal>;
}
