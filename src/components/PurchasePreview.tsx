import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Calculator, SlidersHorizontal } from "lucide-react";
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { api, type Currency } from "../lib/api";
import { firstRisk, incompleteForecast } from "../lib/accountForecast";
import { FreeChange } from "./FreeChange";
import { addDays, formatDate } from "../lib/dates";
import { useFine } from "../lib/fine";
import { formatMoney, parseAmount } from "../lib/money";
import { freeBalanceQuery, freePeriod, samePurchasePlan, type PurchasePreview, type PurchaseOptions } from "../lib/purchase";
import { useCategories, useCurrencies, useSettings } from "../lib/queries";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { AmountInput, Field } from "./Fields";
import { AccountForecastControl } from "./AccountForecast";
import { CardComparison } from "./CardComparison";
import { DailyImpact } from "./DailyImpact";
import { FormAmountsToggle, useFormAmounts } from "./FormAmounts";
import { DailyPlan } from "./DailyPlan";
import { ErrorText, Modal } from "./Modal";
import { BaseMoney } from "./Money";
import { PendingStatus } from "./PendingStatus";
import { PurchaseBasket, useBasket } from "./PurchaseBasket";
import "./PurchasePreview.css";

export { DailyPlan };

function salaryCategories(raw: string | undefined): string[] {
  try {
    const parsed: unknown = JSON.parse(raw ?? "[]");
    return Array.isArray(parsed) && parsed.every(id => typeof id === "string") ? parsed : [];
  } catch {
    return [];
  }
}

export function SalaryControl() {
  const settings = useSettings();
  const [open, setOpen] = useState(false);
  const selected = salaryCategories(settings.data?.salary_categories);
  return <>
    <button type="button" className="salary-control" aria-haspopup="dialog" data-testid="salary-settings"
      disabled={!settings.data} onClick={() => setOpen(true)}>
      <SlidersHorizontal aria-hidden="true" size={15} />
      {selected.length ? "Категории зарплаты" : "Настроить зарплату"}
    </button>
    {open && createPortal(<SalaryDialog initial={selected} onClose={() => setOpen(false)} />, document.body)}
  </>;
}

function SalaryDialog({ initial, onClose }: { initial: string[]; onClose: () => void }) {
  const [generation] = useState(currentBudgetGeneration);
  const [draft, setDraft] = useState(initial);
  const categories = useCategories(true);
  const income = categories.data?.filter(c => c.kind === "income") ?? [];
  const active = categories.data ? draft.filter(id => income.some(c => c.id === id)) : draft;
  const stale = active.length !== draft.length;
  const save = useAction(
    () => withBudgetWrite(generation, () => api.setSetting("salary_categories", JSON.stringify(draft))),
    onClose, { singleSubmit: true, networkMode: "always" },
  );
  return <Modal title="Что считать зарплатой" onClose={onClose} dismissDisabled={save.busy}>
    <p>Выбор действует для периода «От зарплаты», свободного остатка, проверки покупки и отчёта «Привычки».</p>
    <p className="hint">Без отметок Kazna ищет зарплату и аванс по названию дохода или категории.
      Если отметить категории, учитываются только они и их подкатегории.</p>
    <div className="salary-mode">
      <strong>{active.length ? "По выбранным категориям" : "Автоматически"}</strong>
      {!!draft.length && <button type="button" className="link" disabled={save.busy}
        onClick={() => setDraft([])}>Вернуть автовыбор</button>}
    </div>
    {stale && <p className="hint warn">Недоступные категории пропускаем. Верните автовыбор или выберите категории заново.</p>}
    {categories.isPending && <PendingStatus busy>Загружаем категории…</PendingStatus>}
    {categories.isError && <ErrorText error={String(categories.error)} />}
    {categories.data && !income.length && <p className="hint">В бюджете ещё нет категорий дохода.</p>}
    <div className="salary-list" role="group" aria-label="Категории дохода">
      {income.map(c => {
        const parent = c.parentId && income.find(p => p.id === c.parentId);
        const inherited = !!c.parentId && draft.includes(c.parentId);
        return <label key={c.id}>
          <input type="checkbox" checked={inherited || draft.includes(c.id)} disabled={inherited || save.busy}
            onChange={event => {
              const next = draft.filter(id => income.some(row => row.id === id && row.parentId !== c.id && id !== c.id));
              setDraft(event.target.checked ? [...next, c.id] : next);
            }} />
          <span>{parent && parent.name + " / "}{c.name}{c.archived && " (в архиве)"}</span>
        </label>;
      })}
    </div>
    <ErrorText error={save.error} />
    <div className="actions">
      <button type="button" className="btn" disabled={save.busy} onClick={onClose}>Отмена</button>
      <button type="button" className="btn primary" data-testid="salary-apply" aria-busy={save.busy}
        disabled={save.busy || !categories.data || stale || JSON.stringify(initial) === JSON.stringify(draft)}
        onClick={() => save.run()}>Применить</button>
    </div>
  </Modal>;
}

export function FreeBalance({ date, onExplain, onPurchase, editing }: {
  editing?: boolean;
  date: string; onExplain: () => void; onPurchase: () => void;
}) {
  const plan = useQuery(freeBalanceQuery(date));
  const settings = useSettings().data;
  if (plan.isError) return <ErrorText error={String(plan.error)} />;
  if (!plan.data) return <PendingStatus busy>Считаем свободный остаток…</PendingStatus>;
  const { before: free, beforeShortfall, beforeShortfallDate } = plan.data;
  const money = (amount: number, signed = false) => <BaseMoney amount={amount} currencyCode={free.baseCurrency} signed={signed} animate />;
  return (
    <div className="home-free-detail purchase-overview">
      <button type="button" className="home-free-explain" data-testid="home-free" onClick={onExplain} aria-haspopup="dialog">
        <span className="tile-label">Свободно {freePeriod(plan.data)}</span>
        <strong>{money(free.free)}</strong>
        <span className="home-calculation-link">Как посчитано</span>
      </button>
      <FreeChange free={free} busy={plan.isFetching} editing={editing} />
      <dl className="purchase-facts" data-testid="home-free-facts">
        <div><dt>На счетах прогноза</dt><dd>{money(free.liquid)}</dd></div>
        <div><dt>Разовый максимум сегодня</dt><dd>{plan.data.todayAvailable == null ? "Неполный прогноз"
          : <BaseMoney amount={plan.data.todayAvailable} currencyCode={free.baseCurrency} wholeUnits={false} animate />}</dd></div>
        {free.inflowTotal > 0 && <div><dt>Поступления</dt><dd>{money(free.inflowTotal, true)}</dd></div>}
        <div><dt>Обязательства</dt><dd>{money(-free.paymentsTotal)}</dd></div>
        <div><dt>Резерв к концу срока</dt><dd>{money(-free.reservedTotal)}</dd></div>
        <div><dt>В среднем в день</dt><dd>{money(free.perDay)}</dd></div>
      </dl>
      <DailyPlan plan={plan.data} />
      {free.missingRates.length > 0
        ? <p className="hint warn">Неполный расчёт. Нет курса для {free.missingRates.join(", ")}.</p>
        : settings && settings.hide_amounts !== "1" && beforeShortfallDate && (
          <p className="hint warn">{formatDate(beforeShortfallDate)} не хватит <BaseMoney amount={beforeShortfall} currencyCode={free.baseCurrency} wholeUnits={false} />.</p>
        )}
      <div className="purchase-actions">
        <button type="button" className="btn small purchase-open" data-testid="home-purchase" onClick={onPurchase} aria-haspopup="dialog">
          <Calculator size={16} aria-hidden="true" /> Хватит на покупку?
        </button>
        {plan.data.accountForecast && <AccountForecastControl plan={plan.data.accountForecast} refreshing={plan.isFetching} />}
        <SalaryControl />
      </div>
    </div>
  );
}

export function PurchaseDialog({ date, onClose }: { date: string; onClose: () => void }) {
  const plan = useQuery(freeBalanceQuery(date));
  const currencies = useCurrencies();
  const currency = currencies.data?.find(c => c.code === plan.data?.before.baseCurrency);
  const error = plan.error ?? currencies.error;
  return (
    <Modal wide title="Хватит на покупку?" onClose={onClose}>
      {error ? <ErrorText error={String(error)} />
        : !plan.data || currencies.isPending ? <PendingStatus busy>Загружаем данные…</PendingStatus>
        : !currency ? <ErrorText error="Не удалось определить основную валюту." />
        : <PurchaseForm key={[currency.code, plan.data.before.today, plan.data.before.until].join("/")}
            currency={currency} plan={plan.data} refreshing={plan.isFetching} onClose={onClose} />}
    </Modal>
  );
}

function PurchaseForm({ currency, plan, refreshing, onClose }: {
  currency: Currency; plan: PurchasePreview; refreshing: boolean; onClose: () => void;
}) {
  const client = useQueryClient();
  const [text, setText] = useState("");
  const [invalid, setInvalid] = useState(false);
  const [changed, setChanged] = useState(false);
  const privacy = useFormAmounts(currency.code);
  const basket = useBasket(currency.code);
  const [multiple, setMultiple] = useState(false);
  const cards = plan.accountForecast?.accounts.filter(a => a.canPay) ?? [];
  const [selected, setSelected] = useState<string | null>(null);
  const [purchaseDate, setPurchaseDate] = useState(plan.before.today);
  const lastDay = addDays(plan.before.until, -1);
  const validDate = purchaseDate >= plan.before.today && purchaseDate <= lastDay;
  // Первая карта выбрана изначально. Пустая строка — явный выбор общего прогноза.
  const accountId = selected === "" ? null : cards.find(a => a.id === selected)?.id ?? cards[0]?.id ?? null;
  // Запрос только по кнопке. После правки поля старый результат уже не подходит.
  const check = useMutation({
    mutationFn: ({ price, options }: { price: number; options: PurchaseOptions }) =>
      api.previewPurchase(price, currency.code, options),
    onSuccess: result => {
      if (!samePurchasePlan(plan, result)) {
        void client.invalidateQueries({ queryKey: ["previewPurchase"] });
      }
    },
    networkMode: "always",
    gcTime: 0,
    retry: false,
  });
  const stale = check.data !== undefined && !samePurchasePlan(plan, check.data);
  const reset = check.reset;
  useEffect(() => {
    if (!stale) return;
    reset();
    setChanged(true);
  }, [stale, reset]);
  const price = parseAmount(text, currency.minorUnits);
  const previous = !privacy.concealed && !refreshing && !stale && check.data?.amount === price
    ? check.data : undefined;
  const sameCard = check.variables?.options.accountId === accountId;
  const result = sameCard && check.variables?.options.purchaseDate === purchaseDate ? previous : undefined;
  const compare = (options: PurchaseOptions) => {
    if (privacy.concealed || check.isPending || refreshing) return;
    if (price === null || price <= 0) {
      setInvalid(true);
      return;
    }
    const date = options.purchaseDate ?? purchaseDate;
    if (date < plan.before.today || date > lastDay) return;
    setPurchaseDate(date);
    setSelected(options.accountId ?? "");
    setChanged(false);
    check.mutate({ price, options: { ...options, purchaseDate: date } });
  };
  const selectCard = (id: string) => {
    setSelected(id);
    if (result) compare({ accountId: id || null, transfer: null, includeSeries: result.choice?.included ?? [] });
  };
  return (
    <div className="form purchase-form" data-testid="purchase-form">
      <p className="sub">Прогноз {freePeriod(plan)}. Покупка и пробный перевод не попадут в журнал.</p>
      <FormAmountsToggle privacy={privacy} />
      {plan.accountForecast && <div className="sim-actions" role="group" aria-label="Режим проверки">
        <button type="button" className={multiple ? "fc-chip" : "fc-chip active"} aria-pressed={!multiple}
          onClick={() => setMultiple(false)}>Одна покупка</button>
        <button type="button" className={multiple ? "fc-chip active" : "fc-chip"} aria-pressed={multiple}
          data-testid="basket-open" onClick={() => setMultiple(true)}>Корзина{basket.rows.length ? ` · ${basket.rows.length}` : ""}</button>
        {!multiple && accountId && price != null && price > 0 && validDate && !privacy.concealed &&
          <button type="button" className="link" data-testid="basket-include" disabled={refreshing} onClick={() => {
            basket.add(purchaseDate, accountId, text);
            setMultiple(true);
          }}>В корзину</button>}
      </div>}
      {multiple && plan.accountForecast
        ? <PurchaseBasket basket={basket} currency={currency} plan={plan.accountForecast}
            concealed={privacy.concealed} refreshing={refreshing} />
        : <>
      <form className="purchase-inputs" onSubmit={event => {
        event.preventDefault();
        compare({ accountId, transfer: sameCard ? previous?.choice?.transfer ?? null : null, includeSeries: previous?.choice?.included ?? [] });
      }}>
        <Field label={`Цена покупки, ${currency.code}`}>
          {id => <AmountInput id={id} name="purchaseAmount" autoFocus value={text} minorUnits={currency.minorUnits}
            concealed={privacy.concealed} onChange={value => {
              setText(value);
              setInvalid(false);
              setChanged(false);
              if (parseAmount(value, currency.minorUnits) !== check.variables?.price) check.reset();
            }} />}
        </Field>
        {cards.length > 0 ? <Field label="С какой карты">
          {id => <select id={id} name="purchaseCard" data-testid="purchase-card" value={accountId ?? ""}
            disabled={check.isPending || refreshing} onChange={e => selectCard(e.target.value)}>
            {cards.map(a => <option key={a.id} value={a.id}>{a.name}</option>)}
            <option value="">Только общая сумма</option>
          </select>}
        </Field> : <p className="hint">В прогнозе нет открытых дебетовых карт в {currency.code}. Проверим только общую сумму.</p>}
        <Field label="Дата покупки">
          {id => <input id={id} type="date" name="purchaseDate" required min={plan.before.today} max={lastDay}
            value={purchaseDate} disabled={check.isPending || refreshing} onChange={event => {
              const date = event.target.value;
              setPurchaseDate(date);
              setChanged(false);
            }} />}
        </Field>
        <button type="submit" className="btn primary" disabled={privacy.concealed || refreshing || check.isPending || !validDate}
          aria-busy={check.isPending}>Проверить</button>
      </form>
      {!validDate && <p className="hint warn" role="alert">Выберите день с {formatDate(plan.before.today)} по {formatDate(lastDay)}.</p>}
      {validDate && previous && !result && <p className="hint">Условия изменились. Нажмите «Проверить» для пересчёта.</p>}
      <ErrorText error={invalid ? "Введите цену покупки больше нуля." : check.error ? String(check.error) : null} />
      <PendingStatus busy={check.isPending || refreshing}>Проверяем платежи…</PendingStatus>
      <div role="status" aria-atomic="true">
        {!privacy.concealed && changed && <p className="hint" data-testid="purchase-changed">Данные изменились. Проверьте покупку ещё раз.</p>}
        {result && <PurchaseResult preview={result} currency={currency} compare={compare} />}
      </div>
      </>}
      <div className="actions">
        <button type="button" className="btn" onClick={onClose}>Закрыть</button>
      </div>
    </div>
  );
}

/** Родитель убирает весь результат, включая текст ответа, при скрытии сумм. */
export function PurchaseResult({ preview, currency, compare }: {
  preview: PurchasePreview; currency: Currency; compare?: (options: PurchaseOptions) => void;
}) {
  const { before, afterFree, afterPerDay, beforeShortfall, beforeShortfallDate, shortfall, shortfallDate } = preview;
  const label = useFine().code ? currency.code : currency.symbol;
  const money = (value: number) => formatMoney(value, label, currency.minorUnits, false);
  if (before.missingRates.length > 0) {
    return <p className="hint warn" data-testid="purchase-missing">Недостаточно данных. Добавьте курс для {before.missingRates.join(", ")} и повторите проверку.</p>;
  }
  const gap = (date: string | null, value: number) => date ? <>{money(value)} <small>{formatDate(date)}</small></> : "Нет";
  const accounts = preview.accountForecast;
  if (preview.choice && accounts) {
    return <CardComparison choice={preview.choice} accounts={accounts} money={money} compare={compare}
      beforePerDay={before.perDay} />;
  }
  const uncertain = accounts && incompleteForecast(accounts);
  const risk = accounts && firstRisk(accounts.accounts);
  const impact = uncertain ? null : preview.dailyImpact;
  const pending = impact?.pendingGap ?? 0;
  return (
    <div className="purchase-result" data-testid="purchase-result">
      <strong className={shortfallDate || uncertain || risk || pending > 0 ? "warn" : "plus"} data-testid="purchase-verdict">
        {shortfallDate
          ? `${formatDate(shortfallDate)} не хватит ${money(shortfall)}`
          : uncertain || risk
            ? "Общей суммы достаточно. Проверьте счета перед покупкой."
            : pending > 0 ? `До зачисления ожидаемых сегодня денег на платежи может не хватить ${money(pending)}`
            : "На покупку и запланированные платежи хватит"}
      </strong>
      {uncertain && <p className="hint warn">Прогноз по отдельным счетам неполный.</p>}
      {risk && <p className="hint warn">Даже без покупки есть риск по счёту «{risk.account.name}». Откройте «По счетам» на Главной.</p>}
      <p className="hint">Расчёт {freePeriod(preview)} с учётом резервов и ожидаемых поступлений.</p>
      {impact && <DailyImpact impact={impact} money={money} />}
      <table>
        <thead><tr><th scope="col">Показатель</th><th scope="col">До покупки</th><th scope="col">После покупки</th></tr></thead>
        <tbody>
          <tr><th scope="row">Свободно</th><td>{money(before.free)}</td><td>{money(afterFree)}</td></tr>
          <tr><th scope="row">В среднем в день</th><td>{money(before.perDay)}</td><td>{money(afterPerDay)}</td></tr>
          {shortfallDate && <tr><th scope="row">Максимальный дефицит</th>
            <td>{gap(beforeShortfallDate, beforeShortfall)}</td><td>{gap(shortfallDate, shortfall)}</td></tr>}
        </tbody>
      </table>
    </div>
  );
}
