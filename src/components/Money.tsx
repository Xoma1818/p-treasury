import { useFine } from "../lib/fine";
import { useEffect, useRef, useState } from "react";
import { useCurrencies, useSettings } from "../lib/queries";
import { formatMoney, HIDDEN_AMOUNT } from "../lib/money";

type MoneyProps = {
  amount: number;
  symbol?: string;
  currencyCode?: string;
  minorUnits?: number;
  /** Компактные годовые итоги всегда показывают целые денежные единицы. */
  wholeUnits?: boolean;
  /** Показывать «+» у положительных сумм (доходы). */
  signed?: boolean;
  className?: string;
};

function useMoneyDisplay() {
  const { data: settings } = useSettings();
  const { code, kopecks } = useFine();
  return { hidden: !settings || settings.hide_amounts === "1", baseCurrency: settings?.base_currency, code, kopecks };
}

// Обычные и табличные суммы используют одну маску и одинаковое округление.
function renderMoney(
  { hidden, code, kopecks }: ReturnType<typeof useMoneyDisplay>,
  { amount, symbol = "₽", currencyCode, minorUnits = 2, wholeUnits = !kopecks, signed, className }: MoneyProps,
  swap = 0,
) {
  const label = code ? currencyCode ?? symbol : symbol;
  const text = hidden ? HIDDEN_AMOUNT : (signed && amount > 0 ? "+" : "") + formatMoney(amount, label, minorUnits, wholeUnits);
  const cls = ["money", className, !hidden && swap > 0 && "money-swap"].filter(Boolean).join(" ");
  return (
    <span key={swap} className={cls}>
      {text}
    </span>
  );
}

export function Money({ animate, ...props }: MoneyProps & { animate?: boolean }) {
  const display = useMoneyDisplay();
  const swap = useSwap(props.amount, !!animate && !display.hidden);
  return renderMoney(display, props, swap);
}

/** У таблицы одна подписка на каждый источник. Статичным строкам не нужны эффекты смены суммы. */
export function useTableMoney() {
  const display = useMoneyDisplay();
  const currencies = useCurrencies().data;
  const money = (props: MoneyProps) => renderMoney(display, props);
  const baseMoney = ({ currencyCode, ...props }: Omit<MoneyProps, "symbol" | "minorUnits">) => {
    const base = currencies?.find(c => c.code === (currencyCode ?? display.baseCurrency));
    if (!base) return <span className={props.className}>—</span>;
    return money({ ...props, symbol: base.symbol, currencyCode: base.code, minorUnits: base.minorUnits });
  };
  return { money, baseMoney };
}

/** Новый итог отображается сразу. При смене суммы кратко выделяется только фон. */
function useSwap(amount: number, on: boolean): number {
  const [n, setN] = useState(0);
  const prev = useRef(amount);
  useEffect(() => {
    if (prev.current === amount) return;
    prev.current = amount;
    if (on) setN((k) => k + 1);
  }, [amount, on]);
  return n;
}

/** Сумма в основной валюте (все отчёты считаются в ней). */
export function BaseMoney({ currencyCode, ...props }: { amount: number; currencyCode?: string; signed?: boolean; animate?: boolean; className?: string; wholeUnits?: boolean }) {
  const { data: settings } = useSettings();
  const base = useCurrencies().data?.find((c) => c.code === (currencyCode ?? settings?.base_currency));
  if (!base) return <span className={props.className}>—</span>;
  return <Money {...props} symbol={base.symbol} currencyCode={base.code} minorUnits={base.minorUnits} />;
}
