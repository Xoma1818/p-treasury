import { useQuery } from "@tanstack/react-query";
import { join } from "@tauri-apps/api/path";
import { useEffect, useRef, useState } from "react";
import { api, type BackupInfo, type VaultFound, type VaultPreview } from "../lib/api";
import { formatDate } from "../lib/dates";
import { baseName, DB, pickFolder, pickOpen, pickSave, TRANSFER } from "../lib/files";
import { useAction } from "../lib/useAction";
import { afterUiPrefsSaved } from "../lib/uiPrefs";
import { Hint } from "./Hint";
import { ErrorText, Modal } from "./Modal";

/** Метка времени UTC (ISO) по местному времени: «21.10.2026 23:10». */
function localWhen(iso: string | null | undefined) {
  if (!iso) return "ещё не было";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, "0");
  const date = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  return `${formatDate(date)} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** «счетов 6, операций 1 240, последняя 21.10.2026». */
function contents(f: { accounts: number; transactions: number; lastDate: string | null }) {
  const n = (x: number) => x.toLocaleString("ru-RU");
  return `счетов ${n(f.accounts)}, операций ${n(f.transactions)}${f.lastDate ? `, последняя ${formatDate(f.lastDate)}` : ""}`;
}

/** Найденные данные одной строкой с кнопкой «Перенести». */
function FoundRow({ f, onPick, busy }: { f: VaultFound; onPick: (path: string) => void; busy: boolean }) {
  return (
    <li className="found-row" data-testid="found-row">
      <div>
        <b>{f.name}</b> <span className={f.kind === "excel" ? "kind-chip warn" : "kind-chip"}>{f.kind === "excel" ? "из Excel" : "копия"}</span>
        <div className="hint">
          {contents(f)}
          {f.savedAt && `; сохранено ${formatDate(f.savedAt.slice(0, 10))} ${f.savedAt.slice(11)}`}
        </div>
        <div className="hint file-path">{f.path}</div>
      </div>
      <button className="btn primary" disabled={busy} onClick={() => onPick(f.path)}>
        Перенести
      </button>
    </li>
  );
}

export function TransferDialog({ onClose, onDone, fresh }: { onClose: () => void; onDone?: (msg: string) => void; fresh?: boolean }) {
  const status = useQuery({ queryKey: ["vaultStatus"], queryFn: api.vaultStatus }).data;
  const [found, setFound] = useState<VaultFound[] | null>(null);
  const [chosen, setChosen] = useState<VaultPreview | null>(null);
  const [inspecting, setInspecting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.vaultScan().then(setFound, (e) => setError(String(e)));
  }, []);
  const folder = async () => {
    setError(null);
    const dir = await pickFolder();
    if (!dir) return;
    let list: VaultFound[];
    try {
      list = await api.vaultScan([dir]);
    } catch (e) {
      setError(String(e));
      return;
    }
    if (list.length === 0) setError("В этой папке нет данных Kazna. Покажите папку Kazna или выберите файл копии.");
    else setFound(list);
  };
  const inspect = async (path: string) => {
    setError(null);
    setInspecting(true);
    try {
      setChosen(await api.vaultInspect(path));
    } catch (e) {
      setError(String(e));
    } finally {
      setInspecting(false);
    }
  };
  const file = async () => {
    const path = await pickOpen([TRANSFER], status?.dir);
    if (path) await inspect(path);
  };
  const transfer = useAction(
    (preview: VaultPreview) => afterUiPrefsSaved(() => api.vaultTransfer(preview)),
    () => {
      onDone?.(`Данные перенесены. ${contents(chosen!)}. Предыдущий бюджет сохранён отдельной копией.`);
      onClose();
    },
    { singleSubmit: true },
  );
  const back = () => {
    transfer.setError(null);
    setChosen(null);
  };

  if (chosen) {
    return (
      <Modal title="Перенести эти данные?" onClose={back} dismissDisabled={transfer.busy}>
        <p data-testid="transfer-summary">
          {chosen.name}: {contents(chosen)}.
        </p>
        {chosen.kind === "excel" && <p className="muted">Копии нет, данные загрузятся из Excel-файла «Все данные». Если в нём что-то правили руками, программа проверит связи и скажет, если что-то не сходится.</p>}
        {!fresh && <p className="muted">Текущие данные заменятся. Перед этим Kazna сохранит их в папке резервных копий.</p>}
        <ErrorText error={transfer.error} />
        <div className="actions">
          <span className="spacer" />
          <button className="btn" onClick={back} disabled={transfer.busy}>
            Назад
          </button>
          <button className="btn primary" onClick={() => transfer.run(chosen)} disabled={transfer.busy} aria-busy={transfer.busy}>
            Перенести
          </button>
        </div>
      </Modal>
    );
  }

  return (
    <Modal title="Сохранённые бюджеты и копии" onClose={onClose} wide>
      <p className="muted">
        Выберите бюджет или копию для восстановления. Перед заменой можно проверить название, число счетов и операций.
      </p>
      {found === null && !error && <p className="hint">Ищу…</p>}
      {inspecting && <p className="hint" role="status">Проверяю выбранный файл…</p>}
      {found && found.length > 0 && (
        <ul className="found-list" data-testid="found-list">
          {found.map((f) => (
            <FoundRow key={f.path} f={f} onPick={inspect} busy={inspecting} />
          ))}
        </ul>
      )}
      {found && found.length === 0 && (
        <p data-testid="found-none">Сохранения не найдены. Укажите папку или выберите файл копии.</p>
      )}
      <ErrorText error={error} />
      <div className="actions">
        <button className="btn" disabled={inspecting} onClick={() => folder()}>
          Показать папку…
        </button>
        <button className="btn" disabled={inspecting} onClick={() => file()}>
          Выбрать файл…
        </button>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>
          Закрыть
        </button>
      </div>
    </Modal>
  );
}

/** Выбор места папки: Документы, облака, своя папка (флешка). */
function PlaceDialog({ current, onClose }: { current: string; onClose: () => void }) {
  const places = useQuery({ queryKey: ["vaultPlaces"], queryFn: api.vaultPlaces }).data ?? [];
  const set = useAction((path: string | null) => api.setVaultDir(path), onClose, { singleSubmit: true });
  const other = async () => {
    const dir = await pickFolder();
    if (dir) set.run(dir);
  };
  return (
    <Modal title="Где хранить папку сохранности" onClose={onClose}>
      <ul className="place-list">
        {places.map((p, i) => (
          <li key={p.path}>
            <button className={p.path === current ? "place active" : "place"} onClick={() => set.run(i === 0 ? null : p.path)} data-testid="vault-place">
              <b>{p.label}</b>
              <span className="hint file-path">{p.path}</span>
            </button>
          </li>
        ))}
      </ul>
      <p className="hint">В облаке копии переживут поломку компьютера. Прежняя папка останется на месте, её можно удалить вручную.</p>
      <ErrorText error={set.error} />
      <div className="actions">
        <button className="btn" onClick={() => other()}>
          Другая папка или флешка…
        </button>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>
          Отмена
        </button>
      </div>
    </Modal>
  );
}

/** «Сохранность данных»: папка сохранности, ручная копия и восстановление. */
export function VaultCard({ active }: { active: boolean }) {
  const status = useQuery({ queryKey: ["vaultStatus"], queryFn: api.vaultStatus });
  const backup = useQuery({ queryKey: ["backupStatus"], queryFn: api.backupStatus }).data;
  const setSetting = useAction(api.setSetting);
  const sync = useAction(api.vaultSync);
  const [msg, setMsg] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"place" | "transfer" | null>(null);
  const s = status.data;

  const copy = useAction(async () => {
    const filename = backup?.defaultName ?? "Kazna.db";
    const path = await pickSave(s?.dir ? await join(s.dir, filename) : filename, [DB]);
    if (!path) return;
    await api.backupNow(path);
    // Сразу проверяем, что из этой копии можно восстановиться.
    try {
      await api.verifyBackup(path);
      setMsg(`Копия сохранена и проверена: ${baseName(path)}`);
    } catch (e) {
      setMsg(`Копия сохранена: ${baseName(path)}, но проверка не прошла: ${String(e)}`);
    }
  });
  const verify = useAction((path?: string) => api.verifyBackup(path));
  const verifyFile = async () => {
    const path = await pickOpen([DB], s?.dir);
    if (path) verify.run(path);
  };
  const open = useAction(() => api.openFolder(s!.dir));

  return (
    <div className="card vault-card" data-testid="backup-card">
      <h2>
        Резервные копии
        <Hint of="backups" />
      </h2>
      <label className="check">
        <input type="checkbox" name="vaultOn" checked={s?.on ?? true} onChange={(e) => setSetting.run("vault_on", e.target.checked ? "1" : "0")} />
        Вести папку сохранности
      </label>
      {s && !s.on && <p className="warn">Папка сохранности выключена: копии делаются только вручную.</p>}
      {s?.on && s.error && (
        <p className="warn" data-testid="vault-error">
          {s.error}
        </p>
      )}
      {backup?.reminderDue && <p className="warn">Резервной копии давно не было. Нажмите «Сохранить сейчас» или проверьте папку.</p>}
      <dl className="facts">
        <dt>
          Папка
          <Hint of="vaultPlace" />
        </dt>
        <dd className="file-path" data-testid="vault-dir">
          {s?.dir}
        </dd>
        <dt>Обновлена</dt>
        <dd data-testid="vault-synced">{localWhen(s?.syncedAt)}</dd>
        <dt>Последняя копия</dt>
        <dd data-testid="last-backup">{localWhen(backup?.lastBackupAt)}</dd>
        <dt>
          Проверена
          <Hint of="backupVerify" />
        </dt>
        <dd data-testid="backup-verified">
          {s?.verified ? (
            <>
              <span className="ok-mark" aria-hidden>
                ✓
              </span>{" "}
              {localWhen(s.verified.checkedAt)}: восстановление проходит, {contents(s.verified)}
              <div className="hint file-path">{s.verified.path}</div>
            </>
          ) : (
            "ещё не проверялась"
          )}
          {s?.verifyError && (
            <div className="warn" data-testid="backup-verify-error">
              Последняя проверка не прошла: {s.verifyError}
            </div>
          )}
        </dd>
        <dt>
          В папке
          <Hint of="vaultExcel" />
        </dt>
        <dd>копия всех данных (.ptreasury), прошлые копии, Excel: операции, сводка за год, все данные</dd>
      </dl>
      <h3 className="sub-head">Папка сохранности</h3>
      <div className="btn-group">
        <button className="btn primary" onClick={() => sync.run()} disabled={sync.busy || !s?.on} aria-busy={sync.busy} data-done={sync.done || undefined}>
          Сохранить сейчас
        </button>
        <button className="btn" onClick={() => open.run()}>
          Открыть папку
        </button>
        <button className="btn" onClick={() => setDialog("place")}>
          Сменить папку
        </button>
        <button className="btn" onClick={() => verify.run()} disabled={verify.busy || !s?.on} aria-busy={verify.busy} data-done={verify.done || undefined} data-testid="verify-backup" title="Пробно восстановить свежую копию в памяти: рабочие данные не меняются">
          Проверить восстановление
        </button>
        <span className="spacer" />
        <label className="vault-keep">
          Хранить прошлых копий
          <select name="autobackupKeep" value={s?.keep ?? "10"} onChange={(e) => setSetting.run("autobackup_keep", e.target.value)}>
            {[3, 5, 10, 20, 30].map((n) => (
              <option key={n} value={String(n)}>
                {n}
              </option>
            ))}
          </select>
        </label>
      </div>
      <h3 className="sub-head">
        Копия и перенос
        <Hint of="transfer" />
      </h3>
      <div className="btn-group">
        <button className="btn" onClick={() => copy.run()} title="Сохранить копию в любой файл, например на флешку">
          Сделать копию
        </button>
        <RestoreButton active={active} directory={s?.dir} onDone={setMsg} />
        <button className="btn" onClick={() => verifyFile()} title="Проверить, что из выбранного файла копии можно восстановиться">
          Проверить файл копии…
        </button>
        <button className="btn" onClick={() => setDialog("transfer")}>
          Перенести данные с другого компьютера
        </button>
      </div>
      {msg && (
        <p className="ok" data-testid="backup-msg">
          {msg}
        </p>
      )}
      <ErrorText error={copy.error ?? open.error ?? setSetting.error ?? sync.error ?? verify.error} />
      {active && dialog === "place" && <PlaceDialog current={s?.dir ?? ""} onClose={() => setDialog(null)} />}
      {active && dialog === "transfer" && <TransferDialog onClose={() => setDialog(null)} onDone={setMsg} />}
    </div>
  );
}

/** «Восстановить из копии»: файл копии, проверка, подтверждение. */
function RestoreButton({ active, directory, onDone }: { active: boolean; directory?: string; onDone: (msg: string) => void }) {
  const [found, setFound] = useState<BackupInfo | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const dismiss = () => {
    restore.setError(null);
    setFound(null);
    trigger.current?.focus();
  };
  const choose = useAction(async () => {
    const path = await pickOpen([DB], directory);
    if (path) setFound(await api.inspectBackup(path));
  }, undefined, { singleSubmit: true });
  const restore = useAction(
    (preview: BackupInfo) => afterUiPrefsSaved(() => api.restoreBackup(preview)),
    () => {
      dismiss();
      onDone("Данные восстановлены из копии. Предыдущий бюджет сохранён отдельной копией.");
    },
    { singleSubmit: true },
  );
  return (
    <>
      <button ref={trigger} className="btn" onClick={() => choose.run()} disabled={choose.busy}>
        Восстановить из копии
      </button>
      <ErrorText error={choose.error} />
      {active && found && (
        <Modal title="Восстановить из копии?" onClose={dismiss} dismissDisabled={restore.busy} focusClose>
          <p>
            В копии: счетов {found.accounts}, операций {found.transactions}
            {found.lastDate && `, последняя операция ${formatDate(found.lastDate)}`}.
          </p>
          <p className="muted">Kazna сохранит текущий бюджет в папке резервных копий, затем восстановит выбранную копию.</p>
          <ErrorText error={restore.error} />
          <div className="actions">
            <span className="spacer" />
            <button className="btn" onClick={dismiss} disabled={restore.busy}>
              Отмена
            </button>
            <button className="btn primary" onClick={() => restore.run(found)} disabled={restore.busy} aria-busy={restore.busy}>
              {restore.busy ? "Восстанавливаем…" : "Восстановить"}
            </button>
          </div>
        </Modal>
      )}
    </>
  );
}
