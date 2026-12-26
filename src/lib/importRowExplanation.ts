import type { ImportRow } from "./api";

/** Одинаковые проблемы в файле показываем один раз. В скрытом режиме не выводим значения ячеек. */
export function importProblem(error: string, showAmounts: boolean, accountMessages: ReadonlySet<string>): string {
  // Эти сообщения ядра приводят только счёт, валюту и варианты решения.
  if (accountMessages.has(error)) return error;
  if (error === "сумма равна нулю")
    return showAmounts ? "Сумма равна нулю. Проверьте её в файле или пропустите строку."
      : "Для загрузки нужна ненулевая сумма. Проверьте файл или пропустите строку.";
  if (error.startsWith("дата «") && error.includes("формату профиля"))
    return "Дата не соответствует формату профиля CSV.";
  if (error.startsWith("дата «") || error === "не удалось прочитать дату")
    return "Не удалось прочитать дату операции. Проверьте день, месяц и год.";
  if (/^(?:не распознана сумма|сумма(?: зачисления)?) «/.test(error))
    return "Не удалось прочитать сумму. Проверьте значение и десятичный разделитель.";
  if (showAmounts) return error;
  if (error === "выберите счёт для этой выписки") return "Выберите счёт для этой выписки.";
  if (error.startsWith("сумма в ") || error.startsWith("валюта строки"))
    return "Валюта строки отличается от валюты счёта.";
  if (error.startsWith("нет счёта")) return "Счёт из файла не найден в Kazna.";
  return "Проверьте данные строки в исходном файле.";
}

export function groupImportProblems(rows: ImportRow[], showAmounts: boolean, accountMessages: ReadonlySet<string>) {
  const counts = new Map<string, number>();
  for (const { error } of rows) {
    if (!error) continue;
    const reason = importProblem(error, showAmounts, accountMessages);
    counts.set(reason, (counts.get(reason) ?? 0) + 1);
  }
  return [...counts].sort((a, b) => b[1] - a[1]);
}

export function transferPartnerLine(row: ImportRow, bankStatement: boolean): string | undefined {
  if (bankStatement && row.duplicate && row.type === "Перевод")
    return /^вторая сторона строки (\d+)$/.exec(row.category)?.[1];
}

export function changedDescription(row: ImportRow): boolean {
  return !!row.timeConflict?.existingPayees?.length;
}

/** В исходном описании банк может повторить сумму или реквизиты. */
export function statementDescription(row: ImportRow, showAmounts: boolean, previousIndex?: number): string {
  const conflict = row.timeConflict;
  if (!changedDescription(row)) return row.payee;
  if (!showAmounts) return "Описание скрыто";
  const text = previousIndex == null ? conflict?.payee : conflict?.existingPayees?.[previousIndex];
  return text?.trim() || "Без описания";
}

/** Объясняет результат предпросмотра. Решение о записи принимает ядро. */
export function importRowExplanation(row: ImportRow, bankStatement: boolean): string {
  if (row.error) return row.error;
  if (row.toTransfer) return "Существующая запись станет переводом между своими счетами.";

  const kind = row.type.toLowerCase();
  if (row.duplicate) {
    if (row.rounding) return "Покупка уже в журнале. Добавим только перевод округления.";
    const pairedLine = transferPartnerLine(row, bankStatement);
    if (pairedLine) {
      return `Вторая сторона перевода из строки №${pairedLine}. Отдельную операцию не добавим.`;
    }
    return "Распознано как повтор. Отдельную операцию не добавим.";
  }
  if (row.linkedTo) return `Свяжем с вашей записью: ${row.linkedTo}.`;
  if (changedDescription(row)) return "Совпадают счёт, дата, время и сумма. Описание отличается. Проверьте, повтор это или новая операция.";
  if (row.timeConflict) return "Время отличается на секунду. Проверьте, повтор это или новая покупка.";
  if (row.maybe > 0) {
    return `Возможные совпадения: ${row.maybe}. Выберите действие перед загрузкой.`;
  }
  if (kind === "возврат") return "Запишем как возврат покупки.";
  if (kind === "перевод") return "Запишем как перевод.";
  return "Добавим новую операцию.";
}
