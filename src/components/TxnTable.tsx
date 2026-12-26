import { useRef, useState } from "react";
import { ArrowDown, ArrowUp, Ban, ChevronDown, ChevronRight, CircleDot, CircleMinus, CopyPlus, Ellipsis, ListMinus, RotateCcw } from "lucide-react";
import { api, type BankLeg, type Txn } from "../lib/api";
import type { JournalFilter } from "../lib/journalFilters";
import { useAction } from "../lib/useAction";
import { operationInclusion } from "../lib/operationInclusion";
import { openContextMenu, type CtxItem } from "./ContextMenu";
import { formatDate } from "../lib/dates";
import { receiptTitle, rowIds, type TxnRow } from "../lib/receipt";
import { canRepeatToday, COL_LABEL, COL_SORT, COMPACT_COLS, DEFAULT_TABLE, groupRows, repeatToday, withAccountingDays, type Col, type SortBy, type TxnTableLayout } from "../lib/txnTable";
import { isRowSelected, type SelState } from "../lib/selection";
import { useUi } from "../lib/store";
import { useTableMoney } from "./Money";
import { LookMark, useCategoryMap } from "./CategoryMark";
import { lookOf } from "../lib/categoryLook";
import { ErrorText } from "./Modal";
import { FindSimilar } from "./FindSimilar";
import { canPlanRepeat, RepeatPlanDialog, useRepeatPlan } from "./TxnRepeatPlan";
import { calendarTxn } from "../lib/directDrag";
import { SpendingRuleDialog } from "./SpendingRuleDialog";

/** Выделение строк (Г1): что выделено и что делать при щелчке с клавишей. */
export interface TableSelection {
  sel: SelState;
  onToggle: (key: string, mods: { shift: boolean; ctrl: boolean }) => void;
}

const OVERVIEW_COLS: Col[] = ["date", "what", "account", "amount"];
function matchesBankScope(leg: BankLeg, view: JournalFilter) {
  return (!view.accountId || leg.accountId === view.accountId)
    && (view.bankCategory === undefined || leg.category === view.bankCategory)
    && (!view.dateFrom || leg.date >= view.dateFrom) && (!view.dateTo || leg.date <= view.dateTo);
}
function BankRowNote({ items, view }: { items: Txn[]; view: JournalFilter }) {
  const notes = new Set<string>();
  for (const txn of items) {
    for (const leg of txn.bankLegs ?? []) {
      if (!matchesBankScope(leg, view)) continue;
      const category = leg.category || "Без категории";
      const account = !view.accountId && (txn.bankLegs?.length ?? 0) > 1
        ? (leg.accountId === txn.toAccountId ? txn.toAccountName : txn.accountName) : null;
      const explicit = leg.inclusionOverride === true ? "учёт включён вручную"
        : leg.inclusionOverride === false ? "учёт выключен вручную" : null;
      const sourceRule = leg.isManual ? "нет строки выписки"
        : leg.inAnalytics === null ? "нет отметки «Учёт в аналитике»"
        : !leg.inAnalytics ? "выключен учёт в аналитике" : null;
      const purchase = leg.refundPurchaseDate ? "Возврат к покупке от " + formatDate(leg.refundPurchaseDate) : null;
      const excludedPurchase = leg.effectiveIncluded && leg.refundPurchaseIncluded === false ? "Покупка исключена из итогов" : null;
      const transfer = leg.isTransfer && view.bankWithoutTransfers ? "перевод вне итога"
        : leg.excludedByTransferSettings ? "исключён в настройках операций" : null;
      notes.add([leg.isManual ? "Вручную" : "По выписке", account, category, explicit ?? sourceRule, purchase, excludedPurchase, transfer].filter(Boolean).join(" · "));
    }
  }
  return <div className="sub" data-testid="txn-bank-note">{notes.size
    ? Array.from(notes, text => <div key={text}>{text}</div>)
    : "Вне итога · нет банковской строки в выборке"}</div>;
}

const canSetSpendingRule = (t: Txn) => t.refund ? !t.refundOf : t.type === "expense" && !t.unpairedOwnTransfer;
const ruleName = (t: Txn) => t.splitId ? "Учёт чека" : t.refund ? "Учёт возврата" : "Учёт траты";

/** Запрашиваем связь только для открытого меню, а не для всех строк журнала. */
function RepeatMenuLabel({ id }: { id: string }) {
  return useRepeatPlan(id).data ? "Открыть запланированный повтор" : "Запланировать повтор…";
}

/** Список операций; нажатие на строку открывает операцию. `draggable` — строку можно перетащить.
 *  Части разбитого чека показаны одной строкой «Ашан, 3 категории» с раскрытием. */
export function TxnTable({
  items,
  compact,
  draggable,
  selection,
  layout,
  onSort,
  partial,
  isBudgetPeriod = false,
  bankView,
  daySums,
  analytics,
}: {
  items: Txn[];
  compact?: boolean | "overview";
  draggable?: boolean;
  selection?: TableSelection;
  /** Г8: столбцы, группы и порядок; без него — как всегда. */
  layout?: TxnTableLayout;
  /** Заголовки столбцов нажимаются и сортируют. */
  onSort?: (by: SortBy) => void;
  /** Загружены не все операции по фильтру: итоги групп — только по показанным. */
  partial?: boolean;
  isBudgetPeriod?: boolean;
  bankView?: JournalFilter;
  daySums?: import("../lib/api").Sums;
  analytics?: {
    accountId?: string;
    busy: boolean;
    set: (txnId: string, included: boolean | null, focus: HTMLElement, accountId?: string) => void;
  };
}) {
  const open = useUi((s) => s.openTxnForm);
  const showTransactions = useUi((s) => s.showTransactions);
  const openDebt = useUi((s) => s.openDebt);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [similar, setSimilar] = useState<Txn | null>(null);
  const [spendingRule, setSpendingRule] = useState<Txn | null>(null);
  const [repeatSource, setRepeatSource] = useState<Txn | null>(null);
  const repeatRow = useRef<HTMLTableRowElement>(null);
  const contextRow = useRef<HTMLTableRowElement | null>(null);
  const catMap = useCategoryMap();
  const amounts = useTableMoney();
  const remove = useAction((t: Txn) => (t.splitId ? api.deleteReceipt(t.splitId) : api.deleteTransaction(t.id)));
  const setOwnTransfer = useAction(api.setUnpairedOwnTransfer, undefined, { singleSubmit: true });
  const ownTransferRow = useRef<string | null>(null);
  // Г2: правая кнопка — все действия с операцией в одном меню.
  const menuFor = (t: Txn, row: HTMLTableRowElement, wholeReceipt: boolean): CtxItem[] => {
    const items: CtxItem[] = [{ text: "Открыть", onClick: () => open({ mode: "edit", txn: t, wholeReceipt }) }];
    if ((t.type === "expense" || t.type === "income") && !t.debtId && !t.refund && !t.splitId && !t.spreadMonths && !setOwnTransfer.busy) {
      items.push({
        text: t.unpairedOwnTransfer ? (t.type === "income" ? "Считать доходом" : "Считать расходом") : "Отметить как свой перевод",
        onClick: () => {
          ownTransferRow.current = t.id;
          const container = row.closest(".card") ?? row.closest("table");
          row.focus();
          void setOwnTransfer.runAsync(t.id, !t.unpairedOwnTransfer).then(() => {
            if (row.isConnected || document.activeElement !== document.body) return;
            // Строка может перейти в другую группу или выпасть из текущего фильтра.
            const next = container?.querySelector<HTMLElement>(`[data-txn-id="${CSS.escape(t.id)}"]`)
              ?? container?.querySelector<HTMLElement>('[data-testid="txn-row"], [data-txn-focus]');
            next?.focus();
          }).catch(() => {});
        },
      });
    }
    if (canSetSpendingRule(t)) items.push({
      text: ruleName(t) + "…",
      onClick: () => setSpendingRule(t),
    });
    if (canRepeatToday(t)) items.push({ text: "Повторить сегодня", onClick: () => open(repeatToday(t)) });
    if (canPlanRepeat(t)) items.push({
      text: <RepeatMenuLabel id={t.id} />,
      onClick: () => { repeatRow.current = row; setRepeatSource(t); },
    });
    if (t.type === "expense" && !t.debtId && !t.spreadMonths && !t.refund && !t.unpairedOwnTransfer) items.push({ text: "Вернуть…", onClick: () => open({ mode: "refund", purchase: t, choosePart: wholeReceipt }) });
    if (t.payee) items.push({ text: `Все с «${t.payee}»`, onClick: () => showTransactions({ payee: t.payee! }) });
    if (t.type !== "adjustment") items.push({ text: "Найти похожие…", onClick: () => setSimilar(t) });
    // Платёж по долгу удаляется в карточке долга (ядро здесь откажет): вместо «Удалить» — «Открыть долг».
    if (t.debtId) items.push({ text: "Открыть долг", onClick: () => openDebt(t.debtId!) });
    else if (t.type !== "adjustment") items.push({ text: t.splitId ? "Удалить чек" : "Удалить", hint: "Ctrl+Z — отменить", danger: true, onClick: () => {
      const rows = Array.from(row.closest("table")?.querySelectorAll<HTMLElement>('[data-testid="txn-row"]') ?? []);
      const index = rows.indexOf(row);
      const next = rows[index + 1] ?? rows[index - 1] ?? row.closest('.card, [role="dialog"]')?.querySelector<HTMLElement>("[data-txn-focus]");
      next?.focus();
      void remove.runAsync(t).catch(() => {
        if (document.activeElement === next || document.activeElement === document.body) row.focus();
      });
    } });
    return items;
  };
  if (items.length === 0) return <p className="muted">Операций нет.</p>;
  const view = layout ?? DEFAULT_TABLE;
  // По дням дата уже в заголовке группы — в строках она не повторяется.
  const compactCols = compact === "overview" ? OVERVIEW_COLS : COMPACT_COLS;
  const cols: Col[] = compact ? compactCols : view.group === "day" ? view.cols.filter((c) => c !== "date") : view.cols;
  const loaded = groupRows(items, compact ? "none" : view.group);
  const showDays = !compact && view.group === "day" && daySums?.daily;
  // Пока идёт подгрузка, не рисуем тысячи пустых строк вместо следующей страницы.
  const groups = showDays && !partial ? withAccountingDays(loaded, Object.keys(showDays), view.sort) : loaded;
  const toggleOpen = (key: string) =>
    setExpanded((cur) => {
      const n = new Set(cur);
      if (n.has(key)) n.delete(key);
      else n.add(key);
      return n;
    });

  const renderRow = (r: TxnRow) => {
    const t = r.kind === "txn" ? r.txn : r.parts[0];
    const overviewPayee = compact === "overview" && (t.type === "expense" || t.type === "income") ? t.payee : null;
    const movable = draggable && canMove(t);
    const selected = selection ? isRowSelected(selection.sel, { key: r.key, ids: rowIds(r) }) : false;
    const isOpen = r.kind === "receipt" && expanded.has(r.key);
    const parts = r.kind === "receipt" ? r.parts : [t];
    const excluded = parts.some(p => !p.effectiveIncluded);
    const spendingLabel = r.kind === "receipt" && parts.some(p => p.effectiveIncluded) ? "Есть исключённые позиции"
      : t.type === "expense" || t.refund ? "Вне расходов" : "Вне итогов";
    const ruleTitle = ruleName(t);
    // У сторон одного перевода могут различаться категории выписки. Из
    // сектора графика меняем только ту сторону, которую показывает фильтр.
    const legs = bankView?.bankCategory !== undefined ? t.bankLegs?.filter(leg => matchesBankScope(leg, bankView)) : null;
    const side = legs?.length === 1 ? legs[0].accountId : analytics?.accountId;
    const inclusion = analytics && operationInclusion(parts, !!bankView, side);
    const toggleTitle = inclusion?.pressed === true ? "Не учитывать в аналитике" : "Учитывать в аналитике";
    const scopeHint = r.kind === "receipt" ? "Настройка действует на весь чек."
      : t.type === "transfer" ? (side ? "Настройка действует на выбранный счёт." : "Настройка действует на обе стороны перевода.") : "";
    const refundDate = bankView && t.bankLegs?.find(leg => leg.refundPurchaseDate)?.refundPurchaseDate;
    const ruleHint = refundDate ? `При включении возврат уменьшает траты за ${formatDate(refundDate)}, если покупка учтена.`
      : !bankView && t.unpairedOwnTransfer ? "В режиме «Без переводов» свои переводы исключены из итогов."
      : !bankView && (t.type === "adjustment" || (t.type === "transfer" && t.debtId)) ? "В обычном учёте Kazna это движение остатка."
      : "Даты и остатки на счетах сохраняются.";
    const actions = <button type="button" className="icon-btn txn-actions-menu" aria-label="Действия с операцией"
      aria-haspopup="menu" title="Действия с операцией · Shift+F10" data-testid="txn-actions" onClick={e => {
        const row = e.currentTarget.closest("tr");
        if (row) openContextMenu(e, menuFor(t, row, r.kind === "receipt"));
      }}><Ellipsis size={16} aria-hidden /></button>;
    const main = (
      <tr
        key={r.key}
        onClickCapture={(e) => {
          // В WebKitGTK после contextmenu бывает click с button=0 без нового
          // нажатия левой кнопки. Останавливаем его и для флажка, и для самой строки.
          if (e.detail > 0 && contextRow.current === e.currentTarget) {
            e.preventDefault();
            e.stopPropagation();
          }
        }}
        onClick={(e) => {
          // С Ctrl или Shift щелчок выделяет строку, без клавиш — открывает операцию.
          if (selection && (e.ctrlKey || e.metaKey || e.shiftKey)) return selection.onToggle(r.key, { shift: e.shiftKey, ctrl: e.ctrlKey || e.metaKey });
          e.currentTarget.focus({ preventScroll: true });
          open({ mode: "edit", txn: t, wholeReceipt: r.kind === "receipt" });
        }}
        onKeyDown={(e) => {
          if (e.target !== e.currentTarget) return;
          if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
            openContextMenu(e, menuFor(t, e.currentTarget, r.kind === "receipt"));
            return;
          }
          if (e.key !== "Enter") return;
          // В WebView2 непогашенный Enter продолжает ввод уже в открывшейся форме.
          e.preventDefault();
          if (!e.repeat && !e.nativeEvent.isComposing) open({ mode: "edit", txn: t, wholeReceipt: r.kind === "receipt" });
        }}
        onMouseDown={(e) => {
          if (e.button === 0) contextRow.current = null;
          if (selection && e.shiftKey) e.preventDefault();
        }}
        onContextMenu={(e) => {
          contextRow.current = e.currentTarget;
          openContextMenu(e, menuFor(t, e.currentTarget, r.kind === "receipt"));
        }}
        tabIndex={0}
        aria-keyshortcuts="Enter Shift+F10"
        className={["clickable", movable && "draggable", selected && "selected", r.kind === "receipt" && "receipt"].filter(Boolean).join(" ")}
        data-testid="txn-row"
        data-txn-id={t.id}
        data-receipt={r.kind === "receipt" ? r.parts.length : undefined}
        aria-selected={selection ? selected : undefined}
        {...(movable ? calendarTxn.source({ id: t.id, date: t.date }) : {})}
        title={movable ? "Перетащите на другой день, чтобы перенести" : undefined}
      >
        {selection && (
          <td className="sel" onClick={(e) => e.stopPropagation()}>
            <input
              type="checkbox"
              aria-label="Выделить операцию"
              data-testid="txn-select"
              checked={selected}
              onChange={() => {}}
              onClick={(e) => selection.onToggle(r.key, { shift: e.shiftKey, ctrl: true })}
            />
          </td>
        )}
        {cols.map((c) => {
          switch (c) {
            case "date":
              return <td key={c} className="date">{formatDate(t.date)}</td>;
            case "what":
              return (
                <td key={c}>
                  <div className="main">
                    {r.kind === "receipt" ? (
                      <>
                        <button
                          className="icon-btn small receipt-toggle"
                          aria-label={isOpen ? "Свернуть чек" : "Раскрыть чек"}
                          aria-expanded={isOpen}
                          onClick={(e) => (e.stopPropagation(), toggleOpen(r.key))}
                        >
                          {isOpen ? <ChevronDown size={14} strokeWidth={2} aria-hidden="true" /> : <ChevronRight size={14} strokeWidth={2} aria-hidden="true" />}
                        </button>
                        <span data-testid="receipt-title">{receiptTitle(r.parts)}</span>
                      </>
                    ) : (
                      <>
                        {!t.unpairedOwnTransfer && (t.type === "expense" || t.type === "income") && <LookMark look={lookOf(t.categoryId, catMap)} size={20} />}
                        {overviewPayee || describe(t)}
                      </>
                    )}
                    {selection && !bankView && !inclusion?.hasOverride && canSetSpendingRule(t) ? (
                      <button type="button" className={excluded ? "spending-action tag-chip" : "spending-action icon-btn small"} aria-label={ruleTitle} title={ruleTitle}
                        onClick={(e) => { e.stopPropagation(); setSpendingRule(t); }}>
                        {excluded ? spendingLabel : <ListMinus size={15} aria-hidden="true" />}
                      </button>
                    ) : !bankView && excluded && t.type !== "transfer" && !t.unpairedOwnTransfer && <span className="tag-chip">{spendingLabel}</span>}
                    {t.refund && (
                      <span className="event-tag" title={bankView ? "Возврат покупки" : excluded ? "Вне расходов" : t.countDate ? "Учтён в месяце покупки" : "Учтён в месяце возврата"} data-testid="txn-refund-tag">
                        возврат
                      </span>
                    )}
                    {t.spreadMonths != null && (
                      <span className="spread-tag" title={`Учитывается по месяцам: ${t.spreadMonths}`} data-testid="txn-spread">
                        ÷ {t.spreadMonths} мес.
                      </span>
                    )}
                    {t.eventName && (
                      <span className="event-tag" data-testid="txn-event">
                        {t.eventName}
                      </span>
                    )}
                    {(t.tags ?? []).map((g) => (
                      <span key={g} className="tag-chip" data-testid="txn-tag">
                        #{g}
                      </span>
                    ))}
                    {!analytics && actions}
                  </div>
                  {overviewPayee && r.kind === "txn" && <div className="sub">{describe(t)}</div>}
                  {!compact && r.kind === "txn" && subLine(t, cols) && <div className="sub">{subLine(t, cols)}</div>}
                  {!compact && r.kind === "receipt" && <div className="sub">{r.parts.map((p) => p.categoryName).join(", ")}</div>}
                  {bankView && <BankRowNote items={parts} view={bankView} />}
                  {ownTransferRow.current === t.id && <ErrorText error={setOwnTransfer.error} />}
                  {analytics && inclusion?.hasOverride && (
                    <button type="button" className="link txn-rule-reset" data-testid="txn-analytics-reset"
                      aria-label="Вернуть исходные правила учёта операции" aria-disabled={analytics.busy}
                      title={"Вернуть правила из выписки и настройки Kazna. " + scopeHint}
                      onClick={event => {
                        event.stopPropagation();
                        if (analytics.busy || event.detail > 1) return;
                        const button = event.currentTarget.closest("tr")?.querySelector<HTMLElement>('[data-testid="txn-analytics-toggle"]');
                        if (button) { button.focus(); analytics.set(t.id, null, button, side); }
                      }}><RotateCcw size={12} aria-hidden="true" /> По умолчанию</button>
                  )}
                </td>
              );
            case "payee":
              return <td key={c} className="sub" data-col="payee">{t.payee}</td>;
            case "note":
              return <td key={c} className="sub" data-col="note">{t.note}</td>;
            case "account":
              return <td key={c} className="sub">{t.type === "transfer" ? `${t.accountName} → ${t.toAccountName}` : t.accountName}
                {t.unpairedOwnTransfer && <div className="hint">{t.type === "income" ? "Зачисление" : "Списание"} · второй счёт не указан</div>}
              </td>;
            case "amount":
              return (
                <td key={c} className="num">
                  {r.kind === "txn" && t.countedShare && <div className="sub">Списано со счёта</div>}
                  {r.kind === "receipt" ? <>
                    {amounts.money({ amount: -r.total, symbol: t.currencySymbol, currencyCode: t.currencyCode, minorUnits: t.minorUnits, signed: true })}
                    {r.parts.some((p) => p.countedShare) && <div className="sub">Доли периода — внутри чека</div>}
                  </> : <>{renderAmount(t, amounts)}{renderPeriodShare(t, isBudgetPeriod, amounts)}</>}
                </td>
              );
          }
        })}
        {analytics && inclusion && <td className="txn-menu-cell">
          {canRepeatToday(t) && <button type="button" className="icon-btn txn-repeat-today" data-testid="txn-repeat-today"
            title="Повторить сегодня" aria-label="Повторить сегодня" aria-haspopup="dialog"
            onClick={event => {
              event.stopPropagation();
              if (!useUi.getState().txnForm) open(repeatToday(t));
            }}><CopyPlus size={16} aria-hidden /></button>}
          {actions}
        </td>}
        {analytics && inclusion && <td className="txn-inclusion-cell">
          <button type="button" className="icon-btn txn-inclusion" data-testid="txn-analytics-toggle"
            aria-label="Учитывать операцию в аналитике" aria-pressed={inclusion.pressed}
            aria-disabled={analytics.busy || !inclusion.available}
            title={[toggleTitle + ".", scopeHint, ruleHint].filter(Boolean).join(" ")}
            onKeyDown={event => { if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault(); }}
            onClick={event => {
              event.stopPropagation();
              if (!analytics.busy && inclusion.available && event.detail <= 1) analytics.set(t.id, inclusion.pressed !== true, event.currentTarget, side);
            }}>
            {inclusion.pressed === "mixed" ? <CircleMinus aria-hidden="true" size={17} /> :
              inclusion.pressed ? <CircleDot aria-hidden="true" size={17} /> : <Ban aria-hidden="true" size={17} />}
          </button>
        </td>}
      </tr>
    );
    if (!isOpen || r.kind !== "receipt") return main;
    return [
      main,
      ...r.parts.map((p) => (
        <tr key={`${r.key}-${p.id}`} className={selected ? "receipt-part clickable selected" : "receipt-part clickable"} data-testid="receipt-part"
          tabIndex={-1} onClick={event => {
            event.currentTarget.focus({ preventScroll: true });
            open({ mode: "edit", txn: p });
          }}>
          {selection && <td className="sel" />}
          {cols.map((c) =>
            c === "what" ? (
              <td key={c}>
                <div className="main">
                  <LookMark look={lookOf(p.categoryId, catMap)} size={20} />
                  <button type="button" className="link" onClick={(e) => { e.stopPropagation(); open({ mode: "edit", txn: p }); }}>{p.categoryName}</button>
                  {!bankView && !p.effectiveIncluded && <span className="tag-chip">Вне расходов</span>}
                </div>
                {!compact && p.note && p.note !== t.note && <div className="sub">{p.note}</div>}
              </td>
            ) : c === "amount" ? (
              <td key={c} className="num">
                {amounts.money({ amount: -p.amount, symbol: p.currencySymbol, currencyCode: p.currencyCode, minorUnits: p.minorUnits, signed: true })}
                {renderPeriodShare(p, isBudgetPeriod, amounts)}
              </td>
            ) : (
              <td key={c} />
            ),
          )}
          {analytics && <td colSpan={2} />}
        </tr>
      )),
    ];
  };

  return (
    <>
      {/* Отказ удаления из меню правой кнопки виден, а не теряется молча. */}
      <ErrorText error={remove.error} />
      {!cols.includes("what") && <ErrorText error={setOwnTransfer.error} />}
      {spendingRule && <SpendingRuleDialog target={{ txn: spendingRule }} categories={catMap} onClose={() => setSpendingRule(null)} />}
      {similar && <FindSimilar txn={similar} onClose={() => setSimilar(null)}
        renderRows={rows => <TxnTable items={rows} compact />} />}
      {repeatSource && <RepeatPlanDialog source={repeatSource} onClose={() => {
        setRepeatSource(null);
        repeatRow.current?.focus();
      }} />}
      <table className={selection ? "table txn-table selectable" : "table txn-table"}>
        {/* В WebView2 каждый новый thead оставлял MediaQuerySet до закрытия страницы.
            Отдельная группа со scope=col сохраняет заголовки и сортировку. */}
        {onSort && !compact && (
          <tbody className="txn-head">
            <tr>
              {selection && <th scope="col" className="sel" aria-label="Выделение" />}
              {cols.map((c) => {
                const by = COL_SORT[c];
                const on = by !== null && view.sort.by === by;
                const label = COL_LABEL[c];
                return (
                  <th key={c} scope="col" className={c === "amount" ? "num" : c === "date" ? "date" : undefined} aria-sort={on ? (view.sort.desc ? "descending" : "ascending") : undefined}>
                    {by ? (
                      <button type="button" className={on ? "th-sort active" : "th-sort"} data-sort={by} onClick={() => onSort(by)} title="Сортировать по этому столбцу">
                        {label}
                        {on && (view.sort.desc ? <ArrowDown size={12} aria-hidden /> : <ArrowUp size={12} aria-hidden />)}
                      </button>
                    ) : (
                      label
                    )}
                  </th>
                );
              })}
              {analytics && <th scope="col" className="txn-menu-cell"><span className="sr-only">Действия</span></th>}
              {analytics && <th scope="col" className="txn-inclusion-cell">Учёт</th>}
            </tr>
          </tbody>
        )}
        {groups.map((g) => (
          <tbody key={g.key} data-testid={g.label ? "txn-group" : undefined}>
            {g.label && (
              <tr className="group-row">
                <td className={view.group === "day" ? "txn-day-heading" : undefined} colSpan={cols.length + (selection ? 1 : 0) + (analytics ? 2 : 0)}>
                  <span className="group-label" data-testid="txn-group-label">
                    {view.group === "category" && <LookMark look={lookOf(g.key, catMap)} size={20} />}
                    {g.label}
                  </span>
                  <span className="muted group-count">{g.rows.length || "Дата учёта · операция в журнале за другой день"}</span>
                  {view.group === "day" && daySums?.daily && (
                    <span className="group-total" data-testid="txn-day-net" title="Разница доходов и расходов за день по выбранным условиям">
                      {daySums.daily[g.key]?.missingRate && <span className="warn">Нет курса · </span>}
                      {amounts.baseMoney({ amount: daySums.daily[g.key]?.total ?? 0, currencyCode: daySums.baseCurrency, signed: true })}
                    </span>
                  )}
                  {view.group !== "day" && !bankView && g.total && g.total.amount !== 0 && (
                    <span className="group-total" title={partial ? "Итог загруженных операций без своих переводов. «Показать ещё» загрузит остальные." : "Итог группы по операциям целиком, без своих переводов."}>
                      {g.rows.some((r) => r.kind === "txn" ? r.txn.countedShare : r.parts.some((p) => p.countedShare)) && "По операциям целиком · "}
                      {partial && <span className="muted group-partial">по загруженным </span>}
                      {amounts.money({ ...g.total, signed: true })}
                    </span>
                  )}
                </td>
              </tr>
            )}
            {g.rows.map(renderRow)}
          </tbody>
        ))}
      </table>
    </>
  );
}

const canMove = (t: Txn) => !t.debtId && t.type !== "adjustment";

/** Строка под категорией: получатель и комментарий, если у них нет своего столбца. */
function subLine(t: Txn, cols: Col[]): string {
  return [!cols.includes("payee") && t.payee, !cols.includes("note") && t.note].filter(Boolean).join(" · ");
}

function describe(t: Txn): string {
  if (t.unpairedOwnTransfer) return "Свой перевод";
  switch (t.type) {
    case "transfer":
      return "Перевод";
    case "adjustment":
      return "Корректировка";
    default:
      return t.categoryName ?? "";
  }
}

type TableMoney = ReturnType<typeof useTableMoney>;

function renderPeriodShare(t: Txn, isBudget: boolean, { money, baseMoney }: TableMoney) {
  const share = t.countedShare;
  if (!share || !t.effectiveIncluded) return null;
  return <div className="sub" data-testid={isBudget ? "txn-budget-share" : "txn-period-share"}>
    {isBudget ? "В бюджете за период" : "Учтено за период"} · {baseMoney({ amount: share.budgetAmount, currencyCode: share.budgetCurrency })}
    {share.budgetCurrency !== t.currencyCode && <> (доля покупки · {money({ amount: share.amount, symbol: t.currencySymbol, currencyCode: t.currencyCode, minorUnits: t.minorUnits })})</>}
    {share.missingRate && <div className="warn">Доли без курса не вошли</div>}
  </div>;
}

function renderAmount(t: Txn, { money }: TableMoney) {
  if (t.type === "transfer") {
    // У JPY и CNY один знак, но разная точность.
    const same = t.toCurrencySymbol === t.currencySymbol && (t.toMinorUnits ?? t.minorUnits) === t.minorUnits;
    return (
      <span className="transfer">
        {money({ amount: t.amount, symbol: t.currencySymbol, currencyCode: t.currencyCode, minorUnits: t.minorUnits })}
        {!same && t.toAmount != null && (
          <>
            {" → "}
            {money({ amount: t.toAmount, symbol: t.toCurrencySymbol ?? "", minorUnits: t.toMinorUnits ?? 2 })}
          </>
        )}
      </span>
    );
  }
  const signed = t.type === "expense" ? -t.amount : t.amount;
  return money({ amount: signed, symbol: t.currencySymbol, currencyCode: t.currencyCode, minorUnits: t.minorUnits, signed: true, className: signed > 0 ? "plus" : "" });
}
