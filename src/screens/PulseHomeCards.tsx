import { useQuery } from "@tanstack/react-query";
import {
  ArrowDownLeft, ArrowLeftRight, ArrowUpRight, Banknote, CalendarDays, CircleHelp,
  CreditCard, House, Landmark, ReceiptText, Vault,
} from "lucide-react";
import { useState } from "react";
import { AccountForecastControl } from "../components/AccountForecast";
import { accountLook, LookMark } from "../components/CategoryMark";
import { DailyOutlook } from "../components/DailyOutlook";
import { FreeChange } from "../components/FreeChange";
import { Hint } from "../components/Hint";
import { BaseMoney, Money } from "../components/Money";
import { ErrorText } from "../components/Modal";
import { PendingStatus } from "../components/PendingStatus";
import { PulseBay } from "../components/PulseBay";
import { DailyPlan, SalaryControl } from "../components/PurchasePreview";
import { firstRisk, incompleteForecast } from "../lib/accountForecast";
import type { Account, Totals } from "../lib/api";
import { addDays, formatDate } from "../lib/dates";
import { spendAccount } from "../lib/directDrag";
import { useModules } from "../lib/modules";
import { freeBalanceQuery } from "../lib/purchase";
import { useAccounts, useSettings } from "../lib/queries";
import { useUi } from "../lib/store";

const dayForms = new Intl.PluralRules("ru");
const dayMonth = new Intl.DateTimeFormat("ru", { day: "numeric", month: "long" });

function AccountMark({ account }: { account: Account }) {
  if (account.icon || account.color) return <LookMark look={accountLook(account)} size={32} />;
  const Icon = { cash: Banknote, savings: Vault, investment: Landmark, debit: CreditCard, credit: CreditCard }[account.type];
  return <span className="pulse-account-icon" data-type={account.type} aria-hidden="true"><Icon size={18} /></span>;
}

export function PulseFree({ date, showForecast, onExplain, onPurchase, editing }: {
  editing: boolean;
  date: string; showForecast: boolean; onExplain: () => void; onPurchase: () => void;
}) {
  const { data: plan, error, isFetching } = useQuery(freeBalanceQuery(date));
  const settings = useSettings().data;
  const free = plan?.before;
  const hasSalary = plan?.salaryTitle != null;
  const form = free && dayForms.select(free.days);
  return (
    <section className="card pulse-hero" data-testid="pulse-free">
      <PulseBay />
      <div className="pulse-free-content">
        <ErrorText error={error && String(error)} />
        {!free && <PendingStatus busy={isFetching}>Считаем свободный остаток…</PendingStatus>}
        {!error && free && plan && <>
          <button type="button" className="pulse-free-number" onClick={onExplain} aria-haspopup="dialog" data-testid="home-free">
            <span>Свободно {hasSalary ? "до зарплаты" : "до конца бюджетного месяца"}</span>
            <BaseMoney amount={free.free} currencyCode={free.baseCurrency} animate />
          </button>
          <FreeChange free={free} busy={isFetching} editing={editing} />
          <div data-testid="home-free-facts">
            <div className="pulse-free-period">
              <strong>{free.days} {form === "one" ? "день" : form === "few" ? "дня" : "дней"}
                {hasSalary ? " до " : " по "}{dayMonth.format(new Date((hasSalary ? free.until : addDays(free.until, -1)) + "T12:00:00"))}</strong>
              <SalaryControl />
            </div>
            <div className="daily-panel">
              <DailyPlan plan={plan} />
              <div className="daily-average">Без учёта дат платежей · в среднем <BaseMoney amount={free.perDay} currencyCode={free.baseCurrency} animate /> в день</div>
            </div>
          </div>
          <div className="pulse-today" data-testid="home-today">
            <span>Разовый максимум сегодня</span>
            {plan.todayAvailable == null
              ? <span>Неполный прогноз</span>
              : <BaseMoney amount={plan.todayAvailable} currencyCode={free.baseCurrency} wholeUnits={false} animate />}
            {plan.todayAvailable != null && plan.accountForecast && firstRisk(plan.accountForecast.accounts) &&
              settings && settings.hide_amounts !== "1" &&
              <span className="pulse-card-risk">На отдельном счёте есть риск нехватки. Проверьте карту перед оплатой.</span>}
          </div>
          {free.missingRates.length > 0
            ? <p className="pulse-free-note">Неполный расчёт. Нет курса для {free.missingRates.join(", ")}.</p>
            : settings && settings.hide_amounts !== "1" && plan.beforeShortfallDate && (
              <p className="pulse-free-note">{formatDate(plan.beforeShortfallDate)} не хватит <BaseMoney amount={plan.beforeShortfall}
                currencyCode={free.baseCurrency} wholeUnits={false} animate />.</p>
            )}
          <div className="pulse-free-actions">
            <button type="button" className="btn primary" data-testid="home-purchase" onClick={onPurchase} aria-haspopup="dialog">
              Хватит на покупку? <ArrowUpRight size={17} aria-hidden="true" />
            </button>
            <button type="button" className="btn" onClick={onExplain} aria-haspopup="dialog">
              <CircleHelp size={17} aria-hidden="true" /> Как посчитано
            </button>
            {showForecast && plan.accountForecast && <AccountForecastControl plan={plan.accountForecast} refreshing={isFetching} />}
          </div>
          <DailyOutlook date={date} />
        </>}
      </div>
    </section>
  );
}

export function PulseAccounts({ date, total, totalError, showForecast, onBalance, onFree, bankMode, withoutTransfers, editing }: {
  date: string; total?: Totals; totalError: Error | null; onBalance: () => void; onFree: () => void;
  showForecast: boolean; bankMode: boolean; withoutTransfers: boolean; editing: boolean;
}) {
  const [available, setAvailable] = useState(false);
  const { data: plan, error, isFetching } = useQuery(freeBalanceQuery(date));
  const accounts = useAccounts();
  const go = useUi(s => s.go);
  const showTransactions = useUi(s => s.showTransactions);
  const forecast = plan?.accountForecast;
  // «Доступно» по карте ограничено минимальным остатком в течение срока.
  // Общая сумма рассчитана отдельно, её нельзя получать сложением карт.
  const projected = new Map(forecast?.accounts.map(a => [a.id, a]));
  const combined = available ? plan?.before.free : total?.total;
  const fault = accounts.error ?? (available ? error : totalError);
  return (
    <section className="card pulse-accounts" aria-label="Счета">
      <div className="pulse-caption">
        <div className="tabs small motion-segments" role="group" aria-label="Остатки">
          {["На счетах", "Свободно"].map((label, index) => (
            <button key={label} type="button" aria-pressed={available === !!index}
              className={available === !!index ? "tab active" : "tab"}
              onClick={() => setAvailable(!!index)}>{label}</button>
          ))}
        </div>
        <div className="pulse-account-tools">
          <Hint title="Счета">
            Остатки приведены на сегодня. Проведённые операции будущих дат видны в разделе «Счета». Нажмите на счёт, чтобы открыть его операции. Чтобы записать расход, перетащите счёт на категорию в карточке «Куда тратите». Её можно добавить в «Настроить Главную».
          </Hint>
          <button type="button" className="icon-btn pulse-open" data-testid="home-all-accounts"
            aria-label="Все счета" title="Все счета" onClick={() => go("accounts")}><ArrowUpRight size={18} aria-hidden="true" /></button>
        </div>
      </div>
      {!available && <div className="pulse-balance-date">На {formatDate(date)}</div>}
      <button type="button" className="pulse-total" onClick={available ? onFree : onBalance} aria-haspopup="dialog">
        <span className="sr-only">{available ? "Как посчитан свободный остаток" : "Как посчитан общий баланс"}</span>
        {combined == null ? "—" : <BaseMoney amount={combined} currencyCode={available ? plan?.before.baseCurrency : total?.baseCurrency} animate />}
      </button>
      <ErrorText error={fault && String(fault)} />
      {!available && !!total?.missingRates.length && <p className="hint warn">Нет курса для {total.missingRates.join(", ")}.</p>}
      {available && <p className="hint">Вверху общий прогноз. По каждому счёту — сколько можно потратить сейчас с учётом платежей и резерва.</p>}
      {accounts.data?.length === 0 && <p className="muted">Счетов нет.</p>}
      <ul className="pulse-account-rows">
        {accounts.data?.map(a => {
          const line = projected.get(a.id);
          const amount = available ? (line?.open ? line.before.available : null) : total?.balancesOnDate[a.id];
          return (
            <li key={a.id} data-testid="home-account">
              <button type="button" {...(!editing ? spendAccount.source(a.id) : {})}
                title="Открыть операции по счёту или перетащить счёт на категорию в «Куда тратите»"
                onClick={() => showTransactions({ accountId: a.id, bankMode: bankMode || undefined,
                bankWithoutTransfers: bankMode ? withoutTransfers : undefined })}>
                <span className="sr-only">Операции по счёту </span>
                <span className="pulse-account-name">
                  <AccountMark account={a} />
                  <span>{a.name}{!available && !a.includeInTotal && <small>Вне баланса</small>}</span>
                </span>
                {amount == null ? <small>{!available || !forecast ? "—" : "Вне прогноза"}</small> :
                  <Money amount={amount} symbol={a.currencySymbol} currencyCode={a.currencyCode} minorUnits={a.minorUnits} animate />}
              </button>
            </li>
          );
        })}
      </ul>
      {showForecast && forecast && (available || firstRisk(forecast.accounts) || incompleteForecast(forecast)) && <div className="pulse-projection">
        <AccountForecastControl plan={forecast} refreshing={isFetching} />
      </div>}
    </section>
  );
}

const actions = [
  ["expense", "Расход", ArrowUpRight],
  ["income", "Доход", ArrowDownLeft],
  ["transfer", "Перевод", ArrowLeftRight],
  ["payments", "Платежи", CalendarDays],
] as const;

export function PulseActions({ date, onPayments }: { date: string; onPayments: () => void }) {
  const { data: plan, error, isFetching } = useQuery(freeBalanceQuery(date));
  const go = useUi(s => s.go);
  const open = useUi(s => s.openTxnForm);
  const openDay = useUi(s => s.openCalendarDay);
  const showDebts = useModules().on("debts");
  // Скрываем только строки карточки. Обязательства остаются в прогнозе.
  const payments = plan?.before.payments.filter(payment => showDebts || payment.kind !== "debt");
  return (
    <div className="pulse-action-stack">
      <section className="card pulse-shortcuts">
        <h2>Быстрые действия</h2>
        <div>
          {actions.map(([key, title, Icon]) => (
            <button type="button" key={key} data-kind={key}
              onClick={() => key === "payments" ? go("calendar") : open({ mode: "new", type: key })}>
              <span><Icon size={20} aria-hidden="true" /></span>{title}
            </button>
          ))}
        </div>
      </section>
      <section className="card pulse-bills">
        <div className="pulse-caption">
          <h2>Ближайшие платежи</h2>
          <button type="button" className="icon-btn pulse-open" title="Открыть календарь" aria-label="Открыть календарь" onClick={() => go("calendar")}>
            <ArrowUpRight size={18} aria-hidden="true" />
          </button>
        </div>
        <ErrorText error={error && String(error)} />
        {!plan && <PendingStatus busy={isFetching}>Загружаем платежи…</PendingStatus>}
        {plan && !payments?.length && <p className="hint">{plan.before.payments.length
          ? "Нет платежей для показа."
          : (plan.salaryTitle ? "До зарплаты" : "До конца бюджетного месяца") + " нет платежей в прогнозе."}</p>}
        {plan && payments?.slice(0, 2).map((payment, index) => {
          // Запланированное списание без записи в календаре есть только в расшифровке.
          const inCalendar = payment.kind === "debt" || payment.kind === "reminder" || payment.kind === "cleared";
          return (
            <button type="button" className="pulse-bill" key={index} data-date={payment.date} data-kind={payment.kind}
              onClick={inCalendar ? () => openDay(payment.date) : onPayments}
              title={inCalendar ? "Открыть день в календаре" : "Показать платежи в расчёте свободного остатка"}
              aria-haspopup={inCalendar ? undefined : "dialog"}>
              {payment.kind === "debt" ? <House size={18} aria-hidden="true" /> : <ReceiptText size={18} aria-hidden="true" />}
              <span>{payment.title}<small>{dayMonth.format(new Date(payment.date + "T12:00:00"))}</small></span>
              <BaseMoney amount={-payment.amount} currencyCode={plan.before.baseCurrency} animate />
            </button>
          );
        })}
      </section>
    </div>
  );
}
