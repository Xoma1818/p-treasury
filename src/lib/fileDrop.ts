// Файл, брошенный в окно программы. Tauri перехватывает перетаскивание файлов
// из проводника (dragDropEnabled) и отдаёт пути событием webview, поэтому
// обычный onDrop в HTML этих файлов не видит.
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { isTauri } from "./api";

/** Расширения, которые понимает импорт выписок. */
export const STATEMENT_EXT = ["xlsx", "xls", "csv", "pdf"];

/** Первый файл выписки среди брошенных; `null`, если таких нет. */
export function statementOf(paths: string[]): string | null {
  return paths.find((p) => STATEMENT_EXT.includes(p.split(".").pop()?.toLowerCase() ?? "")) ?? null;
}

export type DropState = "over" | "leave" | { paths: string[] };

// Tauri 2.12.4 оставляет в документе четыре служебные записи даже после отписки.
// Подключаемся один раз на время жизни WebView, без ссылок на конкретный экран.
const subscribers = new Set<(state: DropState) => void>();
let listening = false;

async function connectFileDrop() {
  listening = true;
  let active = true;
  try {
    await getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (!active || !subscribers.size) return;
      const state = payload.type === "drop" ? { paths: payload.paths } : payload.type === "leave" ? "leave" : "over";
      // Подписчик может закрыть экран и открыть другой во время обработки.
      for (const notify of [...subscribers]) {
        if (subscribers.has(notify)) notify(state);
      }
    });
  } catch {
    // Tauri регистрирует события по очереди. Игнорируем частичную подписку
    // и разрешаем повтор при следующем открытии журнала.
    active = false;
    listening = false;
    console.warn("Не удалось подключить перетаскивание файлов.");
  }
}

/** Уход с экрана сразу прекращает доставку, даже пока Tauri подключает события. */
export function onFileDrop(cb: (state: DropState) => void): () => void {
  if (!isTauri()) return () => {};
  const notify = async (state: DropState) => {
    try {
      await cb(state);
    } catch {
      console.warn("Не удалось обработать перетаскивание файла.");
    }
  };
  subscribers.add(notify);
  if (!listening) void connectFileDrop();
  return () => { subscribers.delete(notify); };
}
