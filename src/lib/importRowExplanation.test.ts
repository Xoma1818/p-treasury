import { describe, expect, it } from "vitest";
import type { ImportRow } from "./api";
import { groupImportProblems, importRowExplanation, transferPartnerLine } from "./importRowExplanation";

function row(fields: Partial<ImportRow> = {}): ImportRow {
  return {
    line: 2,
    date: "2026-11-18",
    type: "Расход",
    account: "Карта",
    amount: "1000",
    category: "Продукты",
    payee: "Магазин",
    error: null,
    duplicate: false,
    linkedTo: null,
    maybe: 0,
    toTransfer: false,
    ...fields,
  };
}

describe("пояснения в предпросмотре импорта", () => {
  it("различает повтор и вторую сторону банковского перевода", () => {
    const secondSide = row({
      duplicate: true,
      type: "Перевод",
      category: "вторая сторона строки 3",
    });

    expect(importRowExplanation(secondSide, true)).toContain("из строки №3");
    expect(transferPartnerLine(secondSide, true)).toBe("3");
    expect(transferPartnerLine(row({ duplicate: true }), true)).toBeUndefined();
    expect(importRowExplanation(row({ duplicate: true, rounding: "8,50" }), true))
      .toBe("Покупка уже в журнале. Добавим только перевод округления.");
    expect(importRowExplanation(secondSide, true)).toContain("операцию не добавим");
    expect(importRowExplanation(secondSide, false)).toContain("Распознано как повтор");
    expect(importRowExplanation(row({ duplicate: true, type: "Возврат" }), true))
      .toContain("операцию не добавим");
  });

  it("объединяет ошибки по причине и сохраняет подсказку о закрытом счёте при скрытии сумм", () => {
    const archived = "связанный счёт «Учебная карта» в архиве";
    const errors = ["сумма «123456,78x»", "сумма «55x»", archived, "значение 987654,32", null].map(error => row({ error }));
    const groups = groupImportProblems(errors, false, new Set([archived]));
    expect(groups).toEqual([
      ["Не удалось прочитать сумму. Проверьте значение и десятичный разделитель.", 2],
      [archived, 1],
      ["Проверьте данные строки в исходном файле.", 1],
    ]);
  });

  it("показывает связанную запись только когда её нашло ядро", () => {
    expect(importRowExplanation(row({ linkedTo: "19.10 · Питание" }), true))
      .toContain("19.10 · Питание");
    expect(importRowExplanation(row({ maybe: 2 }), true)).toContain("Возможные совпадения: 2");
    expect(importRowExplanation(row({ type: "возврат" }), false))
      .toBe("Запишем как возврат покупки.");
  });
});
