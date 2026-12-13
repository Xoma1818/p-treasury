import { invoke as tauri } from "@tauri-apps/api/core";

export interface EditWarning {
  revision: string;
  count: number;
  through: string;
}

export function editWarning(error: unknown): EditWarning | null {
  if (typeof error !== "string") return null;
  const match = /^KAZNA_RECONCILED\|([a-f0-9]{64})\|([1-9]\d*)\|(\d{4}-\d{2}-\d{2})$/.exec(error);
  if (!match) return null;
  return { revision: match[1], count: Number(match[2]), through: match[3] };
}

// Ядро запрашивает согласие до фиксации изменений. Повторяем ровно тот же запрос один раз.
export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await tauri<T>(command, args);
  } catch (e) {
    const warning = editWarning(e);
    if (!warning) throw e;
    const { askBeforeEdit } = await import("../components/ReconciledEdit");
    if (!await askBeforeEdit(warning)) throw new Error("Правка отменена. Данные не изменены.");
    try {
      return await tauri<T>(command, { ...args, confirmedRevision: warning.revision });
    } catch (retry) {
      if (editWarning(retry)) throw new Error("За время подтверждения данные изменились. Проверьте операцию ещё раз.");
      throw retry;
    }
  }
}
