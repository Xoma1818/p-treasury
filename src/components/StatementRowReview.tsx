import { useEffect, useRef, useState, type ReactNode } from "react";
import type { BankImportDecision, ImportRow, MatchSide } from "../lib/api";
import { formatDate } from "../lib/dates";
import { HIDDEN_AMOUNT } from "../lib/money";
import { useCurrencies } from "../lib/queries";
import { Modal } from "./Modal";
import { Money } from "./Money";

interface Props {
  impact: ReactNode;
  row: ImportRow;
  currencySymbol?: string;
  matches: MatchSide[];
  bank: boolean;
  showAmounts: boolean;
  used: Set<string>;
  initial?: BankImportDecision;
  hasNext: boolean;
  onBack: () => void;
  onAccept: (decision: BankImportDecision) => void;
}

export function validStatementChoice(choice: BankImportDecision | undefined, matches: MatchSide[], used: Set<string>, canLink: boolean) {
  if (choice?.action !== "link") return choice;
  const side = matches.find((s) => s.id === choice.transactionId);
  return canLink && side && !side.linkBlockedReason && !used.has(side.id) ? choice : undefined;
}

function decisionSummary(row: ImportRow, decision: BankImportDecision, balanceChange: string) {
  if (decision.action === "rememberSkip") return "Повтор не изменит остаток. При следующей загрузке того же файла выбор можно пересмотреть.";
  if (decision.action === "skip") return row.timeConflict
    ? "Сохраним прежнюю покупку без изменений. Эту строку пропустим в текущей загрузке."
    : "Эта строка не изменит учёт.";
  if (decision.action === "link") return row.rounding
    ? "Свяжем с проведённой операцией и добавим перевод округления. Изменения будут видны в итоге по файлу."
    : "Строка подтвердит проведённую операцию. Остаток сохранится.";
  if (row.rounding) return "Добавим покупку и перевод округления в Инвесткопилку.";
  return `По этой строке будет добавлена одна операция.${balanceChange}`;
}

function statementTime(stamp: string) {
  return <>{formatDate(stamp.slice(0, 10))} <strong><time dateTime={stamp}>{stamp.slice(11)}</time></strong></>;
}

export function StatementRowReview({ row, currencySymbol, matches, bank, showAmounts, used, initial, hasNext, onBack, onAccept, impact }: Props) {
  const [choice, setDecision] = useState(initial);
  const currencies = useCurrencies().data;
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => { heading.current?.focus(); }, []);
  const sign = row.type === "Расход" ? "−" : row.type === "Доход" ? "+" : "";
  const fullTransfer = bank && row.type === "Перевод";
  const conflict = row.timeConflict;
  const canLink = bank && !fullTransfer && !conflict;
  const decision = validStatementChoice(choice, matches, used, canLink);
  const hiddenMoney = <><span aria-hidden="true">{HIDDEN_AMOUNT}</span><span className="sr-only">Сумма скрыта</span></>;
  const amount = sign ? sign + row.amount.replace(/^[+−-]/, "") : row.amount;
  const shownAmount = showAmounts ? `${amount} ${currencySymbol ?? ""}`.trim() : hiddenMoney;
  const balanceChange = sign && currencySymbol && !row.toTransfer && !row.rounding
    ? ` Изменение остатка: ${showAmounts ? `${amount} ${currencySymbol}` : HIDDEN_AMOUNT}.`
    : "";

  return (
    <Modal title="Разбор строки выписки" wide onClose={onBack}>
      <div className="statement-review">
        <header className="statement-review-entry">
          <div>
            <span className="muted small">{conflict && "В новой выписке · "}Строка {row.line} · {row.unpairedOwnTransfer ? "Свой перевод" : row.type}</span>
            <h3 ref={heading} tabIndex={-1}>{conflict?.payee || row.payee || row.category || row.type}</h3>
            <div>{conflict ? statementTime(conflict.incomingStamp) : formatDate(row.date)} · {row.account}</div>
            {showAmounts && row.sourceNote && <div className="hint">{row.sourceNote}</div>}
          </div>
          <strong className="statement-review-amount">{shownAmount}</strong>
        </header>
        {conflict && (conflict.existingStamps ?? [conflict.existingStamp]).map((stamp, index, list) => (
          <div className="statement-review-entry" key={index} data-testid="statement-previous">
            <div>
              <span className="muted small">В прошлой выписке{list.length > 1 && ` · Покупка ${index + 1}`}</span>
              <h3>{conflict.payee}</h3>
              <div>{statementTime(stamp)} · {row.account}</div>
            </div>
            <strong className="statement-review-amount">{shownAmount}</strong>
          </div>
        ))}
        <fieldset>
          <legend>{conflict ? "Это повтор или новая покупка?" : "Как учесть строку?"}</legend>
          <p className="hint">{conflict
            ? "Счёт, дата, сумма и описание совпадают. Время отличается на одну секунду."
            : fullTransfer
            ? "Совпали оба счёта, направление и суммы перевода, но отличаются даты. Если это тот же перевод, пропустите строку."
            : bank ? "Совпали счёт и сумма операции или её стороны. Сравните даты и получателей." : "Совпали счёт, дата и сумма."}</p>
          {conflict && row.rounding && <p className="hint">
            Округление в Инвесткопилку {showAmounts ? `${row.rounding} ${currencySymbol ?? ""}`.trim() : hiddenMoney} добавим только вместе с новой покупкой.
          </p>}
          {!conflict && matches.map((s, index) => {
            const credit = s.type === "transfer" && s.toAccountId === row.accountId && s.toAmount != null && !!s.toCurrency;
            const code = (credit ? s.toCurrency : null) ?? s.currency;
            const shown = (credit ? s.toAmount : null) ?? (s.type === "income" ? s.amount : -s.amount);
            const currency = currencies?.find((c) => c.code === code);
            const taken = canLink && used.has(s.id);
            const linkable = canLink && !s.linkBlockedReason;
            const Option = linkable ? "label" : "div";
            return (
              <Option className="statement-review-option" key={s.id}>
                {linkable && <input type="radio" name="statement-choice" value={`link:${s.id}`}
                  checked={decision?.action === "link" && decision.transactionId === s.id} disabled={taken}
                  onChange={() => setDecision({ action: "link", transactionId: s.id })} />}
                <span className="statement-review-description">
                  <strong>{linkable ? `Связать с записью ${index + 1}` : `Запись ${index + 1}`} · {s.payee || s.category || s.account}</strong>
                  <span>{formatDate(s.date)} · {s.account}{s.toAccount && ` → ${s.toAccount}`}</span>
                  {s.unpairedOwnTransfer && <span className="hint">Свой перевод без второго счёта</span>}
                  {s.linkBlockedReason && <span className="hint">{s.linkBlockedReason}</span>}
                  {s.category && <span className="hint">{s.category}</span>}
                  {showAmounts && s.note && <span className="hint">{s.note}</span>}
                  {s.parts > 0 && <span className="hint">Частей чека: {s.parts}</span>}
                  {taken && <span className="hint">Уже выбрано для другой строки</span>}
                </span>
                <span className="statement-review-amount">{s.type === "transfer" && <span className="hint">{credit ? `Зачисление · ${s.toAccount}` : `Списание · ${s.account}`} </span>}{showAmounts
                  ? <Money amount={shown} symbol={currency?.symbol ?? code} minorUnits={currency?.minorUnits} signed />
                  : hiddenMoney}</span>
              </Option>
            );
          })}
          {!conflict && row.maybe > matches.length && <p className="hint">Показаны ближайшие варианты. Если нужной записи здесь нет, строку можно пропустить.</p>}
          <label className="statement-review-option">
            <input type="radio" name="statement-choice" value="add" checked={decision?.action === "add"} onChange={() => setDecision({ action: "add" })} />
            <span>{conflict ? "Добавить как новую покупку" : "Добавить отдельную операцию"}</span>
          </label>
          <label className="statement-review-option">
            <input type="radio" name="statement-choice" value="skip" checked={decision?.action === "skip"} onChange={() => setDecision({ action: "skip" })} />
            <span>{conflict ? "Пропустить как повтор" : "Пропустить в этой загрузке"}</span>
          </label>
          {conflict?.canRemember && <label className="statement-review-option">
            <input type="radio" name="statement-choice" value="rememberSkip" checked={decision?.action === "rememberSkip"}
              onChange={() => setDecision({ action: "rememberSkip" })} />
            <span>Пропустить и запомнить для этого файла</span>
          </label>}
        </fieldset>
        {impact}
        {decision && <p className="hint" role="status">{decisionSummary(row, decision, balanceChange)}</p>}
        <div className="actions">
          <button type="button" className="btn" onClick={onBack}>Назад</button>
          <button type="button" className="btn primary" disabled={!decision} onClick={() => decision && onAccept(decision)}>
            {hasNext ? "К следующей строке" : "К итогу"}
          </button>
        </div>
      </div>
    </Modal>
  );
}
