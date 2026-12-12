import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement, type SetStateAction } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { api } from "../lib/api";
import { NotesBlock } from "./Notes";

// В серверном рендере React не меняет состояние после отправки формы.
// Подставляем только черновик. Обработчики, useAction и очередь запросов настоящие.
type Draft = { body: string };
const field = vi.hoisted(() => ({ current: { body: "" } }));
vi.mock("react", async original => {
  const react = await original<typeof import("react")>();
  return {
    ...react,
    useState(initial: unknown) {
      if (initial && typeof initial === "object" && "body" in initial) {
        return [field.current, (next: SetStateAction<Draft>) => {
          field.current = typeof next === "function" ? next(field.current) : next;
        }];
      }
      return react.useState(initial);
    },
  };
});

it.each([null, "Следующая", "Первая"])("двойной Enter создаёт одну заметку и сохраняет новую редакцию %s", async next => {
  const client = new QueryClient();
  vi.stubGlobal("window", { setTimeout, clearTimeout });
  let finish!: (id: string) => void;
  const save = vi.spyOn(api, "createNote").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  field.current = { body: "Первая" };
  let enter!: (repeat?: boolean) => void;
  let edit!: (value: string) => void;
  function Capture() {
    const block = NotesBlock({ filter: { debtId: "debt" }, initial: { debtId: "debt" } });
    const add = block.props.children.find((item: ReactElement<{ className?: string }>) => item.props.className === "note-add");
    const input = add.props.children[0].props;
    enter = (repeat = false) => input.onKeyDown({ key: "Enter", repeat, nativeEvent: {}, preventDefault() {}, stopPropagation() {} });
    edit = value => input.onChange({ target: { value } });
    return block;
  }
  try {
    renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(Capture)));
    enter(true);
    expect(client.isMutating()).toBe(0);
    enter();
    enter();
    await vi.waitFor(() => expect(save).toHaveBeenCalledOnce());
    if (next !== null) edit(next);
    finish("created");
    await vi.waitFor(() => expect(client.isMutating()).toBe(0));
    expect(save).toHaveBeenCalledExactlyOnceWith({ body: "Первая", debtId: "debt", date: null });
    expect(field.current.body).toBe(next ?? "");
  } finally {
    save.mockRestore();
    client.clear();
    vi.unstubAllGlobals();
  }
});
