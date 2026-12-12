import { Check, Settings } from "lucide-react";
import { useState } from "react";
import { createPortal } from "react-dom";
import { api } from "../lib/api";
import { useSettings } from "../lib/queries";
import { currentBudgetGeneration, withBudgetWrite } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { DecorativeIcon } from "./DecorativeIcon";
import { ErrorText, Modal } from "./Modal";

const groups = [
  {
    title: "Какие переводы учитывать в тратах",
    options: [
      ["toOwnBank", "Себе в другие банки и на ИП"],
      ["toMarketplace", "Себе в Озон, Вайлдберриз, Яндекс"],
      ["toPeople", "Другим людям"],
    ],
  },
  {
    title: "Какие переводы учитывать в доходах",
    options: [
      ["fromOwnBank", "Себе из других банков"],
      ["fromPeople", "От других людей"],
    ],
  },
] as const;

type TransferKey = typeof groups[number]["options"][number][0];
type TransferSettings = Record<TransferKey, boolean>;

export function readTransferSettings(raw?: string): TransferSettings {
  const result = { toOwnBank: true, toMarketplace: true, toPeople: true, fromOwnBank: true, fromPeople: true };
  if (!raw) return result;
  try {
    const saved = JSON.parse(raw);
    for (const group of groups) {
      for (const [key] of group.options) result[key] = saved?.[key] !== false;
    }
  } catch {
    // У старого бюджета без читаемой настройки действуют правила выписки.
  }
  return result;
}

export function BankTransferSettings({ screen, withoutTransfers, disabled }: {
  screen: "txn" | "home";
  withoutTransfers: boolean;
  disabled?: boolean;
}) {
  const settings = useSettings();
  const [open, setOpen] = useState(false);
  const current = readTransferSettings(settings.data?.bank_transfer_settings);
  const values = Object.values(current);
  const selected = values.filter(Boolean).length;
  const title = selected === values.length ? "Настройки операций"
    : `Настройки операций. Включено видов переводов — ${selected} из ${values.length}`;
  if (settings.isError) {
    return <button type="button" className="link" onClick={() => void settings.refetch()}>Повторить загрузку настроек</button>;
  }
  return <>
    <button type="button" className="btn small bank-transfer-settings" aria-label={title} title={title}
      aria-haspopup="dialog" disabled={!settings.data || disabled} onClick={() => setOpen(true)}
      data-testid={screen + "-bank-settings"}>
      <DecorativeIcon icon={Settings} size="control" />
      {selected < values.length && <span>{selected}/{values.length}</span>}
    </button>
    {open && createPortal(<TransferDialog initial={current} withoutTransfers={withoutTransfers} onClose={() => setOpen(false)} />, document.body)}
  </>;
}

function TransferDialog({ initial, withoutTransfers, onClose }: {
  initial: TransferSettings;
  withoutTransfers: boolean;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(initial);
  const [generation] = useState(currentBudgetGeneration);
  const save = useAction(
    () => withBudgetWrite(generation, () => api.setSetting("bank_transfer_settings", JSON.stringify(draft))),
    onClose, { singleSubmit: true, networkMode: "always" },
  );
  const changed = groups.some(group => group.options.some(([key]) => initial[key] !== draft[key]));
  return <Modal title="Настройки операций" onClose={onClose} dismissDisabled={save.busy}>
    <div className="bank-transfer-groups">
      {groups.map(group => <section key={group.title} aria-label={group.title}>
        <h3>{group.title}</h3>
        {group.options.map(([key, label]) => (
          <button type="button" key={key} className="toggle-row" role="switch" aria-checked={draft[key]}
            data-testid={"bank-transfer-" + key} disabled={save.busy}
            onClick={() => setDraft(previous => ({ ...previous, [key]: !previous[key] }))}>
            <span>{label}</span>
            <span className="switch" aria-hidden="true">{draft[key] && <Check size={13} strokeWidth={3} />}</span>
          </button>
        ))}
      </section>)}
      <p className="hint">В режиме «Как в банке» выбор действует для категории «Переводы» на Главной и в Операциях.
        Если участники перевода неизвестны, действует отметка в строке.</p>
      {withoutTransfers && <p className="hint warn">«Без переводов» исключает всю категорию. Выключите этот режим, чтобы увидеть результат.</p>}
    </div>
    <ErrorText error={save.error} />
    <div className="actions bank-transfer-actions">
      <button type="button" className="btn" disabled={save.busy} onClick={onClose}>Отмена</button>
      <button type="button" className="btn primary" data-testid="bank-transfer-apply" aria-busy={save.busy}
        disabled={!changed || save.busy} onClick={() => save.run()}>Применить</button>
    </div>
  </Modal>;
}
