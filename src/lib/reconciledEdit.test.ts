import { beforeEach, expect, it, vi } from "vitest";
import { editWarning, invoke } from "./reconciledEdit";

const { send, ask } = vi.hoisted(() => ({ send: vi.fn(), ask: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: send }));
vi.mock("../components/ReconciledEdit", () => ({ askBeforeEdit: ask }));

const revision = "d".repeat(64);
const warning = "KAZNA_RECONCILED|" + revision + "|2|2026-10-10";
beforeEach(() => {
  send.mockReset();
  ask.mockReset();
});

it("при отказе запрос с подтверждением не уходит", async () => {
  ask.mockResolvedValue(false);
  send.mockRejectedValueOnce(warning);
  await expect(invoke("bulk_delete", { ids: ["a", "b"] })).rejects.toThrow("Правка отменена");
  expect(ask).toHaveBeenCalledWith({ revision, count: 2, through: "2026-10-10" });
  expect(send).toHaveBeenCalledTimes(1);
});

it("подтверждение относится к одному действию и не переносится на новый расчёт", async () => {
  ask.mockResolvedValue(true);
  send.mockRejectedValue(warning);
  await expect(invoke("move_transaction", { id: "x", date: "2026-10-01" })).rejects.toThrow("данные изменились");
  expect(send).toHaveBeenCalledTimes(2);
  expect(send).toHaveBeenLastCalledWith("move_transaction", { id: "x", date: "2026-10-01", confirmedRevision: revision });
  expect(ask).toHaveBeenCalledTimes(1);
});

it("любая другая ошибка возвращается без повторной записи", async () => {
  expect(editWarning(warning + " text")).toBeNull();
  send.mockRejectedValue("Счёт закрыт");
  await expect(invoke("update_transaction_full")).rejects.toBe("Счёт закрыт");
  expect(ask).not.toHaveBeenCalled();
  expect(send).toHaveBeenCalledTimes(1);
});
