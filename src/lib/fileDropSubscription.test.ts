import { PhysicalPosition } from "@tauri-apps/api/dpi";
import type { DragDropEvent, Webview } from "@tauri-apps/api/webview";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const { listen } = vi.hoisted(() => ({ listen: vi.fn<Webview["onDragDropEvent"]>() }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: listen }) }));

const position = new PhysicalPosition(10, 20);
const paths = ["budget.csv"];
function emit(payload: DragDropEvent, attempt = 0) {
  listen.mock.calls[attempt][0]({ event: "tauri://drag-" + payload.type, id: 1, payload });
}

beforeEach(() => {
  vi.resetModules(); // отдельный документ
  vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
  listen.mockReset().mockResolvedValue(vi.fn());
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("быстрые возвраты в журнал используют одну подписку, даже пока она подключается", async () => {
  const { onFileDrop } = await import("./fileDrop");
  let connect!: (off: () => void) => void;
  listen.mockImplementationOnce(() => new Promise(resolve => { connect = resolve; }));
  const off = vi.fn();
  const previous = vi.fn();
  const current = vi.fn();
  onFileDrop(previous)();
  const stop = onFileDrop(current);
  connect(off);
  await Promise.resolve();
  emit({ type: "enter", paths, position });
  emit({ type: "over", position });
  emit({ type: "leave" });
  emit({ type: "drop", paths, position });
  stop();
  for (let i = 0; i < 100; ++i) onFileDrop(previous)();
  emit({ type: "drop", paths, position });
  expect(current.mock.calls).toEqual([["over"], ["over"], ["leave"], [{ paths }]]);
  expect(previous).not.toHaveBeenCalled();
  expect(listen).toHaveBeenCalledOnce();
  expect(off).not.toHaveBeenCalled();
});

it("подписка, заменённая в процессе обработки, получит только следующее событие", async () => {
  const { onFileDrop } = await import("./fileDrop");
  const handler = vi.fn();
  const first = onFileDrop(() => {
    first();
    stop();
    onFileDrop(handler);
    stop();
  });
  const stop = onFileDrop(handler);
  emit({ type: "drop", paths, position });
  emit({ type: "leave" });
  expect(handler.mock.calls).toEqual([["leave"]]);
});

it("ошибки обработчиков не мешают остальным подписчикам", async () => {
  const { onFileDrop } = await import("./fileDrop");
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const handler = vi.fn();
  onFileDrop(() => { throw new Error(); });
  onFileDrop(async () => { throw new Error(); });
  onFileDrop(handler);
  emit({ type: "drop", paths, position });
  await Promise.resolve();
  expect(handler).toHaveBeenCalledWith({ paths });
  expect(warn).toHaveBeenCalledTimes(2);
});

it("после ошибки подключения повторяет попытку и игнорирует частичную подписку", async () => {
  const { onFileDrop } = await import("./fileDrop");
  vi.spyOn(console, "warn").mockImplementation(() => {});
  listen.mockRejectedValueOnce(new Error());
  const handler = vi.fn();
  onFileDrop(handler)();
  await Promise.resolve();
  onFileDrop(handler);
  expect(listen).toHaveBeenCalledTimes(2);
  emit({ type: "enter", paths, position }, 0);
  emit({ type: "enter", paths, position }, 1);
  expect(handler.mock.calls).toEqual([["over"]]);
});

it("вне Tauri не подключает события", async () => {
  vi.stubGlobal("window", {});
  const { onFileDrop } = await import("./fileDrop");
  onFileDrop(vi.fn())();
  expect(listen).not.toHaveBeenCalled();
});
