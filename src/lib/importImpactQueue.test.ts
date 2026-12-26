import { expect, it, vi } from "vitest";
import { queueImportImpact } from "./importImpactQueue";

it("после замены файла ждёт предыдущую копию и пропускает уже закрытый диалог", async () => {
  let release!: () => void;
  const active = new Promise<void>(resolve => { release = resolve; });
  const first = queueImportImpact(() => true, () => active);
  await Promise.resolve();
  let valid = true;
  const skipped = vi.fn(async () => 2);
  const stale = queueImportImpact(() => valid, skipped);
  valid = false;
  const current = vi.fn(async () => 3);
  const last = queueImportImpact(() => true, current);
  await Promise.resolve();
  expect(current).not.toHaveBeenCalled();
  release();
  await first;
  expect(await stale).toBeUndefined();
  expect(skipped).not.toHaveBeenCalled();
  expect(await last).toBe(3);
});

it("ошибка временной копии не блокирует повторный расчёт", async () => {
  const failed = queueImportImpact(() => true, async () => { throw Error("Нет места"); });
  const retry = queueImportImpact(() => true, async () => 1);
  await expect(failed).rejects.toThrow("Нет места");
  await expect(retry).resolves.toBe(1);
});
