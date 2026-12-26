import { useQuery } from "@tanstack/react-query";
import { newTxnDate, preferredAccount, rememberTxnDate, savedForm } from "../lib/txnFormPrefs";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { api, type Template, type TxnExtra, type TxnInput, type TxnType } from "../lib/api";
import { monthTitle, shiftMonth, today } from "../lib/dates";
import { receiptProblem, receiptRemainder, spreadParts } from "../lib/receipt";
import { amountToInput, formatAmount, HIDDEN_AMOUNT, parseAmount } from "../lib/money";
import { transferAmounts } from "../lib/transferAmounts";
import { useAccounts, useCategories } from "../lib/queries";
import { useUi, type TxnFormState } from "../lib/store";
import { useAction } from "../lib/useAction";
import { useFormWrite } from "../lib/useFormWrite";
import { AccountSelect, AmountInput, amountText, CategorySelect, Field } from "./Fields";
import { FormAmountsToggle, useFormAmounts } from "./FormAmounts";
import { PendingStatus } from "./PendingStatus";
import { NotesBlock } from "./Notes";
import { TemplateButtons, useTemplates } from "./Templates";
import { ErrorText, Modal } from "./Modal";
import { SimilarTxns } from "./SimilarTxns";
import { captureTxnFocus, savedTxnOpen } from "../lib/txnOpen";
import { Hint } from "./Hint";
import { RefundDialog } from "./RefundDialog";
import { TagInput } from "./TagInput";
import { TxnHistory } from "./TxnHistory";
import { canPlanRepeat, RepeatPlanDialog, useRepeatPlan } from "./TxnRepeatPlan";
import "./txnPanel.css";

const TABS: [TxnType, string][] = [
  ["expense", "Расход"],
  ["income", "Доход"],
  ["transfer", "Перевод"],
];

/** Диалог «Новая операция» / «Операция» (Ctrl+N открывает расход). */
export function TxnForm() {
  const state = useUi((s) => s.txnForm);
  if (!state) return null;
  // Сверка и расшифровки могут жить в собственных порталах. Новая форма
  // последняя и в порядке отрисовки, и для обработчиков Escape и Tab.
  return createPortal(<div className="layout txn-layer"><TxnSession state={state} /></div>, document.body);
}

function TxnSession({ state }: { state: NonNullable<TxnFormState> }) {
  const [returnFocus] = useState(captureTxnFocus);
  // Переход в другой раздел размонтирует родительское окно вместе с черновиком.
  // Определяем его после закрытия меню и сохраняем ограничение для цепочки похожих операций.
  const [canNavigate, setCanNavigate] = useState(false);
  useLayoutEffect(() => {
    if (state.mode !== "edit") return;
    setCanNavigate(!document.querySelector('[role="dialog"][aria-modal="true"]:not(.txn-layer *)'));
  }, [state.mode]);
  const close = useUi((s) => s.openTxnForm);
  const closeCurrent = () => {
    if (useUi.getState().txnForm === state) close(null);
  };
  // 0.29: возврат открывается своим окном, а не формой операции.
  if (state.mode === "refund") return <RefundDialog key={`refund-${state.purchase.id}`} purchaseId={state.purchase.id} receiptPurchase={state.purchase.splitId ? state.purchase : undefined} choosePart={state.choosePart} onClose={closeCurrent} returnFocus={returnFocus} />;
  if (state.mode === "edit" && state.txn.refund && state.txn.refundOf) {
    return <RefundDialog key={state.txn.id} purchaseId={state.txn.refundOf} refund={state.txn} onClose={closeCurrent} returnFocus={returnFocus} />;
  }
  const key = state.mode === "edit" ? state.txn.id : `new-${state.type}`;
  return <TxnFormInner key={key} state={state} onClose={closeCurrent} returnFocus={returnFocus} canNavigate={canNavigate} />;
}

function TxnFormInner({ state, onClose, returnFocus, canNavigate }: {
  state: Exclude<TxnFormState, null | { mode: "refund" }>;
  onClose: () => void;
  returnFocus: () => HTMLElement | null;
  canNavigate: boolean;
}) {
  const write = useFormWrite();
  const privacy = useFormAmounts(state);
  const openTxnForm = useUi((s) => s.openTxnForm);
  const openDebt = useUi((s) => s.openDebt);
  const editing = state.mode === "edit" ? state.txn : null;
  const repeatSource = editing && canPlanRepeat(editing) ? editing : null;
  const repeatPlan = useRepeatPlan(repeatSource?.id);
  const [planningRepeat, setPlanningRepeat] = useState(false);
  const repeatButton = useRef<HTMLButtonElement>(null);
  const prefill = state.mode === "new" ? state.prefill : undefined;
  const reminder = state.mode === "new" ? state.reminder : undefined;
  const cancel = () => {
    if (write.locked.current) return;
    onClose();
    if (state.mode === "new") state.onCancelReminder?.();
  };
  const accounts = useAccounts(true).data ?? [];
  const categories = useCategories().data ?? [];

  const [type, setType] = useState<TxnType>(editing?.type ?? (state.mode === "new" ? state.type : "expense"));
  const [amountDraft, setAmount] = useState<string | null>(null);
  const [otherAmount, setOtherAmount] = useState(amountText(editing?.toAmount, editing?.toMinorUnits ?? 2));
  const transferDraft = useRef<{
    income: { account: string; amount: string };
    expense: { account: string; amount: string };
  } | null>(null);
  // Г9: настройка формы (поля без «Ещё», счёт и дата новой операции) — один раз на открытие.
  const [formPrefs] = useState(savedForm);
  const [date, setDate] = useState(editing?.date ?? ((state.mode === "new" ? state.date : undefined) || newTxnDate(formPrefs, today())));
  const [accountId, setAccountId] = useState(editing?.accountId ?? prefill?.accountId ?? "");
  const [toAccountId, setToAccountId] = useState(editing?.toAccountId ?? prefill?.toAccountId ?? "");
  const [categoryId, setCategoryId] = useState(editing?.categoryId ?? prefill?.categoryId ?? "");
  const [payee, setPayee] = useState(editing?.payee ?? prefill?.payee ?? "");
  const [note, setNote] = useState(editing?.note ?? prefill?.note ?? "");
  const [hints, setHints] = useState<{ payee: string; categoryId: string | null; accountId: string }[]>([]);
  const [eventId, setEventId] = useState(editing?.eventId ?? "");
  // Общая трата: доли друзей; null — трата только своя.
  const [friends, setFriends] = useState<{ name: string; amount: string }[] | null>(null);
  // Г6: теги; Г3: «Учитывать по месяцам» и разбивка чека по категориям.
  const [tags, setTags] = useState<string[]>(editing?.tags ?? prefill?.tags ?? []);
  const [spread, setSpread] = useState<string | null>(editing?.spreadMonths ? String(editing.spreadMonths) : null);
  // «Ещё» (0.29): комментарий, теги, «по месяцам» и «с друзьями» свёрнуты в одну строку.
  // Раскрываются сами, если что-то из них заполнено; выбор «раскрыто» запоминается.
  const [more, setMoreState] = useState(() => {
    try {
      return localStorage.getItem("kazna.txnMore") === "1";
    } catch {
      return false;
    }
  });
  const setMore = (v: boolean) => {
    setMoreState(v);
    try {
      localStorage.setItem("kazna.txnMore", v ? "1" : "0");
    } catch {
      /* без запоминания */
    }
  };
  const [parts, setParts] = useState<{ categoryId: string; amount: string; note?: string | null }[] | null>(null);
  const splitId = editing?.splitId ?? null;
  const receipt = useQuery({ queryKey: ["receipt", splitId], queryFn: () => api.getReceipt(splitId!), enabled: !!splitId });
  const receiptLoaded = useRef(false);
  useEffect(() => {
    const r = receipt.data;
    // После отмены в кеше может остаться предыдущая версия чека.
    // Заполняем форму только свежим ответом этого открытия.
    if (!r || receiptLoaded.current || !receipt.isFetchedAfterMount || receipt.isFetching || receipt.error) return;
    receiptLoaded.current = true;
    const m = editing?.minorUnits ?? 2;
    setAmount(amountText(r.total, m));
    setDate(r.date);
    setAccountId(r.accountId);
    setPayee(r.payee ?? "");
    setTags(r.tags);
    setEventId(r.eventId ?? "");
    // Комментарий чека: общий у всех частей; свои комментарии частей сохраняются.
    const notes = new Set(r.parts.map((x) => x.note ?? ""));
    const common = notes.size === 1 ? [...notes][0] : "";
    setNote(common);
    setParts(r.parts.map((x) => ({ categoryId: x.categoryId, amount: amountText(x.amount, m), note: x.note && x.note !== common ? x.note : null })));
  }, [receipt.data, receipt.isFetchedAfterMount, receipt.isFetching, receipt.error]);
  const eventsOn = useQuery({ queryKey: ["events", "on", date], queryFn: () => api.eventsOn(date), enabled: !!date }).data ?? [];

  // Быстрый ввод: последние использованные счёт и категория для этого типа.
  useEffect(() => {
    if (editing) return;
    api.transactionDefaults(type).then((d) => {
      const open = accounts.filter((a) => !a.archived);
      setAccountId((cur) => cur || preferredAccount(formPrefs, open) || d.accountId || open[0]?.id || "");
      if (type === "transfer") setToAccountId((cur) => cur || d.toAccountId || "");
      else setCategoryId((cur) => (prefill?.categoryId && cur ? cur : d.categoryId ?? ""));
    });
    // accounts нужен только как запасной вариант при первом вводе.
  }, [type, editing, accounts.length]);

  useEffect(() => {
    if (type === "transfer" || payee.trim().length < 2) {
      setHints(prev => prev.length ? [] : prev);
      return;
    }
    const q = payee;
    let active = true;
    const t = setTimeout(
      () =>
        api.payeeHints(type, q).then((list) => {
          if (!active) return;
          setHints(list);
          // Имя набрано целиком быстрее, чем пришли подсказки: подставляем так же, как при выборе из списка.
          const exact = list.find((h) => h.payee.toLowerCase() === q.trim().toLowerCase());
          if (exact && !editing && !prefill) applyHint(exact);
        }),
      150,
    );
    return () => {
      active = false;
      clearTimeout(t);
    };
    // applyHint и editing не меняются за время жизни формы.
  }, [payee, type]);

  const from = accounts.find((a) => a.id === accountId);
  const to = accounts.find((a) => a.id === toAccountId);
  // При разметке поступления известна сумма зачисления; для расхода известна сумма списания.
  const convertingIncome = type === "transfer" && editing?.type === "income";
  const primaryAccount = convertingIncome ? to : from;
  const otherAccount = convertingIncome ? from : to;
  const presetAmount = prefill?.amountCurrency && prefill.amountCurrency !== from?.currencyCode ? null : prefill?.amount;
  const amount = amountDraft ?? amountText(editing?.amount ?? presetAmount, editing?.minorUnits ?? primaryAccount?.minorUnits);
  const crossCurrency = type === "transfer" && from && to && from.currencyCode !== to.currencyCode;
  const minor = primaryAccount?.minorUnits ?? 2;
  const { primary: amountValue, debit, credit } = transferAmounts({
    amount, otherAmount, minor, otherMinor: otherAccount?.minorUnits ?? 2,
    creditFirst: convertingIncome, crossCurrency: Boolean(crossCurrency),
  });

  function changeType(next: TxnType) {
    if (next === type) return;
    privacy.conceal();
    if (editing?.type === "transfer") {
      // Односторонняя запись сохраняет фактическую сторону перевода.
      // При возврате на вкладку восстанавливаем и вторую сторону черновика.
      if (type === "transfer") {
        transferDraft.current = {
          expense: { account: accountId, amount },
          income: { account: toAccountId, amount: crossCurrency ? otherAmount : amount },
        };
      } else if ((type === "expense" || type === "income") && transferDraft.current) {
        transferDraft.current[type] = { account: accountId, amount };
      }
      const legs = transferDraft.current;
      if (legs && next === "transfer") {
        setAccountId(legs.expense.account);
        setAmount(legs.expense.amount);
        setToAccountId(legs.income.account);
        setOtherAmount(legs.income.amount);
      } else if (legs && (next === "expense" || next === "income")) {
        setAccountId(legs[next].account);
        setAmount(legs[next].amount);
      }
    } else if (editing?.type === "income" || editing?.type === "expense") {
      if (next === "transfer") {
        if (amountDraft === null && from && from.currencyCode !== editing.currencyCode) setAmount("");
        setOtherAmount("");
        setToAccountId(editing.type === "income" ? accountId : "");
        if (editing.type === "income") setAccountId("");
      } else if (type === "transfer") {
        if (convertingIncome) setAccountId(toAccountId);
        setToAccountId("");
        setOtherAmount("");
      }
    }
    setType(next);
  }

  function changeAccount(id: string, leg: "from" | "to") {
    const previous = leg === "from" ? from : to;
    const next = accounts.find(a => a.id === id);
    if (type === "transfer" && (editing?.type === "income" || editing?.type === "expense")
      && previous?.currencyCode !== next?.currencyCode) {
      // Смена валюты требует нового числа только на изменившейся стороне.
      if (leg === (convertingIncome ? "to" : "from")) setAmount("");
      else setOtherAmount("");
    }
    if (leg === "from") setAccountId(id);
    else setToAccountId(id);
  }

  const rate = useMemo(() => {
    if (!crossCurrency || !debit || !credit || debit <= 0 || credit <= 0) return null;
    // Курс показываем в ту сторону, где он больше 1: «1 $ = 92,00 ₽».
    const a = debit / 10 ** from.minorUnits;
    const b = credit / 10 ** to.minorUnits;
    return a >= b
      ? `1 ${to!.currencySymbol} = ${(a / b).toFixed(2).replace(".", ",")} ${from!.currencySymbol}`
      : `1 ${from!.currencySymbol} = ${(b / a).toFixed(2).replace(".", ",")} ${to!.currencySymbol}`;
  }, [crossCurrency, debit, credit, from, to]);

  // Подсказка применяется один раз на имя получателя: иначе ответ ядра, пришедший
  // позже, перетёр бы счёт или категорию, которые пользователь уже поменял руками.
  const appliedFor = useRef<string | null>(null);
  // Списки пересоздаются после подсказки: WebKit не шлёт событие выбора, если
  // пользователь возвращает пункт, выбранный до программной смены значения.
  const [hintRev, setHintRev] = useState(0);
  function applyHint(h: { payee: string; categoryId: string | null; accountId: string }) {
    if (appliedFor.current === h.payee) return;
    appliedFor.current = h.payee;
    if (h.categoryId) setCategoryId(h.categoryId);
    setAccountId(h.accountId);
    setHintRev((r) => r + 1);
  }

  const onPayeeChange = (v: string) => {
    setPayee(v);
    const hit = hints.find((h) => h.payee === v);
    if (hit) applyHint(hit);
  };

  const save = useAction(async (input: TxnInput) => {
    if (!editing) rememberTxnDate(input.date);
    const event = type === "transfer" ? null : eventId || null;
    if (receiptParts) {
      const r = {
        date: input.date,
        accountId: input.accountId,
        payee: input.payee,
        note: input.note,
        total: input.amount,
        parts: receiptParts.map((x, i) => ({ categoryId: x.categoryId, amount: x.amount ?? 0, note: parts?.[i]?.note ?? null })),
        tags,
        eventId: event,
      };
      if (splitId) await api.updateReceipt(splitId, r);
      else await api.createReceipt(r, reminder);
      return;
    }
    const extra: TxnExtra = { spreadMonths: type === "expense" && spreadMonths ? spreadMonths : null, tags };
    if (editing) {
      const eventChange = event !== (editing.eventId ?? null) ? { eventId: event } : undefined;
      await api.updateTransactionFull(editing.id, input, extra, eventChange);
      return;
    }
    if (split) {
      await api.splitExpense({
        date: input.date,
        accountId: input.accountId,
        categoryId: input.categoryId ?? "",
        payee: input.payee,
        note: input.note,
        total: input.amount,
        myShare: split.mine,
        friends: split.shares,
      }, reminder);
      return;
    }
    await api.createTransactionFull(input, extra, event, reminder);
  });
  const remove = useAction(() => (splitId ? api.deleteReceipt(splitId) : api.deleteTransaction(editing!.id)));

  // Шаблоны: подставить сохранённую операцию или сохранить текущую.
  const templates = useTemplates().data ?? [];
  const [templateName, setTemplateName] = useState<string | null>(null);
  const [templateSaved, setTemplateSaved] = useState<string | null>(null);
  const pickTemplate = (t: Template) => {
    privacy.conceal();
    setType(t.type);
    if (t.amount != null) setAmount(amountText(t.amount, t.minorUnits));
    if (t.accountId) setAccountId(t.accountId);
    setToAccountId(t.toAccountId ?? "");
    setCategoryId(t.categoryId ?? "");
    setPayee(t.payee ?? "");
    setNote(t.note ?? "");
    appliedFor.current = t.payee;
    setHintRev((r) => r + 1);
    api.templateUsed(t.id);
  };
  const saveTemplate = useAction(async (name: string) => {
    await api.createTemplate({
      name,
      type: type === "adjustment" ? "expense" : type,
      amount: amountValue && amountValue > 0 ? amountValue : null,
      accountId: accountId || null,
      toAccountId: type === "transfer" ? toAccountId || null : null,
      categoryId: type === "transfer" ? null : categoryId || null,
      payee: payee || null,
      note: note || null,
    });
    setTemplateName(null);
    setTemplateSaved(name);
  });
  const suggestedName = () => payee.trim() || categories.find((c) => c.id === categoryId)?.name || "";
  const writeTemplate = () => {
    if (templateName?.trim()) write.run("template", () => saveTemplate.runAsync(templateName.trim()));
  };

  // Доли друзей в минимальных единицах; своя доля — остаток.
  const split =
    friends && type === "expense"
      ? (() => {
          const shares = friends.map((f) => ({ name: f.name.trim(), amount: parseAmount(f.amount, minor) ?? 0 }));
          return { shares, mine: (amountValue ?? 0) - shares.reduce((a, f) => a + f.amount, 0) };
        })()
      : null;
  const evenly = (n: number) => {
    if (!amountValue || amountValue <= 0) return;
    const each = Math.floor(amountValue / (n + 1));
    setFriends((list) => (list ?? []).map((f) => ({ ...f, amount: amountToInput(each, minor) })));
  };

  // Разбивка чека: строки в минимальных единицах и остаток.
  const receiptParts = parts && type === "expense" ? parts.map((x) => ({ categoryId: x.categoryId, amount: parseAmount(x.amount, minor) })) : null;
  const receiptLeft = receiptParts ? receiptRemainder(amountValue, receiptParts) : 0;
  const spreadMonths = (() => {
    const n = Number(spread);
    return spread && Number.isInteger(n) ? n : null;
  })();
  const spreadPreview = type === "expense" && spreadMonths && spreadMonths >= 2 && spreadMonths <= 24 && amountValue && amountValue > 0 ? spreadParts(amountValue, spreadMonths) : null;
  const spreadPeriod = useQuery({
    queryKey: ["monthOf", date],
    queryFn: () => api.monthOf(date),
    enabled: !!spreadPreview && !!date,
  });
  const startSplit = () => {
    const filled = amountValue && amountValue > 0;
    setParts([
      { categoryId, amount: filled ? amountToInput(amountValue, minor) : "" },
      { categoryId: "", amount: "" },
    ]);
    setSpread(null);
  };
  const fillRemainder = (i: number) => {
    if (!parts || !receiptParts) return;
    const own = receiptParts[i].amount ?? 0;
    const v = own + receiptLeft;
    if (v > 0) setParts(parts.map((x, j) => (j === i ? { ...x, amount: amountToInput(v, minor) } : x)));
  };

  const submit = () => {
    if (write.locked.current) return;
    if (splitId && !receiptLoaded.current) return save.setError("Дождитесь загрузки чека");
    if (type === "transfer" && (!from || !to || from.id === to.id))
      return save.setError("Выберите разные счета списания и зачисления");
    if (amountValue === null || amountValue <= 0) return save.setError("Введите сумму больше нуля");
    if (receiptParts) {
      const problem = receiptProblem(amountValue, receiptParts);
      if (problem) return save.setError(problem);
    }
    if (type === "expense" && spread !== null && (spreadMonths === null || spreadMonths < 2 || spreadMonths > 24))
      return save.setError("Учитывать по месяцам можно от 2 до 24 месяцев");
    if (split) {
      if (split.shares.some((f) => !f.name)) return save.setError("Укажите имя у каждой доли");
      if (split.shares.some((f) => f.amount <= 0)) return save.setError("Доли должны быть больше нуля");
      if (split.mine < 0) return save.setError("Доли друзей больше общей суммы");
    }
    if (debit === null || debit <= 0) return save.setError("Введите сумму списания");
    if (crossCurrency && (credit === null || credit <= 0)) return save.setError("Введите сумму зачисления");
    remove.setError(null);
    write.run("save", () => save.runAsync({
      type,
      date,
      accountId,
      amount: debit,
      categoryId: type === "transfer" || receiptParts ? null : categoryId || null,
      toAccountId: type === "transfer" ? toAccountId || null : null,
      toAmount: crossCurrency ? credit : null,
      payee: payee || null,
      note: note || null,
    }).then(onClose));
  };

  const isAdjustment = editing?.type === "adjustment";
  const title = splitId ? "Разбитый чек" : editing ? "Операция" : "Новая операция";

  // Закреплённые поля (Г9) видны всегда и не раскрывают «Ещё» сами.
  const pinNote = formPrefs.pinNote;
  const pinTags = formPrefs.pinTags;
  const filledMore = (!pinNote && note.trim() !== "") || (!pinTags && tags.length > 0) || spread !== null || !!friends;
  const showMore = more || filledMore;
  const moreLabel = [!pinNote && "комментарий", !pinTags && "теги", ...(type === "expense" ? ["по месяцам", "с друзьями"] : [])].filter(Boolean).join(" · ");
  const noteField = <Field label="Комментарий">{(id) => <input id={id} name="note" value={note} onChange={(e) => setNote(e.target.value)} />}</Field>;
  const tagsField = (
    <div className="field">
      <div className="label-row">
        <label htmlFor="txn-tags">Теги</label>
        <Hint of="txn.tags" />
      </div>
      <TagInput id="txn-tags" value={tags} onChange={setTags} />
    </div>
  );
  // Р4: существующая операция по умолчанию открывается панелью справа с похожими операциями.
  const side = !!editing && savedTxnOpen() === "panel";
  // Есть ли несохранённые правки: тогда переход к похожей операции сначала спрашивает.
  const dirty =
    !!editing &&
    (amount !== amountText(editing.amount, editing.minorUnits) ||
      date !== editing.date ||
      type !== editing.type ||
      accountId !== editing.accountId ||
      (toAccountId || null) !== (editing.toAccountId ?? null) ||
      otherAmount !== amountText(editing.toAmount, editing.toMinorUnits ?? 2) ||
      (categoryId || null) !== (editing.categoryId ?? null) ||
      payee !== (editing.payee ?? "") ||
      note !== (editing.note ?? "") ||
      (eventId || null) !== (editing.eventId ?? null) ||
      tags.join("\u0000") !== editing.tags.join("\u0000") ||
      spread !== (editing.spreadMonths ? String(editing.spreadMonths) : null) ||
      !!friends);
  return (
    <>
    <Modal title={title} onClose={cancel} side={side} returnFocus={returnFocus} guardUnsaved dismissDisabled={write.busy}>
      <form
        className="form txn-editor"
        ref={write.form}
        onClickCapture={write.blockClick}
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || e.nativeEvent.isComposing || e.defaultPrevented) return;
          if (e.repeat) e.preventDefault();
          else if (e.ctrlKey) {
            e.preventDefault();
            submit();
          }
        }}
      >
        <div className="txn-fields">
        <fieldset disabled={write.busy} style={{ display: "contents" }}>
        <FormAmountsToggle privacy={privacy} />
        {isAdjustment ? (
          <p className="muted">
            Корректировка баланса на {privacy.concealed ? HIDDEN_AMOUNT : formatAmount(editing.amount, editing.minorUnits)} {editing.currencySymbol}. Её можно
            только удалить и сверить счёт заново.
          </p>
        ) : (
          <>
            {!editing && templates.length > 0 && <TemplateButtons items={templates} onPick={pickTemplate} />}
            {!splitId && (
            <div className="tabs" role="tablist">
              {TABS.map(([t, label]) => (
                <button
                  key={t}
                  type="button"
                  role="tab"
                  aria-selected={type === t}
                  className={type === t ? "tab active" : "tab"}
                  onClick={() => changeType(t)}
                >
                  {label}
                </button>
              ))}
            </div>
            )}
            <div className="row">
              <Field label={convertingIncome && to ? `Зачислено, ${to.currencySymbol}` : crossCurrency ? `Списано, ${from?.currencySymbol}` : receiptParts ? "Сумма чека" : "Сумма"}>
                {(id) => <AmountInput id={id} name={convertingIncome ? "toAmount" : "amount"} value={amount} onChange={setAmount} minorUnits={minor} concealed={privacy.concealed} autoFocus />}
              </Field>
              <Field label="Дата">{(id) => <input id={id} name="date" type="date" value={date} onChange={(e) => setDate(e.target.value)} />}</Field>
            </div>
            <Field label={type === "transfer" ? "Со счёта" : "Счёт"}>
              {(id) => <AccountSelect key={hintRev} id={id} name="account" accounts={accounts} value={accountId} onChange={(id) => changeAccount(id, "from")} exclude={convertingIncome ? toAccountId : undefined} />}
            </Field>
            {type === "transfer" ? (
              <>
                <Field label="На счёт">
                  {(id) => (
                    <AccountSelect id={id} name="toAccount" accounts={accounts} value={toAccountId} onChange={(id) => changeAccount(id, "to")} exclude={accountId} />
                  )}
                </Field>
                {crossCurrency && (
                  <Field label={`${convertingIncome ? "Списано" : "Зачислено"}, ${otherAccount?.currencySymbol}`} hint={!privacy.concealed && rate && <span data-testid="rate">Курс: {rate}</span>}>
                    {(id) => <AmountInput id={id} name={convertingIncome ? "amount" : "toAmount"} value={otherAmount} onChange={setOtherAmount} minorUnits={otherAccount?.minorUnits} concealed={privacy.concealed} />}
                  </Field>
                )}
              </>
            ) : (
              <>
                {editing?.unpairedOwnTransfer && type === editing.type && <p className="hint" data-testid="txn-own-transfer-note">
                  Свой перевод · {type === "income" ? "зачисление" : "списание"}. Чтобы указать второй счёт, выберите вкладку «Перевод».
                </p>}
                <Field label="Получатель">
                  {(id) => (
                    <>
                      <input id={id} name="payee" list="payee-hints" autoComplete="off" value={payee} onChange={(e) => onPayeeChange(e.target.value)} />
                      <datalist id="payee-hints">
                        {hints.map((h) => (
                          <option key={h.payee} value={h.payee} />
                        ))}
                      </datalist>
                    </>
                  )}
                </Field>
                {receiptParts && parts ? (
                  <div className="receipt-split" data-testid="receipt-split">
                    <div className="label-row">
                      <b>По категориям</b>
                      <Hint of="txn.receipt" />
                    </div>
                    {parts.map((x, i) => (
                      <div className="receipt-row" key={i}>
                        <CategorySelect
                          name={`partCategory${i}`}
                          categories={categories}
                          kind="expense"
                          value={x.categoryId}
                          onChange={(v) => setParts(parts.map((y, j) => (j === i ? { ...y, categoryId: v } : y)))}
                        />
                        <span
                          onDoubleClick={() => fillRemainder(i)}
                          title="Двойной щелчок — добавить сюда остаток"
                        >
                          <AmountInput
                            name={`partAmount${i}`}
                            concealed={privacy.concealed}
                            value={x.amount}
                            minorUnits={minor}
                            onChange={(v) => setParts(parts.map((y, j) => (j === i ? { ...y, amount: v } : y)))}
                          />
                        </span>
                        <button
                          type="button"
                          className="link"
                          aria-label="Убрать строку"
                          onClick={() => {
                            const next = parts.filter((_, j) => j !== i);
                            if (next.length === 0 || (next.length === 1 && !splitId)) {
                              // Одна строка — уже не разбивка: её категория становится категорией расхода.
                              if (next[0]?.categoryId) setCategoryId(next[0].categoryId);
                              setParts(null);
                            } else setParts(next);
                          }}
                        >
                          <X size={16} strokeWidth={1.75} aria-hidden="true" />
                        </button>
                      </div>
                    ))}
                    <div className="receipt-foot">
                      <button type="button" className="link" onClick={() => setParts([...parts, { categoryId: "", amount: receiptLeft > 0 ? amountToInput(receiptLeft, minor) : "" }])}>
                        + строка
                      </button>
                      {receiptLeft > 0 && (
                        <button type="button" className="link" onClick={() => fillRemainder(parts.length - 1)}>
                          Остаток в последнюю строку
                        </button>
                      )}
                      <span className={receiptLeft === 0 ? "receipt-left done" : receiptLeft < 0 ? "receipt-left bad" : "receipt-left"} data-testid="receipt-left">
                        {receiptLeft === 0 ? "Распределено полностью" : <>{receiptLeft > 0 ? "Остаток: " : "Больше чека на "}{privacy.concealed ? HIDDEN_AMOUNT : formatAmount(Math.abs(receiptLeft), minor)} {from?.currencySymbol}</>}
                      </span>
                    </div>
                  </div>
                ) : (
                  <Field label="Категория">
                    {(id) => <CategorySelect key={hintRev} id={id} name="category" categories={categories} kind={type === "income" ? "income" : "expense"} value={categoryId} onChange={setCategoryId} />}
                  </Field>
                )}
                {type === "expense" && !receiptParts && !split && !editing && (
                  <div className="row-links">
                    <button type="button" className="link" onClick={startSplit} data-testid="start-receipt">
                      Разбить по категориям
                    </button>
                    <Hint of="txn.receipt" />
                  </div>
                )}
                {(eventsOn.length > 0 || eventId) && (
                  <Field label="Поездка или событие">
                    {(id) => (
                      <select id={id} name="event" value={eventId} onChange={(e) => setEventId(e.target.value)}>
                        <option value="">Не относится</option>
                        {editing?.eventId && !eventsOn.some(([eid]) => eid === editing.eventId) && <option value={editing.eventId}>{editing.eventName}</option>}
                        {eventsOn.map(([eid, name]) => (
                          <option key={eid} value={eid}>
                            {name}
                          </option>
                        ))}
                      </select>
                    )}
                  </Field>
                )}
                {showMore && !editing && type === "expense" && !split && !receiptParts && (
                  <div>
                    <button
                      type="button"
                      className="link"
                      onClick={() => {
                        const each = amountValue && amountValue > 0 ? amountToInput(Math.floor(amountValue / 2), minor) : "";
                        setFriends([{ name: "", amount: each }]);
                      }}
                    >
                      Разделить с друзьями
                    </button>
                  </div>
                )}
                {split && friends && (
                  <div className="split" data-testid="split">
                    <div className="split-head">
                      <b>Общая трата</b>
                      <span className="muted">Доли друзей станут долгами «мне должны»</span>
                    </div>
                    {friends.map((f, i) => (
                      <div className="split-row" key={i}>
                        <input
                          name={`friend${i}`}
                          aria-label="Кто"
                          placeholder="Имя"
                          value={f.name}
                          onChange={(e) => setFriends(friends.map((x, j) => (j === i ? { ...x, name: e.target.value } : x)))}
                        />
                        <AmountInput
                          name={`friendAmount${i}`}
                          concealed={privacy.concealed}
                          value={f.amount}
                          minorUnits={minor}
                          onChange={(v) => setFriends(friends.map((x, j) => (j === i ? { ...x, amount: v } : x)))}
                        />
                        <button type="button" className="link" aria-label="Убрать долю" onClick={() => setFriends(friends.length > 1 ? friends.filter((_, j) => j !== i) : null)}>
                          <X size={16} strokeWidth={1.75} aria-hidden="true" />
                        </button>
                      </div>
                    ))}
                    <div className="split-foot">
                      <button type="button" className="link" onClick={() => setFriends([...friends, { name: "", amount: "" }])}>
                        + ещё человек
                      </button>
                      <button type="button" className="link" onClick={() => evenly(friends.length)}>
                        Поровну
                      </button>
                      <span className={split.mine < 0 ? "warn" : "muted"} data-testid="split-mine">
                        Моя доля: {privacy.concealed ? HIDDEN_AMOUNT : formatAmount(split.mine, minor)} {from?.currencySymbol}
                      </span>
                    </div>
                  </div>
                )}
              </>
            )}
            {(showMore || pinNote) && noteField}
            {(showMore || pinTags) && !split && tagsField}
            {showMore ? (
              <>
              {type === "expense" && !receiptParts && !split && !editing?.debtId && !editing?.unpairedOwnTransfer && (
                <div className="spread" data-testid="spread">
                  <label className="check">
                    <input type="checkbox" name="spreadOn" checked={spread !== null} onChange={(e) => setSpread(e.target.checked ? "12" : null)} />
                    Учитывать по месяцам
                  </label>
                  {spread !== null && (
                    <>
                      <input
                        type="number"
                        name="spreadMonths"
                        aria-label="Сколько месяцев"
                        min={2}
                        max={24}
                        value={spread}
                        onChange={(e) => setSpread(e.target.value)}
                      />
                      <span className="muted">мес.</span>
                    </>
                  )}
                  <Hint of="txn.spread" />
                  {!privacy.concealed && spreadPreview && spreadMonths && (
                    <span className="hint" data-testid="spread-preview">
                      по {formatAmount(spreadPreview[spreadPreview.length - 1], minor)} {from?.currencySymbol} в месяц
                      {date && spreadPeriod.data && `, ${monthTitle(spreadPeriod.data.month).toLowerCase()} – ${monthTitle(shiftMonth(spreadPeriod.data.month, spreadMonths - 1)).toLowerCase()}`}
                      {spreadPreview[0] !== spreadPreview[1] && ` (в первом ${formatAmount(spreadPreview[0], minor)})`}
                      {date && spreadPeriod.isError && " · Не удалось определить бюджетный период"}
                    </span>
                  )}
                </div>
              )}
                {more && !filledMore && (
                  <button type="button" className="link more-toggle" data-testid="txn-less" onClick={() => setMore(false)}>
                    Свернуть
                  </button>
                )}
              </>
            ) : (
              moreLabel && (
                <button type="button" className="link more-toggle" data-testid="txn-more" onClick={() => setMore(true)}>
                  Ещё: {moreLabel}
                </button>
              )
            )}
          </>
        )}
        {repeatSource && <div>
          <button type="button" className="link" ref={repeatButton} data-testid="txn-plan-repeat"
            disabled={dirty || save.busy || remove.busy || !!repeatPlan.error} onClick={() => setPlanningRepeat(true)}>
            {repeatPlan.data ? "Открыть запланированный повтор" : "Запланировать повтор…"}
          </button>
          {dirty ? <p className="hint">Сначала сохраните изменения операции.</p>
            : repeatPlan.error && <p className="hint">{String(repeatPlan.error)}</p>}
        </div>}
        {editing && (!splitId || receiptLoaded.current) && <NotesBlock
          filter={{ transactionId: splitId ? undefined : editing.id }}
          initial={{ transactionId: splitId ? receipt.data?.parts.map((p) => p.id).sort().at(-1) : editing.id }}
          transactionIds={splitId ? receipt.data?.parts.map((p) => p.id) : undefined}
          disabled={!!splitId && (save.busy || remove.busy || receipt.isFetching)}
        />}
        {editing && <TxnHistory id={editing.id} splitId={splitId} />}
        {!editing &&
          (templateName === null ? (
            <div>
              <button type="button" className="link" onClick={() => (setTemplateSaved(null), setTemplateName(suggestedName()))}>
                Сохранить как шаблон
              </button>
              {templateSaved && (
                <span className="ok" data-testid="template-saved">
                  {" "}
                  Шаблон «{templateSaved}» сохранён
                </span>
              )}
            </div>
          ) : (
            <div className="inline-form">
              <input
                name="templateName"
                aria-label="Название шаблона"
                placeholder="Название, например «Кофе»"
                value={templateName}
                autoFocus
                onChange={(e) => setTemplateName(e.target.value)}
                onKeyDown={(e) => {
                  // Enter сохраняет шаблон, а не операцию.
                  if (e.key === "Enter" && !e.ctrlKey) {
                    e.preventDefault();
                    writeTemplate();
                  }
                }}
              />
              <button type="button" className="btn" disabled={!templateName.trim()} onClick={writeTemplate}>
                Сохранить шаблон
              </button>
              <button type="button" className="link" onClick={() => setTemplateName(null)}>
                Не нужно
              </button>
            </div>
          ))}
        {side && editing && !splitId && <SimilarTxns txn={editing} dirty={dirty} canNavigate={canNavigate} />}
        {splitId && !receiptLoaded.current && !receipt.error && <p className="hint" role="status">Загружаем чек…</p>}
        <ErrorText error={receipt.error ? String(receipt.error) : null} />
        <ErrorText error={saveTemplate.error} />
        {reminder && <p className="hint" data-testid="reminder-save-impact">
          {reminder.allowSeparate
            ? "Сохранение добавит отдельную запись и завершит напоминание."
            : "После сохранения напоминание будет выполнено."}
        </p>}
        {editing?.debtId && (
          <p className="hint" data-testid="txn-debt-hint">
            Это платёж по долгу: удалить или изменить его можно в карточке долга, там же пересчитается график.
          </p>
        )}
        </fieldset>
        </div>
        <ErrorText error={save.error ?? remove.error} />
        <PendingStatus busy={write.busy}>{write.operation === "delete" ? "Удаляем операцию…" : write.operation === "template" ? "Сохраняем шаблон…" : "Сохраняем операцию…"}</PendingStatus>
        <div className="actions">
          {editing && !editing.debtId && (
            <button type="button" className="btn danger" aria-busy={write.operation === "delete"} disabled={write.busy}
              onClick={() => write.run("delete", () => { save.setError(null); return remove.runAsync().then(onClose); })}>
              {splitId ? "Удалить чек" : "Удалить"}
            </button>
          )}
          {editing?.debtId && canNavigate && (
            <button type="button" className="btn" data-testid="txn-open-debt" disabled={write.busy} onClick={() => (onClose(), openDebt(editing.debtId!))}>
              Открыть долг
            </button>
          )}
          {editing && editing.type === "expense" && !editing.debtId && !editing.spreadMonths && !editing.unpairedOwnTransfer && (
            <button type="button" className="btn" data-testid="txn-refund" disabled={write.busy} onClick={() => openTxnForm({ mode: "refund", purchase: editing, choosePart: state.mode === "edit" && state.wholeReceipt })} title="Деньги за покупку вернулись">
              Вернуть…
            </button>
          )}
          <span className="spacer" />
          <button type="button" className="btn" onClick={cancel} disabled={write.busy}>
            {reminder?.allowSeparate ? "Назад" : "Отмена"}
          </button>
          {!isAdjustment && (
            <button type="submit" className="btn primary" aria-busy={write.operation === "save"} data-done={save.done || undefined} disabled={write.busy || (!!splitId && !receiptLoaded.current)} title="Ctrl+Enter">
              {reminder && type === "expense" ? "Записать расход" : reminder && type === "income" ? "Записать доход" : "Сохранить"}
            </button>
          )}
        </div>
      </form>
    </Modal>
    {repeatSource && planningRepeat && <RepeatPlanDialog source={repeatSource} onClose={() => {
      setPlanningRepeat(false);
      repeatButton.current?.focus();
    }} />}
    </>
  );
}
