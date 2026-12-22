// При замене выписки диалог создаётся заново. Предыдущий расчёт может ещё
// держать временную копию всей базы. Очередь общая для окна, не для диалога.
let pending = Promise.resolve();

export function queueImportImpact<T>(current: () => boolean, estimate: () => Promise<T>) {
  const task = pending.then(() => current() ? estimate() : undefined);
  pending = task.then(() => {}, () => {});
  return task;
}
