import { expect, it, vi } from "vitest";
import { api } from "./api";
import { afterUiPrefsSaved, currentBudgetGeneration, withBudgetWrite } from "./uiPrefs";

it("завершает сохранение цели до смены бюджета с тем же ID категории", async () => {
  const first = currentBudgetGeneration()!;
  const writes: [string, string, number][] = [];
  let budget = "A";
  let resume!: () => void;
  const paused = new Promise<void>(resolve => { resume = resolve; });
  const save = vi.spyOn(api, "startHabitGoal").mockImplementation(async (id, _day, target) => {
    await paused;
    writes.push([budget, id, target]);
  });
  const submit = (generation: number, target: number) =>
    withBudgetWrite(generation, () => api.startHabitGoal("food", "2026-12-12", target));
  try {
    const request = submit(first, 2);
    await vi.waitFor(() => expect(save).toHaveBeenCalledOnce());
    const switching = afterUiPrefsSaved(async () => { budget = "B"; });
    expect(currentBudgetGeneration()).toBeNull();
    await expect(submit(first, 1)).rejects.toThrow("Открыт другой бюджет");
    resume();
    await Promise.all([request, switching]);
    await expect(submit(first, 1)).rejects.toThrow("Открыт другой бюджет");
    await submit(currentBudgetGeneration()!, 1);
    expect(writes).toEqual([["A", "food", 2], ["B", "food", 1]]);
  } finally {
    resume();
    save.mockRestore();
  }
});

it("дожидается записи раскладки перед сменой бюджета и отсекает прежний черновик", async () => {
  const generation = currentBudgetGeneration()!;
  let finish!: () => void;
  const persist = vi.spyOn(api, "setSetting").mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const open = vi.fn(async () => {});
  try {
    const first = withBudgetWrite(generation, () => api.setSetting("home_layout", "first"));
    const switchFile = afterUiPrefsSaved(open);
    await vi.waitFor(() => expect(persist).toHaveBeenCalledOnce());
    expect(open).not.toHaveBeenCalled();
    await expect(withBudgetWrite(generation, () => api.setSetting("home_layout", "late"))).rejects.toThrow();
    finish();
    await Promise.all([first, switchFile]);
    await expect(withBudgetWrite(generation, () => api.setSetting("home_layout", "stale"))).rejects.toThrow();
    expect(persist).toHaveBeenCalledExactlyOnceWith("home_layout", "first");
  } finally {
    finish?.();
    persist.mockRestore();
  }
});

it("возвращает ошибку записи и позволяет повторить сохранение", async () => {
  const persist = vi.spyOn(api, "setSetting").mockRejectedValueOnce(new Error("Диск заполнен")).mockResolvedValueOnce(undefined);
  try {
    const generation = currentBudgetGeneration()!;
    await expect(withBudgetWrite(generation, () => api.setSetting("home_layout", "draft"))).rejects.toThrow("Диск заполнен");
    await withBudgetWrite(generation, () => api.setSetting("home_layout", "draft"));
    expect(persist).toHaveBeenCalledTimes(2);
  } finally {
    persist.mockRestore();
  }
});
