import { create } from "zustand";
import type { BalanceOrigin } from "./balanceChange";
import type { BankOrigin } from "./bankPreview";
import type { CategoryKind, CompareBy, ComparePeriods, QuickFilter, ReminderPaymentCreation, ReportFilter, ReportPeriodKind, SavedView, Subscription, Txn, TxnType } from "./api";
import type { SectionId } from "./sections";
import { rememberSection, startSection } from "./fine";

/** Что подставить в новую операцию (например, из напоминания). */
export interface TxnPrefill {
  amount?: number | null;
  amountCurrency?: string;
  accountId?: string | null;
  toAccountId?: string | null;
  categoryId?: string | null;
  payee?: string | null;
  note?: string | null;
  tags?: string[];
}

export type TxnFormState =
  | { mode: "new"; type: TxnType; date?: string; prefill?: TxnPrefill; reminder?: ReminderPaymentCreation; onCancelReminder?: () => void }
  | { mode: "edit"; txn: Txn; wholeReceipt?: boolean }
  /** 0.29: возврат за покупку `purchase`. */
  | { mode: "refund"; purchase: Txn; choosePart?: boolean }
  | null;

/** Фильтр перехода в «Операции»; без дат — за всё время. */
export interface TxnJump {
  compareCategory?: string;
  subscription?: Pick<Subscription, "key" | "currencyCode">;
  /** Точная выборка чеков или платежей из отчёта на выбранную дату. */
  paymentIds?: string[];
  /** Только способ расчёта сводки. Состав строк журнала не меняется. */
  includeOwnTransfers?: boolean;
  bankMode?: boolean;
  bankCategory?: string;
  bankWithoutTransfers?: boolean;
  accountId?: string;
  categoryId?: string;
  dateFrom?: string;
  dateTo?: string;
  eventId?: string;
  /** Операции с тегом (Ctrl+K, отчёт «По тегу»). */
  tagId?: string;
  /** Поиск по получателю, комментарию или сумме. */
  search?: string;
  /** Операции одного импорта. */
  importId?: string;
  /** Получатель целиком (из панели операции «Все →»). */
  payee?: string;
  /** Точный ключ строки сравнения, включая пустое имя. */
  comparePayee?: string;
  /** Р5: та же сумма в той же валюте счёта. */
  amount?: number;
  currency?: string;
  /** Только эти типы (доходы или расходы из «Как посчитано»). */
  types?: TxnType[];
  /** Р3: готовые фильтры («Без категории» из «Состояния данных»). */
  quick?: QuickFilter[];
  /** Как в отчётах: возвраты — вместе с расходами (переход из сумм на Главной). */
  counted?: boolean;
  countedDates?: string[];
  budgetMonth?: string;
}

export interface ReportContext {
  comparison?: { periods: ComparePeriods; by: CompareBy; kind: CategoryKind; preset: number; expanded?: string[] };
  showHiddenSubscriptions?: boolean;
  habits?: { categoryId?: string; fewerVisits?: number; smallLimit?: number };
  tab: "structure" | "months" | "balances" | "compare" | "fx" | "subs" | "year" | "tag" | "networth" | "habits";
  kind: ReportPeriodKind | "custom";
  anchor: string | null;
  custom: { start: string; end: string } | null;
  filter: ReportFilter;
  categoryKind: CategoryKind;
  expanded: string[];
  tagId: string;
  balancesDate: string | null;
  source?: string;
}

interface DailyOrigin {
  id: string;
  view: "spent" | "remaining" | "amount";
  generation: number;
  day: string;
}

interface UiState {
  section: SectionId;
  /** Растёт при каждом переходе из меню: повторное нажатие пункта открывает раздел с начала. */
  visit: number;
  go: (section: SectionId) => void;
  homeEditorRequested: boolean;
  openHomeEditor: () => void;
  clearHomeEditorRequest: () => void;
  /** Одноразовый переход с ближайшего платежа на конкретную дату. */
  calendarJump: string | null;
  openCalendarDay: (date: string) => void;
  /** Переход в «Операции» с фильтром (из Главной, Счетов, Категорий). */
  txnFilter: TxnJump | null;
  showTransactions: (f: TxnJump, reportOrigin?: ReportContext, balanceOrigin?: BalanceOrigin) => void;
  dailyOrigin: DailyOrigin | null;
  openDailyOperation: (from: DailyOrigin) => void;
  returnToDay: () => void;
  balanceOrigin: BalanceOrigin | null;
  returnToBalance: () => void;
  bankOrigin: BankOrigin | null;
  openBankOperations: (origin: BankOrigin, paymentIds: string[]) => void;
  returnToBank: (generation: number | null) => void;
  reportOrigin: ReportContext | null;
  returnToReport: () => void;
  operationReview: boolean;
  openOperationReview: () => void;
  reconciliationAccount: string | null;
  openReconciliation: (accountId: string) => void;
  /** «Изменить план» из предупреждения: Бюджет открывается на лимите этой категории. */
  planFocus: string | null;
  editPlan: (categoryId: string | null) => void;
  txnForm: TxnFormState;
  openTxnForm: (s: TxnFormState) => void;
  /** Открыть карточку долга (и сразу отметку платежа) из напоминания или календаря. */
  debtJump: { id: string; pay: boolean } | null;
  openDebt: (id: string, pay?: boolean) => void;
  /** Сохранённый вид, открытый из бокового меню: раздел применяет его и очищает. */
  viewJump: SavedView | null;
  openView: (v: SavedView) => void;
  /** Вкладка Отчётов, открытая из другого раздела (например, «Подписки» с Главной). */
  reportTab: string | null;
  openReport: (tab: string) => void;
  /** Поиск по всему (Ctrl+K). */
  palette: boolean;
  setPalette: (open: boolean) => void;
  /** Справка по горячим клавишам (F1). */
  help: boolean;
  setHelp: (open: boolean) => void;
  /** Г1: переход к разделу Настроек (и полю) из Ctrl+K; `dialog` — сразу открыть окно раздела «Данные». */
  settingsJump: SettingsJump | null;
  openSettings: (j: SettingsJump) => void;
}

export interface SettingsJump {
  section: string;
  field?: string;
  dialog?: "summary" | "import" | "history";
}

export const useUi = create<UiState>((set, get) => ({
  section: startSection(),
  visit: 0,
  go: (section) => set((s) => ({ section, visit: s.visit + 1, homeEditorRequested: false, calendarJump: null, operationReview: false, reconciliationAccount: null, reportOrigin: null })),
  homeEditorRequested: false,
  openHomeEditor: () => set((s) => ({
    section: "home", visit: s.section === "home" ? s.visit : s.visit + 1,
    homeEditorRequested: true, settingsJump: null, reportOrigin: null,
  })),
  clearHomeEditorRequest: () => set({ homeEditorRequested: false }),
  calendarJump: null,
  openCalendarDay: (calendarJump) => set((s) => ({
    section: "calendar", visit: s.visit + 1, calendarJump, reportOrigin: null, operationReview: false,
  })),
  txnFilter: null,
  showTransactions: (txnFilter, reportOrigin, balanceOrigin) => set({
    txnFilter, section: "transactions", operationReview: false,
    reportOrigin: reportOrigin ?? null, balanceOrigin: balanceOrigin ?? null, dailyOrigin: null, bankOrigin: null,
  }),
  dailyOrigin: null,
  openDailyOperation: dailyOrigin => set({
    txnFilter: { paymentIds: [dailyOrigin.id] }, section: "transactions", operationReview: false,
    reportOrigin: null, balanceOrigin: null, dailyOrigin,
  }),
  returnToDay: () => set(s => s.dailyOrigin && s.section === "transactions" ? { section: "home" } : {}),
  balanceOrigin: null,
  returnToBalance: () => set(s => s.balanceOrigin && s.section === "transactions"
    ? { section: s.balanceOrigin.section } : {}),
  bankOrigin: null,
  openBankOperations: (bankOrigin, paymentIds) => set({
    // В журнале нужны обе даты и обе карты, даже если зачисление за границами сверки.
    txnFilter: { paymentIds, bankMode: true, bankWithoutTransfers: bankOrigin.inspectWithoutTransfers ?? bankOrigin.input.withoutTransfers },
    section: "transactions", bankOrigin, operationReview: false,
    reportOrigin: null, dailyOrigin: null, balanceOrigin: null,
  }),
  returnToBank: generation => set(({ bankOrigin, section }) =>
    bankOrigin && bankOrigin.generation === generation && section === "transactions"
      ? { section: bankOrigin.section, txnFilter: bankOrigin.journal ?? null, bankOrigin: { ...bankOrigin, returning: true } }
      : { bankOrigin: null }),
  reportOrigin: null,
  returnToReport: () => set((s) => s.reportOrigin && s.section === "transactions" ? { section: "reports" } : {}),
  operationReview: false,
  openOperationReview: () => set({ operationReview: true, txnFilter: null, section: "transactions", reportOrigin: null }),
  reconciliationAccount: null,
  openReconciliation: (reconciliationAccount) => set({ section: "accounts", reconciliationAccount }),
  planFocus: null,
  editPlan: (planFocus) => set((s) => (planFocus ? { planFocus, section: "budget", visit: s.visit + 1 } : { planFocus })),
  txnForm: null,
  openTxnForm: (txnForm) => set({ txnForm }),
  debtJump: null,
  openDebt: (id, pay = false) => set((s) => ({ debtJump: { id, pay }, section: "debts", visit: s.visit + 1 })),
  viewJump: null,
  openView: (v) => set((s) => ({ viewJump: v, section: v.kind === "report" ? "reports" : "transactions", visit: s.visit + 1, operationReview: false, reportOrigin: null })),
  reportTab: null,
  openReport: (reportTab) => set((s) => ({ reportTab, section: "reports", visit: s.visit + 1, reportOrigin: null })),
  palette: false,
  setPalette: (palette) => set({ palette }),
  help: false,
  setHelp: (help) => set({ help }),
  settingsJump: null,
  openSettings: (settingsJump) => {
    if (settingsJump.section === "home") return get().openHomeEditor();
    set((s) => ({
      settingsJump,
      section: "settings",
      visit: s.section === "settings" ? s.visit : s.visit + 1,
    }));
  },
}));

// Г12: «Экран при запуске — где закончили» помнит последний раздел, как бы в него ни пришли.
useUi.subscribe((s, prev) => {
  if (s.bankOrigin && (s.visit !== prev.visit || s.operationReview ||
      s.section !== (s.bankOrigin.returning ? s.bankOrigin.section : "transactions"))) {
    useUi.setState({ bankOrigin: null });
  }
  if (s.dailyOrigin && (s.visit !== prev.visit || s.operationReview ||
      (s.section !== "transactions" && s.section !== "home"))) {
    useUi.setState({ dailyOrigin: null });
  }
  if (s.balanceOrigin && (s.visit !== prev.visit || s.operationReview ||
      (s.section !== "transactions" && s.section !== s.balanceOrigin.section))) {
    useUi.setState({ balanceOrigin: null });
  }
  if (s.section === prev.section) return;
  rememberSection(s.section);
  if (s.section !== "home" && s.homeEditorRequested) s.clearHomeEditorRequest();
});
