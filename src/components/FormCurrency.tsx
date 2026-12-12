import type { Account } from "../lib/api";
import { amountToInput, parseAmount } from "../lib/money";
import { useCurrencies, useSettings } from "../lib/queries";

/** У открытой записи своя точность. Для другой валюты ждём справочник. */
export function useFormCurrency(code: string, original?: Pick<Account, "currencyCode" | "minorUnits"> | null) {
  const currencies = useCurrencies().data ?? [];
  const selected = currencies.find(c => c.code === code);
  const unchanged = original?.currencyCode === code;
  const minor = unchanged ? original.minorUnits : selected?.minorUnits;
  const parse = (text: string, saved?: number | null) => {
    if (minor == null) return null;
    if (unchanged && saved != null && text === amountToInput(saved, minor)) return saved;
    return parseAmount(text, minor);
  };
  return { currencies, selected, minor, parse };
}

/** Одна кнопка на экран, даже если справочника ждёт вся таблица отчёта. */
export function CurrencyWarning({ code }: { code?: string }) {
  const settings = useSettings();
  const currencies = useCurrencies();
  const wanted = code || settings.data?.base_currency;
  const missing = wanted && currencies.data && !currencies.data.some(c => c.code === wanted);
  const query = !wanted && settings.isError ? settings : currencies.isError || missing ? currencies : null;
  if (!query) return null;
  return (
    <p className="error" role="alert">
      Не удалось загрузить данные о валюте{wanted ? ` ${wanted}` : ""}.{" "}
      <button type="button" className="link" disabled={query.isFetching} onClick={() => void query.refetch()}>
        Повторить загрузку
      </button>
    </p>
  );
}
