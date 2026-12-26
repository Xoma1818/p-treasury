import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { sameForecast, type AccountForecast } from "../lib/accountForecast";
import { api, type Currency } from "../lib/api";
import { addDays, formatDate } from "../lib/dates";
import { basketCharges, readBasket, storeBasket, type BasketRow, type Charge } from "../lib/simulation";
import { currentBudgetGeneration } from "../lib/uiPrefs";
import { AmountInput, Field } from "./Fields";
import { ErrorText } from "./Modal";
import { SimulationResult } from "./SimulationResult";

let nextId = 0;

export function useBasket(code: string) {
  const [generation] = useState(currentBudgetGeneration);
  const [rows, setRows] = useState(() => readBasket(generation, code));
  const update = (next: BasketRow[]) => {
    if (generation === null || currentBudgetGeneration() !== generation) return;
    setRows(next);
    storeBasket(generation, code, next);
  };
  return {
    rows, update,
    add: (date: string, accountId: string, text = "") =>
      update([...rows, { date, accountId, text, enabled: true, id: ++nextId }]),
  };
}

export function PurchaseBasket({ basket, currency, plan, concealed, refreshing }: {
  basket: ReturnType<typeof useBasket>; currency: Currency; plan: AccountForecast;
  concealed: boolean; refreshing: boolean;
}) {
  const { rows } = basket;
  const cards = plan.accounts.filter(a => a.canPay);
  const charges = basketCharges(rows, plan, currency.minorUnits);
  const last = addDays(plan.until, -1);
  const client = useQueryClient();
  const trial = useMutation({
    mutationFn: (purchases: Charge[]) => api.simulateDays({
      mode: "basket", today: plan.today, baseCurrency: currency.code, until: plan.until, purchases,
    }),
    onSuccess: data => {
      if (!sameForecast(data.forecast, plan)) void client.invalidateQueries({ queryKey: ["previewPurchase"] });
    },
    gcTime: 0,
    retry: false,
  });
  const change = (id: number, patch: Partial<BasketRow>) => {
    trial.reset();
    basket.update(rows.map(row => row.id === id ? { ...row, ...patch } : row));
  };
  const stale = trial.data && !sameForecast(trial.data.forecast, plan);
  const disabled = concealed || refreshing || trial.isPending;
  return <form className="sim-block" data-testid="purchase-basket" onSubmit={event => {
    event.preventDefault();
    if (charges?.length && !disabled) trial.mutate(charges);
  }}>
    <p className="hint">Корзина хранится в памяти до закрытия Kazna или смены бюджета. Деньги не резервируются.</p>
    {!cards.length && <p className="hint warn">Для корзины нужна открытая дебетовая карта в {currency.code}, включённая в прогноз.</p>}
    {rows.map((row, i) => <fieldset className="sim-row" key={row.id} data-testid="basket-row">
      <legend>Покупка {i + 1}</legend>
      <div className="sim-fields">
        <Field label={`Цена, ${currency.code}`}>{id => <AmountInput id={id} name="basketAmount" value={row.text}
          minorUnits={currency.minorUnits} concealed={concealed} disabled={!row.enabled}
          onChange={text => change(row.id, { text })} />}</Field>
        <Field label="Карта">{id => <select id={id} name="basketCard" value={row.accountId}
          disabled={!row.enabled} onChange={e => change(row.id, { accountId: e.target.value })}>
          {!cards.some(a => a.id === row.accountId) && <option value={row.accountId} disabled>Выберите карту</option>}
          {cards.map(a => <option key={a.id} value={a.id}>{a.name}</option>)}
        </select>}</Field>
        <Field label="Дата покупки">{id => <input id={id} type="date" name="basketDate" value={row.date}
          disabled={!row.enabled} required min={plan.today} max={last} onChange={e => change(row.id, { date: e.target.value })} />}</Field>
      </div>
      <div className="sim-actions">
        <label><input type="checkbox" checked={row.enabled} onChange={e => change(row.id, { enabled: e.target.checked })} /> В расчёте</label>
        <button className="link" type="button" aria-label={`Удалить покупку ${i + 1}`} onClick={() => {
          trial.reset();
          basket.update(rows.filter(r => r.id !== row.id));
        }}>Удалить</button>
      </div>
    </fieldset>)}
    <div className="sim-actions">
      <button className="btn small" type="button" disabled={!cards.length || concealed} data-testid="basket-add"
        onClick={() => { trial.reset(); basket.add(plan.today, cards[0].id); }}>+ Добавить покупку</button>
      <button className="btn primary" type="submit" disabled={disabled || !charges?.length}
        data-testid="basket-submit" aria-busy={trial.isPending}>Проверить корзину</button>
    </div>
    {!concealed && charges === null && <p className="hint warn">Укажите карту, положительную цену и дату с {formatDate(plan.today)} по {formatDate(last)} для каждой включённой покупки.</p>}
    {!concealed && rows.length > 0 && charges?.length === 0 && <p className="hint">Включите хотя бы одну покупку в расчёт.</p>}
    <ErrorText error={trial.error ? String(trial.error) : null} />
    <div role="status">
      {stale && <p className="hint warn">Прогноз изменился. Проверьте корзину ещё раз.</p>}
      {!disabled && !stale && trial.data && <SimulationResult data={trial.data} currency={currency} basket />}
    </div>
  </form>;
}
