import type { DefaultOptions, QueryClient } from "@tanstack/react-query";

// Повторное открытие раздела не должно запрашивать у WebView2 те же данные.
// После записи и фоновых изменений invalidateQueries снимает ограничение сразу.
export const AGGREGATE_STALE_MS = 30_000;

// Только справочники с известной формой ключа. Например, предварительная
// проверка переименования тоже начинается с categories, но ей нужны свежие данные.
function isLookup(key: readonly unknown[]) {
  switch (key[0]) {
    case "tags":
      return key.length === 1;
    case "events":
      return key.length === 1 || (key.length === 3 && key[1] === "on" && typeof key[2] === "string");
    case "categories":
      return key.length === 2 && typeof key[1] === "boolean";
    case "views":
    case "monthOf":
      return key.length === 2 && typeof key[1] === "string";
    default:
      return false;
  }
}

// Если раздел закрыли во время чтения, поздний ответ может снять признак
// устаревания, даже когда восстановлен другой бюджет. Сначала отбрасываем
// такие ответы, затем обновляем видимые разделы и помечаем остальные.
export async function refreshBudgetQueries(client: QueryClient) {
  await client.cancelQueries({ fetchStatus: "fetching", predicate: q => isLookup(q.queryKey) });
  await client.invalidateQueries();
}

// Доступ к SQLite и файлам работает без интернета. Ошибки внешних служб
// (курсы, обновления) возвращает сама команда Tauri.
export const budgetQueryDefaults: DefaultOptions = {
  queries: {
    networkMode: "always", retry: false, refetchOnWindowFocus: false,
    staleTime: q => q.state.status === "success" && isLookup(q.queryKey) ? AGGREGATE_STALE_MS : 0,
  },
  mutations: { networkMode: "always", retry: false },
};
