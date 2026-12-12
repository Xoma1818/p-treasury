import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Calculator } from "lucide-react";
import { useEffect, useState } from "react";
import { api, type Currency } from "../lib/api";
import { firstRisk, incompleteForecast } from "../lib/accountForecast";
import { formatDate } from "../lib/dates";
import { useFine } from "../lib/fine";
import { formatMoney, parseAmount } from "../lib/money";
import { freeBalanceQuery, freePeriod, samePurchasePlan, type PurchasePreview } from "../lib/purchase";
import { useCurrencies, useSettings } from "../lib/queries";
import { AmountInput, Field } from "./Fields";
import { AccountForecastControl } from "./AccountForecast";
import { FormAmountsToggle, useFormAmounts } from "./FormAmounts";
import { ErrorText, Modal } from "./Modal";
import { BaseMoney } from "./Money";
import { PendingStatus } from "./PendingStatus";
import "./PurchasePreview.css";

export function FreeBalance({ date, onExplain, onPurchase }: {
  date: string; onExplain: () => void; onPurchase: () => void;
}) {
  const plan = useQuery(freeBalanceQuery(date));
  const settings = useSettings().data;
  if (plan.isError) return <ErrorText error={String(plan.error)} />;
  if (!plan.data) return <PendingStatus busy>Считаем свободный остаток…</PendingStatus>;
  const { before: free, beforeShortfall, beforeShortfallDate } = plan.data;
  const money = (amount: number, signed = false) => <BaseMoney amount={amount} currencyCode={free.baseCurrency} signed={signed} />;
  return (
    <div className="home-free-detail purchase-overview">
      <button type="button" className="home-free-explain" data-testid="home-free" onClick={onExplain} aria-haspopup="dialog">
        <span className="tile-label">Свободно {freePeriod(plan.data)}</span>
        <strong>{money(free.free)}</strong>
        <span className="home-calculation-link">Как посчитано</span>
      </button>
      <dl className="purchase-facts" data-testid="home-free-facts">
        <div><dt>Доступно сейчас</dt><dd>{money(free.liquid)}</dd></div>
        {free.inflowTotal > 0 && <div><dt>Поступления</dt><dd>{money(free.inflowTotal, true)}</dd></div>}
        <div><dt>Обязательства</dt><dd>{money(-free.paymentsTotal)}</dd></div>
        <div><dt>Резерв к концу срока</dt><dd>{money(-free.reservedTotal)}</dd></div>
        <div><dt>В среднем в день</dt><dd>{money(free.perDay)}</dd></div>
      </dl>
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
    <Modal title="Хватит на покупку?" onClose={onClose}>
      {error ? <ErrorText error={String(error)} />
        : !plan.data || currencies.isPending ? <PendingStatus busy>Загружаем данные…</PendingStatus>
        : !currency ? <ErrorText error="Не удалось определить основную валюту." />
        : <PurchaseForm key={currency.code} currency={currency} plan={plan.data} refreshing={plan.isFetching} onClose={onClose} />}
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
  // Запрос только по кнопке. После правки поля старый результат уже не подходит.
  const check = useMutation({
    mutationFn: (price: number) => api.previewPurchase(price, currency.code),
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
  return (
    <form className="form purchase-form" data-testid="purchase-form" onSubmit={event => {
      event.preventDefault();
      if (privacy.concealed || check.isPending || refreshing) return;
      if (price === null || price <= 0) {
        setInvalid(true);
        return;
      }
      setChanged(false);
      check.mutate(price);
    }}>
      <p className="sub">Проверим, что останется после покупки сегодня. Операция не появится в журнале.</p>
      <FormAmountsToggle privacy={privacy} />
      <Field label={`Цена покупки, ${currency.code}`}>
        {id => <AmountInput id={id} name="purchaseAmount" autoFocus value={text} minorUnits={currency.minorUnits}
          concealed={privacy.concealed} onChange={value => {
            setText(value);
            setInvalid(false);
            setChanged(false);
            if (parseAmount(value, currency.minorUnits) !== check.variables) check.reset();
          }} />}
      </Field>
      <ErrorText error={invalid ? "Введите цену покупки больше нуля." : check.error ? String(check.error) : null} />
      <PendingStatus busy={check.isPending || refreshing}>Проверяем платежи…</PendingStatus>
      <div role="status" aria-atomic="true">
        {!privacy.concealed && changed && <p className="hint" data-testid="purchase-changed">Данные изменились. Проверьте покупку ещё раз.</p>}
        {!privacy.concealed && !refreshing && !stale && check.data && check.data.amount === price &&
          <PurchaseResult preview={check.data} currency={currency} />}
      </div>
      <div className="actions">
        <button type="button" className="btn" onClick={onClose}>Закрыть</button>
        <button type="submit" className="btn primary" disabled={privacy.concealed || refreshing} aria-busy={check.isPending}>Проверить</button>
      </div>
    </form>
  );
}

/** Родитель убирает весь результат, включая текст ответа, при скрытии сумм. */
export function PurchaseResult({ preview, currency }: { preview: PurchasePreview; currency: Currency }) {
  const { before, afterFree, afterPerDay, beforeShortfall, beforeShortfallDate, shortfall, shortfallDate } = preview;
  const label = useFine().code ? currency.code : currency.symbol;
  const money = (value: number) => formatMoney(value, label, currency.minorUnits, false);
  if (before.missingRates.length > 0) {
    return <p className="hint warn" data-testid="purchase-missing">Недостаточно данных. Добавьте курс для {before.missingRates.join(", ")} и повторите проверку.</p>;
  }
  const gap = (date: string | null, value: number) => date ? <>{money(value)} <small>{formatDate(date)}</small></> : "Нет";
  const accounts = preview.accountForecast;
  const uncertain = accounts && incompleteForecast(accounts);
  const risk = accounts && firstRisk(accounts.accounts);
  return (
    <div className="purchase-result" data-testid="purchase-result">
      <strong className={shortfallDate ? "warn" : "plus"} data-testid="purchase-verdict">
        {shortfallDate
          ? `${formatDate(shortfallDate)} не хватит ${money(shortfall)}`
          : uncertain || risk
            ? "Общей суммы достаточно. Проверьте счета перед покупкой."
            : "На покупку и запланированные платежи хватит"}
      </strong>
      {uncertain && <p className="hint warn">Прогноз по отдельным счетам неполный.</p>}
      {risk && <p className="hint warn">Даже без покупки есть риск по счёту «{risk.account.name}». Откройте «По счетам» на Главной.</p>}
      <p className="hint">Расчёт {freePeriod(preview)} с учётом резервов и ожидаемых поступлений.</p>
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
