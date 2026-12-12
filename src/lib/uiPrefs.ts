// Г13: настройки вида (тема, масштаб, как открывать операцию) живут в хранилище окна,
// а их копия — в базе (настройка `ui_prefs`). Так они попадают в резервную копию и
// возвращаются после восстановления на другом компьютере.
import { api } from "./api";
import { rememberViewChange } from "./settingsDirectory";
import { createStore } from "zustand/vanilla";

/** Ключи хранилища окна, которые копируются в базу. */
export const MIRRORED_PREFS = ["p-treasury-theme", "p-treasury-scale", "kazna.txnOpen", "kazna.navLayout", "kazna.addMain", "kazna.txnForm", "kazna.txnHead", "kazna.look", "kazna.keys", "kazna.txnTable", "kazna.fine"] as const;

let desired: Record<string, string> | null = null;
let confirmed: Record<string, string> | null = null;
export const prefsWrite = createStore(() => ({ failed: false }));

function parse(raw: string | undefined): Record<string, string> {
  try {
    const v = JSON.parse(raw || "{}");
    if (!v || typeof v !== "object" || Array.isArray(v)) return {};
    return Object.fromEntries(Object.entries(v).filter(([, x]) => typeof x === "string")) as Record<string, string>;
  } catch {
    return {};
  }
}

/** Пока своя запись в базу не дошла, перечитанные настройки ещё старые: их не применяем. */
let pending = 0;
let writeQueue = Promise.resolve();
let revision = 0;
let replacing = 0;
let budgetGeneration = 0;
const budgetListeners = new Set<() => void>();

/** Даже восстановление в тот же файл открывает новый контекст истории действий. */
export const currentBudgetGeneration = () => replacing ? null : budgetGeneration;
export function watchBudgetGeneration(listener: () => void) {
  budgetListeners.add(listener);
  return () => { budgetListeners.delete(listener); };
}

export const uiPrefsReadRevision = () => (pending || replacing ? null : revision);

/** Черновик принадлежит бюджету, в котором его открыли. Смена файла ждёт принятых записей. */
export function withBudgetWrite(generation: number | null, write: () => Promise<void>): Promise<void> {
  if (generation === null || generation !== currentBudgetGeneration()) return Promise.reject(new Error("Открыт другой бюджет."));
  const result = writeQueue.then(write);
  writeQueue = result.catch(() => {});
  return result;
}

/** Команды смены базы ждут сохранения настроек в прежнем бюджете. */
export async function afterUiPrefsSaved<T>(replace: () => Promise<T>): Promise<T> {
  replacing++;
  revision++;
  budgetListeners.forEach(listener => listener());
  try {
    await writeQueue;
    const result = await replace();
    budgetGeneration++;
    // У старого бюджета могли остаться неподтверждённые правки. Повторить их в новом нельзя.
    desired = null;
    prefsWrite.setState({ failed: false });
    return result;
  } finally {
    replacing--;
    budgetListeners.forEach(listener => listener());
  }
}

function write() {
  if (!desired) return;
  const snapshot = desired;
  revision++;
  pending++;
  prefsWrite.setState({ failed: false });
  // Снимок содержит все настройки. Следующий снимок пишем только после предыдущего,
  // иначе более ранний запрос может завершиться последним и вернуть старые значения.
  writeQueue = writeQueue
    .then(() => api.setSetting("ui_prefs", JSON.stringify(snapshot)))
    .then(() => { confirmed = snapshot; })
    .catch(() => {
      if (snapshot === desired) prefsWrite.setState({ failed: true });
    })
    .finally(() => {
      pending--;
    });
}

export function retryPrefs() {
  if (!replacing && !pending && prefsWrite.getState().failed) write();
}

/** Копию из базы надо применить: при запуске, и когда она поменялась не из этого окна
 *  (восстановили копию, перенесли данные, открыли другой бюджет). Пока своя запись
 *  в пути, перечитанные настройки ещё старые — их не применяем. */
export function prefsToApply(raw: string | undefined): boolean {
  if (pending > 0) return false;
  if (!desired || !confirmed) return true;
  const saved = parse(raw);
  return MIRRORED_PREFS.some((k) => saved[k] != null && saved[k] !== confirmed![k]);
}

/** Записать изменённую настройку вида и в базу. До загрузки настроек — только в окно. */
export function pushPref(key: string, value: string) {
  pushPrefs({ [key]: value });
}

/** Записать связанные изменения одним снимком. */
export function pushPrefs(values: Record<string, string>) {
  const current = desired;
  if (replacing || !current) return;
  if (Object.entries(values).every(([key, value]) => current[key] === value)) return retryPrefs();
  for (const [key, value] of Object.entries(values)) rememberViewChange(key, current[key], value);
  desired = { ...current, ...values };
  write();
}

/** Тема: копия в базе главнее окна. После восстановления копии или переноса тема
 *  приходит из неё, даже если в этом окне уже была выбрана другая. */
const DB_WINS = new Set<string>(["p-treasury-theme"]);

/** Настройки уже загружены в этом окне: новая копия из базы пришла извне
 *  (восстановили копию, перенесли данные) и должна победить. */
export const prefsLoaded = () => confirmed != null;

/** При запуске: чего нет в окне — берём из базы (восстановление копии);
 *  чего нет в базе — дописываем из окна. Тему из базы берём всегда.
 *  `restore` — база сменилась у работающего окна: тогда всё, что есть в базе, главнее окна.
 *  Возвращает ключи, взятые из базы. */
export function loadPrefs(raw: string | undefined, storage: Pick<Storage, "getItem" | "setItem"> = localStorage, { restore = false } = {}): string[] {
  const saved = parse(raw);
  confirmed = { ...saved };
  prefsWrite.setState({ failed: false });
  const restored: string[] = [];
  let dirty = false;
  for (const k of MIRRORED_PREFS) {
    let local: string | null = null;
    try {
      local = storage.getItem(k);
    } catch {
      /* хранилище недоступно */
    }
    if (saved[k] != null && (local == null || ((restore || DB_WINS.has(k)) && local !== saved[k]))) {
      try {
        storage.setItem(k, saved[k]);
        restored.push(k);
      } catch {
        /* без запоминания */
      }
    } else if (local != null && saved[k] !== local) {
      saved[k] = local;
      dirty = true;
    }
  }
  desired = saved;
  if (dirty) write();
  return restored;
}
