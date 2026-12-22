import { MutationObserver, onlineManager, QueryClient, QueryObserver } from "@tanstack/react-query";
import { expect, test } from "vitest";
import { AGGREGATE_STALE_MS, budgetQueryDefaults, refreshBudgetQueries } from "./queryPolicy";

test("при повторном входе в журнал справочники не читаются до изменения бюджета или истечения срока", async () => {
  const client = new QueryClient({ defaultOptions: budgetQueryDefaults });
  try {
    for (const queryKey of [
      ["categories", true], ["categories", false], ["monthOf", "2026-12-22"], ["events"],
      ["events", "on", "2026-12-22"], ["tags"], ["views", "transactions"],
    ]) {
      let calls = 0;
      const options = { queryKey, queryFn: async () => ++calls };
      expect(await client.fetchQuery(options)).toBe(1);
      expect(await client.fetchQuery(options)).toBe(1);
      await client.invalidateQueries({ queryKey: [queryKey[0]] });
      expect(await client.fetchQuery(options)).toBe(2);
      client.setQueryData(queryKey, 2, { updatedAt: Date.now() - AGGREGATE_STALE_MS - 1 });
      expect(await client.fetchQuery(options)).toBe(3);
    }
  } finally { client.clear(); }
});

test("смена бюджета, снятие маски, проверка и редактирование не получают устаревшие данные", async () => {
  const client = new QueryClient({ defaultOptions: budgetQueryDefaults });
  try {
    for (const queryKey of [
      ["settings"], ["receipt", "id"], ["categories", "rename-preview"], ["backupStatus"],
      ["vaultStatus"], ["reminders"], ["transactions", {}], ["events", "preview"], ["templates"],
    ]) {
      let calls = 0;
      const options = { queryKey, queryFn: async () => ++calls };
      await client.fetchQuery(options);
      expect(await client.fetchQuery(options)).toBe(2);
    }
    let budget = "A";
    const tags = { queryKey: ["tags"], queryFn: async () => budget };
    expect(await client.fetchQuery(tags)).toBe("A");
    client.clear();
    budget = "Б";
    expect(await client.fetchQuery(tags)).toBe("Б");
  } finally { client.clear(); }
});

test.each([true, false])("поздний ответ не подменяет справочник после восстановления, раздел открыт: %s", async active => {
  const client = new QueryClient({ defaultOptions: budgetQueryDefaults });
  let finish!: (value: string) => void;
  const previous = new Promise<string>(resolve => { finish = resolve; });
  let calls = 0;
  const options = { queryKey: ["tags"], queryFn: () => ++calls === 1 ? previous : Promise.resolve("новые") };
  const observer = new QueryObserver(client, options);
  const unsubscribe = observer.subscribe(() => {});
  try {
    if (!active) unsubscribe();
    await refreshBudgetQueries(client);
    finish("старые");
    await previous;
    expect(await client.fetchQuery(options)).toBe("новые");
    expect(calls).toBe(2);
  } finally {
    unsubscribe();
    client.clear();
  }
});

test("без сети локальная запись, её чтение и ошибка внешней службы завершаются", async () => {
  const client = new QueryClient({ defaultOptions: budgetQueryDefaults });
  const wasOnline = onlineManager.isOnline();
  onlineManager.setOnline(false);
  try {
    let balance = 20_000;
    const purchase = new MutationObserver(client, { mutationFn: async (amount: number) => { balance -= amount; } });
    await purchase.mutate(1000);
    expect(await client.fetchQuery({ queryKey: ["balance"], queryFn: async () => balance })).toBe(19_000);
    const check = new MutationObserver(client, { mutationFn: async () => { throw new Error("Нет связи"); } });
    await expect(check.mutate()).rejects.toThrow("Нет связи");
    expect(check.getCurrentResult().isPaused).toBe(false);
  } finally {
    onlineManager.setOnline(wasOnline);
    client.clear();
  }
});

test("Home remount reuses aggregates but mutations and a new date fetch fresh data", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } });
  let calls = 0;
  const options = { queryKey: ["totals", "2026-11-19"], queryFn: async () => ++calls, staleTime: AGGREGATE_STALE_MS };
  try {
    await client.fetchQuery(options);
    const observer = new QueryObserver(client, options);
    const unmount = observer.subscribe(() => {});
    expect(observer.getCurrentResult().isFetching).toBe(false);
    expect(calls).toBe(1);
    unmount();
    await client.invalidateQueries(); // Mutation while Home is not mounted.
    await client.fetchQuery(options);
    expect(calls).toBe(2);
    const stop = observer.subscribe(() => {});
    await client.invalidateQueries(); // Background event while Home is visible.
    expect(observer.getCurrentResult().data).toBe(3);
    stop();
    await client.fetchQuery({ ...options, queryKey: ["totals", "2026-11-20"] });
    expect(calls).toBe(4);
    client.setQueryData(options.queryKey, 4, { updatedAt: Date.now() - AGGREGATE_STALE_MS - 1 });
    await client.fetchQuery(options);
    expect(calls).toBe(5);
  } finally {
    client.clear();
  }
});

test.each(["forecast", "cushion", "checks", "budgetWarnings", "netWorth"])("%s dated card cache still refreshes after prefix invalidation", async (key) => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } });
  let calls = 0;
  const options = { queryKey: [key, "2026-11-20"], queryFn: async () => ++calls, staleTime: AGGREGATE_STALE_MS };
  try {
    await client.fetchQuery(options);
    await client.fetchQuery(options);
    expect(calls).toBe(1);
    await client.invalidateQueries({ queryKey: [key] });
    await client.fetchQuery(options);
    expect(calls).toBe(2);
  } finally {
    client.clear();
  }
});
