import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { api, type ImportRefundChoice } from "../lib/api";
import { formatDate } from "../lib/dates";
import { ImportSaveGuard } from "../lib/importSaveGuard";
import { useCurrencies, useSettings } from "../lib/queries";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { Money } from "./Money";
import { PendingStatus } from "./PendingStatus";
import "./importOverview.css";

/** После загрузки и в истории показываем одну и ту же очередь текущего бюджета. */
export function ImportRefundChoices({ saveGuard, onBusyChange, disabled, importId }: {
  importId?: string;
  saveGuard?: ImportSaveGuard;
  onBusyChange: (busy: boolean) => void;
  disabled?: boolean;
}) {
  const [guard] = useState(() => saveGuard ?? new ImportSaveGuard());
  const [generation] = useState(currentBudgetGeneration);
  const choices = useQuery({
    queryKey: ["importRefundChoices", generation],
    queryFn: api.importRefundChoices,
    gcTime: 0,
  });
  const settings = useSettings().data;
  const [notice, setNotice] = useState("");
  const feedback = useRef<HTMLParagraphElement>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const save = useAction(
    (creditId: string, purchaseId: string | null) =>
      withBudgetWrite(generation, () => api.importResolveRefund(creditId, purchaseId)),
    undefined, { singleSubmit: true, networkMode: "always" },
  );
  const list = (choices.data ?? []).filter(c => !importId || c.importId === importId);
  const current = list.find(choice => choice.creditId === activeId) ?? list[0];
  const locked = disabled || save.busy || choices.isFetching;
  const resolve = (purchaseId: string | null) => {
    if (locked || !current) return;
    void guard.run(async () => {
      onBusyChange(true);
      setNotice("");
      try {
        await save.runAsync(current.creditId, purchaseId);
        setNotice(purchaseId ? "Возврат связан с покупкой." : "Зачисление оставлено доходом.");
      } catch {
        // За время выбора покупку могли изменить или удалить. Ошибку показывает useAction.
        await choices.refetch();
      } finally {
        onBusyChange(false);
      }
    });
  };
  useEffect(() => { feedback.current?.focus(); }, [notice, save.error]);
  return <>
    {notice && <p className="ok" role="status" tabIndex={-1} ref={feedback} data-testid="refund-resolved">{notice}</p>}
    {save.error && <p className="error" role="alert" tabIndex={-1} ref={feedback}>
      Не удалось сохранить решение. {settings && settings.hide_amounts !== "1" && save.error}
    </p>}
    {choices.isError
      ? <p role="alert" className="error">Не удалось загрузить варианты возвратов.{" "}
          <button type="button" className="link" disabled={locked} onClick={() => void choices.refetch()}>Повторить</button>
        </p>
      : choices.isPending ? <PendingStatus busy>Ищем покупки для возвратов…</PendingStatus>
      : current && <RefundQuestion key={current.creditId} credit={current} disabled={locked} onResolve={resolve}
          next={list.length > 1 ? () => {
            setNotice("");
            save.setError(null);
            setActiveId(list[(list.indexOf(current) + 1) % list.length].creditId);
          } : undefined} />}
    <PendingStatus busy={save.busy}>Сохраняем решение…</PendingStatus>
  </>;
}

function RefundQuestion({ credit, disabled, onResolve, next }: {
  credit: ImportRefundChoice;
  disabled: boolean;
  onResolve: (purchaseId: string | null) => void;
  next?: () => void;
}) {
  const [selected, setSelected] = useState<ImportRefundChoice["purchases"][number] | null>(null);
  // При обновлении списка изменённую или исчезнувшую покупку нужно выбрать заново.
  const chosen = selected && credit.purchases.includes(selected) ? selected : null;
  const currencies = useCurrencies();
  const currency = currencies.data?.find(item => item.code === credit.currencyCode);
  const money = (amount: number) => currency
    ? <Money amount={amount} currencyCode={currency.code} symbol={currency.symbol} minorUnits={currency.minorUnits} wholeUnits={false} />
    : "—";
  return <section className="statement-review refund-choice" data-testid="refund-choice">
    <header className="statement-review-entry">
      <div>
        <h3>{credit.payee}</h3>
        <div>{formatDate(credit.date)} · {credit.account}</div>
      </div>
      <strong>Зачисление {money(credit.amount)}</strong>
    </header>
    {currencies.isError && <p className="error" role="alert">Не удалось загрузить валюты.{" "}
      <button type="button" className="link" onClick={() => void currencies.refetch()}>Повторить</button>
    </p>}
    <fieldset disabled={disabled}>
      <legend>К какой покупке относится возврат?</legend>
      <div className="refund-purchases">
        {credit.purchases.map(purchase => (
          <label key={purchase.id} className="statement-review-option" data-testid="refund-purchase">
            <input type="radio" name="refundPurchase" value={purchase.id} checked={chosen === purchase}
              onChange={() => setSelected(purchase)} />
            <span>{formatDate(purchase.date)} {purchase.sourceStamp?.split("T")[1]}</span>
            <span className="statement-review-amount">{money(purchase.amount)}
              {purchase.remaining < purchase.amount && <span className="hint"> · доступно к возврату {money(purchase.remaining)}</span>}
            </span>
          </label>
        ))}
      </div>
    </fieldset>
    <div className="actions">
      {next && <button type="button" className="link" disabled={disabled} onClick={next}>Следующее зачисление</button>}
      <span className="spacer" />
      <button type="button" className="btn" data-testid="refund-keep-income" disabled={disabled}
        onClick={() => onResolve(null)}>Оставить доходом</button>
      <button type="button" className="btn primary" data-testid="refund-confirm" disabled={disabled || !chosen}
        onClick={() => chosen && onResolve(chosen.id)}>Связать с покупкой</button>
    </div>
    <p className="hint">Если это возврат, зачисление уменьшит расходы по покупке вместо дохода. Остаток счёта сохранится.</p>
    <p className="hint">Можно закрыть окно и выбрать позже в «Истории импорта».</p>
  </section>;
}
