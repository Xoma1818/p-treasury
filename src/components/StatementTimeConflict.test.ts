import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import type { BankImportDecision, ImportRow, MatchSide } from "../lib/api";
import { importRowExplanation, statementDescription } from "../lib/importRowExplanation";
import { StatementRowReview } from "./StatementRowReview";

vi.mock("./Modal", () => ({ Modal: ({ children }: { children: ReactNode }) => children }));

const conflict = {
  incomingStamp: "2026-10-12T10:01:00", existingStamp: "2026-10-12T10:00:59", payee: "Учебный магазин",
};
const row: ImportRow = {
  line: 4, date: "2026-10-12", type: "Расход", account: "Учебная карта", amount: "765,43",
  category: "Питание", payee: "Имя после правила", sourceNote: "Заметка 765,43",
  error: null, duplicate: false, linkedTo: null, maybe: 1, toTransfer: false, timeConflict: conflict,
};

function render(input: ImportRow, showAmounts: boolean, initial?: BankImportDecision) {
  return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() },
    createElement(StatementRowReview, {
      row: input, showAmounts, choice: initial, onChoose: vi.fn(), bank: true, currencySymbol: "₽", impact: null,
      matches: [{ id: "old" } as MatchSide], used: new Set<string>(), hasNext: false,
      onBack: vi.fn(), onAccept: vi.fn(),
    })));
}

it("показывает оба времени и исходное описание, требует явного выбора без привязки", () => {
  expect(importRowExplanation(row, true)).toContain("на секунду");
  const html = render(row, true);
  expect(html).toMatch(/В новой выписке.*10:01:00.*В прошлой выписке.*10:00:59/);
  for (const text of ["Учебная карта", "Учебный магазин", "−765,43 ₽"]) {
    expect(html.split(text)).toHaveLength(3);
  }
  expect(html).toContain("Добавить как новую покупку");
  expect(html).toContain("Пропустить как повтор");
  expect(html).not.toMatch(/Связать с записью|checked=|Имя после правила|ближайшие варианты/);
  expect(html).toMatch(/disabled="">К итогу/);
  expect(render(row, true, { action: "link", transactionId: "old" })).toMatch(/disabled="">К итогу/);
});

it("показывает все прежние покупки и скрывает цену, округление и заметку при повторном выборе", () => {
  const input = {
    ...row, maybe: 2, rounding: "34,57",
    timeConflict: { ...conflict, existingStamps: [conflict.existingStamp, "2026-10-12T10:01:01"] },
  };
  for (const action of ["add", "skip"] as const) {
    const html = render(input, false, { action });
    expect(html).toContain("10:00:59");
    expect(html).toContain("10:01:01");
    expect(html).not.toMatch(/765|34,57|Заметка|₽|disabled=""/);
    expect(html).toContain("Сумма скрыта");
    expect(html).toContain(action === "add" ? "Добавим покупку и перевод" : "Сохраним прежнюю покупку");
  }
});

it("различает описания перевода с одинаковыми временем и суммой, не предлагает привязку", () => {
  const transfer: ImportRow = {
    ...row, type: "Перевод", category: "Переводы", maybe: 2,
    timeConflict: {
      ...conflict, incomingStamp: conflict.existingStamp,
      existingStamps: [conflict.existingStamp, conflict.existingStamp],
      existingPayees: ["Перевод себе", "Пополнение счёта"], payee: "На свою карту",
    },
  };
  expect(importRowExplanation(transfer, true)).toContain("Описание отличается");
  expect(statementDescription(transfer, true)).toBe("На свою карту");
  const html = render(transfer, true);
  expect(html).toMatch(/На свою карту.*Операция 1.*Перевод себе.*Операция 2.*Пополнение счёта/);
  expect(html.match(/10:00:59<\/time>/g)).toHaveLength(3);
  expect(html.match(/765,43 ₽/g)).toHaveLength(3);
  expect(html).toContain("Добавить как новую операцию");
  expect(html).toContain("Пропустить как повтор");
  expect(html).not.toMatch(/покупк|секунд|Связать с записью|Имя после правила|rememberSkip|checked=/i);
  expect(html).toMatch(/disabled="">К итогу/);
  expect(render(transfer, true, { action: "skip" })).toContain("Журнал и остаток не изменятся");
  expect(render(transfer, true, { action: "rememberSkip" })).toMatch(/disabled="">К итогу/);
});

it("разрешает запомнить пропуск по признаку ядра и скрывает исходные описания с суммами", () => {
  const input: ImportRow = {
    ...row, timeConflict: {
      ...conflict, canRemember: true, existingStamp: conflict.incomingStamp,
      existingPayees: ["Старое 765,43"], payee: "Новое 765,43",
    },
  };
  expect(render(input, true)).toMatch(/Новое 765,43.*Старое 765,43/);
  const html = render(input, false, { action: "rememberSkip" });
  expect(html).toContain("Пропустить и запомнить для этого файла");
  expect(html).toContain("Повтор не изменит остаток");
  expect(html).toContain("Сумма скрыта");
  expect(html).not.toMatch(/765|₽|Заметка|Новое|Старое|Имя после правила|секунд|disabled=""/);
  expect(statementDescription(input, false)).toBe("Описание скрыто");
  const shifted = { ...row, timeConflict: { ...conflict, existingPayees: [] } };
  expect(importRowExplanation(shifted, true)).toContain("на секунду");
  expect(render(shifted, true)).toContain("Это повтор или новая покупка?");
});
