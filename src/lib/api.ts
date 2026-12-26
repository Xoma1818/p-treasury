// Типизированный доступ к командам ядра. UI не пишет SQL и не знает о базе.
import { invoke } from "./reconciledEdit";
import type { BankPreview } from "./bankPreview";
import type { BankScreen } from "./guidance";
import { rememberSavedSetting } from "./settingsDirectory";
import type { UiPalette } from "./look";
import type { Theme } from "./theme";
declare global { interface Window { __ptBeforeImport?: () => Promise<void>; } }

export interface StorageFootprint {
  budgetBytes: number | null;
  backupBytes: number;
  backupCount: number;
  temporaryBytes: number;
  temporaryCount: number;
  totalBytes: number;
  partial: boolean;
  issues: string[];
}

export interface AppInfo {
  version: string;
  schemaVersion: number;
  supportedSchemaVersion: number;
  dbPath: string;
  preMigrationBackup: string | null;
  onboardingDone: boolean;
  today: string;
  /** Переносная сборка с ручным обновлением. */
  portable: boolean;
  dataDir: string;
  savesDir: string;
  backupsDir: string;
  besideApp: boolean;
  storageWarning?: string | null;
}

export interface BudgetFileRow {
  name: string;
  path: string;
  current: boolean;
  missing: boolean;
  main: boolean;
}

export interface Currency {
  code: string;
  name: string;
  symbol: string;
  minorUnits: number;
}

/** Действующий курс валюты к основной (одна строка на валюту в Настройках). */
export interface CurrentRate {
  code: string;
  rate: string | null;
  date: string | null;
  source: string | null;
}

export interface RatesOverview {
  base: string;
  /** Последний удачный ответ ЦБ: `YYYY-MM-DDTHH:MM` местного времени. */
  checkedAt: string | null;
  rates: CurrentRate[];
}

export interface ExchangeRate {
  date: string;
  fromCode: string;
  toCode: string;
  rate: string;
  /** `manual` — введён вручную, `cbr` — загружен с сайта ЦБ РФ. */
  source: string;
}

export interface CbrImport {
  /** Дата, на которую ЦБ установил курсы (в выходные — последний рабочий день). */
  date: string;
  updated: string[];
  keptManual: string[];
  missing: string[];
}

export type AccountType = "cash" | "debit" | "credit" | "savings" | "investment";

/** Вид брокерского счёта: обычный, ИИС или ПДС. */
export type InvestKind = "broker" | "iis" | "pds";

export interface Account {
  id: string;
  name: string;
  type: AccountType;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  openingBalance: number;
  openingDate: string;
  creditLimit: number | null;
  includeInTotal: boolean;
  sortOrder: number;
  archived: boolean;
  balance: number;
  available: number | null;
  /** Для брокерского счёта. */
  investKind: InvestKind | null;
  /** Для брокерского счёта: сколько стоит сейчас. */
  value: number | null;
  /** Р19: своя группа. */
  groupId: string | null;
  /** Р20: входит в факт бюджета и в прогноз. */
  inBudget: boolean;
  inForecast: boolean;
  /** Р21: те же имена, что у категорий. */
  color: string | null;
  icon: string | null;
}

/** Р19: группа счетов с итогом в основной валюте. */
export interface AccountGroup {
  id: string;
  name: string;
  sortOrder: number;
  count: number;
  total: number;
  missingRates: string[];
}

export interface AccountInput {
  name: string;
  type: AccountType;
  currencyCode: string;
  openingBalance: number;
  openingDate: string;
  creditLimit: number | null;
  includeInTotal: boolean;
  investKind?: InvestKind | null;
}

export type AccountOptions = Pick<Account, "inBudget" | "inForecast" | "groupId" | "icon" | "color">;

export interface Totals {
  baseCurrency: string;
  baseSymbol: string;
  balancesOnDate: Record<string, number>;
  total: number;
  missingRates: string[];
}

export type CategoryKind = "expense" | "income";

export interface Category {
  id: string;
  parentId: string | null;
  name: string;
  kind: CategoryKind;
  sortOrder: number;
  archived: boolean;
  transactionCount: number;
  spendingExcluded: boolean;
  spendingExcludedEffective: boolean;
  /** null — автоматический вид с учётом родителя; icon="none" явно скрывает значок. */
  icon: string | null;
  color: string | null;
}

/** Строка «было → стало» для переименования по новому списку категорий (0.28). */
export interface CategoryRename {
  id: string;
  kind: CategoryKind;
  parent: string | null;
  from: string;
  to: string;
}

export type TxnType = "expense" | "income" | "transfer" | "adjustment";

export interface TxnInput {
  type: TxnType;
  date: string;
  accountId: string;
  amount: number;
  categoryId: string | null;
  toAccountId: string | null;
  toAmount: number | null;
  payee: string | null;
  note: string | null;
}

export interface BankLeg {
  isTransfer: boolean;
  excludedByTransferSettings: boolean;
  accountId: string;
  date: string;
  signedAmount: number;
  category: string;
  inAnalytics: boolean | null;
  inclusionOverride: boolean | null;
  effectiveIncluded: boolean;
  isManual: boolean;
  refundPurchaseDate: string | null;
  refundPurchaseIncluded: boolean | null;
}

export interface Txn {
  bankLegs?: BankLeg[];
  /** Известно движение лишь по одному из своих счетов. Направление задаёт type. */
  unpairedOwnTransfer?: boolean;
  inclusionOverride: boolean | null;
  toInclusionOverride: boolean | null;
  effectiveIncluded: boolean;
  id: string;
  type: TxnType;
  date: string;
  accountId: string;
  accountName: string;
  currencySymbol: string;
  /** Код валюты счёта: у CNY и JPY один символ «¥». */
  currencyCode: string;
  minorUnits: number;
  amount: number;
  toAccountId: string | null;
  toAccountName: string | null;
  toCurrencySymbol: string | null;
  toMinorUnits: number | null;
  toAmount: number | null;
  categoryId: string | null;
  categoryName: string | null;
  payee: string | null;
  note: string | null;
  debtId: string | null;
  eventId: string | null;
  eventName: string | null;
  /** Общий идентификатор частей разбитого чека (Г3). */
  splitId: string | null;
  /** Трата учитывается в месячных расчётах N месяцев (2–24). */
  spreadMonths: number | null;
  countedShare?: { amount: number; budgetAmount: number; budgetCurrency: string; missingRate: boolean };
  /** Теги операции по алфавиту. */
  tags: string[];
  /** 0.29: возврат денег за покупку (приход, в бюджете — минус расход). */
  refund: boolean;
  refundOf: string | null;
  spendingExcluded: boolean;
  spendingExcludedEffective: boolean;
  /** Дата, по которой возврат попадает в месяц (дата покупки); null — своя. */
  countDate: string | null;
}

/** Р3: «В „Прочих“», «Повторяющиеся», «С комментарием», «Валютные». */
export type QuickFilter = "uncategorized" | "recurring" | "note" | "foreign";

export const QUICK_FILTERS: { key: QuickFilter; label: string; hint: string }[] = [
  { key: "uncategorized", label: "Без категории", hint: "Лежат в «Прочих расходах» и «Прочих доходах»: туда попадает то, что импорт не разобрал" },
  { key: "recurring", label: "Повторяющиеся", hint: "Получатель встречается в трёх и больше разных месяцах" },
  { key: "note", label: "С комментарием", hint: "Есть комментарий к операции" },
  { key: "foreign", label: "Валютные", hint: "По счетам не в основной валюте" },
];

/** Р12: отбор отчёта по счёту и тегу. */
export interface ReportFilter {
  accountId?: string;
  tagId?: string;
}

/** Р17: план досрочного погашения нескольких долгов. */
export interface Payoff {
  strategy: "costly" | "small";
  extra: number;
  currencySymbol: string;
  minorUnits: number;
  /** Все долги расчёта; month = null — и с планом не закрывается за 50 лет. */
  order: { id: string; name: string; month: string | null; baseMonth: string | null }[];
  freeMonth: string | null;
  baseFreeMonth: string | null;
  interest: number;
  baseInterest: number;
  saved: number;
  missingRates: string[];
}

export interface TxnFilter {
  /** Строка отчёта без включения подкатегорий. */
  compareCategory?: string;
  bankMode?: boolean;
  /** Точная категория из выписки. Пустая строка означает «Без категории». */
  bankCategory?: string;
  /** Ключ получателя в сравнении периодов. Пустая строка означает «Без получателя». */
  comparePayee?: string;
  /** Исходные списания, вошедшие в выбранную серию регулярных платежей. */
  paymentIds?: string[];
  dateFrom?: string;
  dateTo?: string;
  accountId?: string;
  categoryId?: string;
  types?: TxnType[];
  search?: string;
  /** Операции поездки или события. */
  eventId?: string;
  /** Операции с тегом. */
  tagId?: string;
  /** Операции одного импорта (история импорта). */
  importId?: string;
  /** Получатель целиком (похожие операции); без учёта регистра. */
  payee?: string;
  /** Р3: готовые фильтры, действуют вместе. */
  quick?: QuickFilter[];
  /** Как в отчётах: возврат — минус расход на дату учёта. */
  counted?: boolean;
  countedDates?: string[];
  budgetMonth?: string;
  /** Р3 «Крупные»: от этой суммы в минимальных единицах основной валюты. */
  minAmount?: number;
  /** Р5 «Та же сумма»: ровно эта сумма без знака, в минимальных единицах счёта. */
  amount?: number;
  /** Валюта счёта (вместе с amount). */
  currency?: string;
  /** Г8: порядок «столбец:asc|desc»; без него новые сверху. */
  sort?: string;
  limit?: number;
  offset?: number;
}

export interface Page {
  items: Txn[];
  total: number;
}

export interface PayeeHint {
  payee: string;
  categoryId: string | null;
  accountId: string;
}

export interface Defaults {
  accountId: string | null;
  categoryId: string | null;
  toAccountId: string | null;
}

export interface PeriodSummary {
  baseCurrency: string;
  income: number;
  expense: number;
  adjustments: number;
  savingsRate: number | null;
  missingRates: string[];
}

export interface CategoryItem {
  categoryId: string;
  name: string;
  amount: number;
  percent: number;
  children: CategoryItem[];
}

export interface CategoryReport {
  baseCurrency: string;
  total: number;
  items: CategoryItem[];
  missingRates: string[];
}

export type CompareBy = "category" | "payee" | "account";

/** Два периода: `a` — с чем сравниваем, `b` — что сравниваем. */
export interface ComparePeriods {
  aFrom: string;
  aTo: string;
  bFrom: string;
  bTo: string;
}

export interface CompareRow {
  spending?: {
    countA: number; countB: number; averageA: number | null; averageB: number | null;
    frequencyEffect: number | null; checkEffect: number | null; otherEffect: number;
  } | null;
  key: string;
  name: string;
  a: number;
  b: number;
  diff: number;
  percent: number | null;
  presence: "both" | "onlyA" | "onlyB";
  children: CompareRow[];
}

export interface Comparison {
  baseCurrency: string;
  kind: CategoryKind;
  by: CompareBy;
  summaryA: PeriodSummary;
  summaryB: PeriodSummary;
  totalA: number;
  totalB: number;
  diff: number;
  percent: number | null;
  rows: CompareRow[];
  missingRates: string[];
}

export interface MonthRow {
  period: Period;
  income: number;
  expense: number;
  balance: number;
  savingsRate: number | null;
}

export interface MonthsReport {
  baseCurrency: string;
  months: MonthRow[];
  income: number;
  expense: number;
  balance: number;
  savingsRate: number | null;
  missingRates: string[];
}

export interface BalanceRow {
  accountId: string;
  name: string;
  type: string;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  balance: number;
  baseValue: number | null;
  includeInTotal: boolean;
  archived: boolean;
}

export interface BalancesReport {
  date: string;
  baseCurrency: string;
  rows: BalanceRow[];
  total: number;
  valuation: {
    archivedAdjustment: number;
    change: number;
    total: number;
    investments: {
      accountId: string; name: string; date: string | null;
      book: number; market: number; change: number;
    }[];
  };
  missingRates: string[];
}

export type Repayment = "annuity" | "differentiated" | "bullet";
export type Direction = "lent" | "borrowed";

export interface LoanInput {
  principal: number;
  rateBp: number;
  repayment: Repayment;
  termMonths: number | null;
  issueDate: string;
  firstPaymentDate: string | null;
  maturityDate: string | null;
  /** По умолчанию `monthly` (как раньше). */
  interestMethod?: InterestMethod;
  /** За какой период введена ставка; `rateBp` всегда годовая. */
  ratePeriod?: RatePeriod;
  /** Как часто платить; `termMonths` тогда — число платежей. */
  payEvery?: PayEvery;
}

export interface LoanRow {
  seq: number;
  dueDate: string;
  payment: number;
  principalPart: number;
  interestPart: number;
  balanceAfter: number;
}

export interface Schedule {
  rows: LoanRow[];
  firstPayment: number;
  lastPayment: number;
  totalPayment: number;
  totalInterest: number;
  maturityDate: string;
}

export interface DebtInput {
  direction: Direction;
  counterparty: string;
  note: string | null;
  currencyCode: string;
  principal: number;
  issueDate: string;
  rateBp: number;
  repaymentType: Repayment;
  termMonths: number | null;
  firstPaymentDate: string | null;
  maturityDate: string | null;
  accountId: string | null;
  /** По умолчанию `daily`. */
  interestMethod?: InterestMethod;
  ratePeriod?: RatePeriod;
  payEvery?: PayEvery;
  rateChanges?: RateChangeInput[];
  plannedEarly?: PlannedEarlyInput[];
}

export interface ScheduleRow extends LoanRow {
  id: string;
  status: "pending" | "paid" | "partial";
  overdue: boolean;
}

export interface DebtPayment {
  id: string;
  date: string;
  principal: number;
  interest: number;
  balanceAfter: number;
  scheduleSeq: number | null;
  recalcMode: string | null;
  accountName: string | null;
}

export interface DebtCard {
  id: string;
  direction: Direction;
  counterparty: string;
  note: string | null;
  accountId: string;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  principal: number;
  issueDate: string;
  rateBp: number;
  repaymentType: Repayment;
  termMonths: number | null;
  maturityDate: string;
  status: "active" | "closed";
  outstanding: number;
  principalPaid: number;
  interestPaid: number;
  interestPlanned: number;
  nextPayment: ScheduleRow | null;
  overdueCount: number;
  overdueAmount: number;
  defaultAccountId: string | null;
  interestMethod: InterestMethod;
  ratePeriod: RatePeriod;
  payEvery: PayEvery;
  firstPaymentDate: string | null;
}

export interface DebtDetail {
  card: DebtCard;
  schedule: ScheduleRow[];
  payments: DebtPayment[];
  rateChanges: (RateChangeInput & { id: string })[];
  holidays: (HolidayInput & { id: string })[];
  plannedEarly: (PlannedEarlyInput & { id: string })[];
  rowAmounts: (RowAmountInput & { id: string })[];
}

// --- Займы 0.16 ---

export type InterestMethod = "daily" | "monthly";
export type RecalcMode = "reduce_payment" | "reduce_term";
export type HolidayKind = "interest_only" | "shift";
export type EarlyFrequency = "once" | "monthly" | "quarterly" | "yearly";
export type RatePeriod = "year" | "month" | "day";
export type PayEvery = "month" | "quarter" | "two_weeks";

/** Своя сумма строки графика: следующие строки пересчитываются. */
export interface RowAmountInput {
  seq: number;
  amount: number;
  mode: RecalcMode;
}

export interface RateChangeInput {
  /** С какой даты действует ставка, YYYY-MM-DD. */
  from: string;
  rateBp: number;
}

export interface HolidayInput {
  fromSeq: number;
  /** 1–12. */
  months: number;
  kind: HolidayKind;
}

export interface PlannedEarlyInput {
  amount: number;
  startDate: string;
  frequency: EarlyFrequency;
  endDate: string | null;
  mode: RecalcMode;
}

/** Строка расчёта: строка графика с отметкой и видом. */
export interface SimRow extends LoanRow {
  status: "pending" | "paid" | "partial";
  kind: "regular" | "interest_only" | "after_shift";
}

/** Досрочный платёж (фактический или плановый) — не строка графика. */
export interface EarlyRow {
  date: string;
  principal: number;
  interest: number;
  balanceAfter: number;
  planned: boolean;
}

export interface LoanTotals {
  /** Ближайший неоплаченный платёж (0 — закрыт). */
  payment: number;
  totalInterest: number;
  totalPayment: number;
  maturityDate: string;
  rowsLeft: number;
  interestLeft: number;
}

export interface SimView {
  rows: SimRow[];
  early: EarlyRow[];
  totals: LoanTotals;
}

export interface CalcInput extends LoanInput {
  rateChanges?: RateChangeInput[];
  holidays?: HolidayInput[];
  plannedEarly?: PlannedEarlyInput[];
  rowAmounts?: RowAmountInput[];
  /** Что рассчитать; по умолчанию платёж. */
  solve?: "payment" | "term" | "principal" | "rate";
  /** Желаемый платёж для расчёта срока или суммы. */
  payment?: number | null;
}

export interface CalcResult {
  principal: number;
  /** Годовая ставка (рассчитанная, если считали ставку). */
  rateBp: number;
  termMonths: number | null;
  payment: number;
  base: SimView;
  withEarly: SimView | null;
  savings: number;
}

export interface TermsInput {
  principal: number;
  issueDate: string;
  rateBp: number;
  repaymentType: Repayment;
  termMonths: number | null;
  firstPaymentDate: string | null;
  maturityDate: string | null;
  interestMethod: InterestMethod;
  ratePeriod?: RatePeriod;
  payEvery?: PayEvery;
}

export interface QuoteInput {
  date: string;
  amount: number;
  kind: "scheduled" | "early";
  mode?: RecalcMode | null;
}

export interface Quote {
  interest: number;
  principal: number;
  before: SimView;
  after: SimView;
  newPayment: number;
  savings: number;
  compare: LoanCompare;
}

export interface Forecast {
  from: string;
  rows: SimRow[];
  early: EarlyRow[];
  totals: LoanTotals;
  base: LoanTotals;
  savings: number;
}

/** Предпросмотр правки условий: с уже внесёнными платежами, ставками и каникулами. */
export interface TermsPreview {
  before: SimView;
  after: SimView;
  compare: LoanCompare;
}

/** Итоги займа для «было → станет» перед сохранением. */
export interface LoanSnap {
  rateBp: number;
  /** С какой даты действует ставка; null — с выдачи. */
  rateFrom: string | null;
  ratePeriod: RatePeriod;
  payments: number;
  paymentsLeft: number;
  payment: number;
  /** Переплата: все проценты за весь срок. */
  overpayment: number;
  maturityDate: string;
}

export interface LoanCompare {
  before: LoanSnap;
  after: LoanSnap;
}

/** Несохранённое изменение займа для предпросмотра. */
export type LoanChangeInput =
  | { kind: "rateChange"; from: string; rateBp: number }
  | { kind: "holiday"; fromSeq: number; months: number; holidayKind: HolidayKind }
  | { kind: "rowAmount"; seq: number; amount: number; mode: RecalcMode }
  | { kind: "plannedEarly"; list: PlannedEarlyInput[] };

export interface DebtVersion {
  /** null у текущего графика. */
  id: string | null;
  createdAt: string;
  reason: string;
  payment: number;
  totalInterest: number;
  totalPayment: number;
  maturityDate: string;
  rows: (LoanRow & { status: string })[];
}

export interface DebtVersions {
  /** От старых к новым; каждый — график до изменения из reason. */
  versions: DebtVersion[];
  current: DebtVersion;
  savings: number;
}

export interface ScheduleDoc {
  title: string;
  lenderName: string;
  borrowerName: string;
  terms: {
    principal: number;
    currencyCode: string;
    currencySymbol: string;
    minorUnits: number;
    rateBp: number;
    rateChanges: RateChangeInput[];
    holidays: HolidayInput[];
    termMonths: number | null;
    repaymentType: Repayment;
    interestMethod: InterestMethod;
    issueDate: string;
    firstPaymentDate: string | null;
  };
  rows: {
    seq: number | null;
    date: string;
    payment: number;
    interest: number;
    principal: number;
    balance: number;
    paid: boolean;
    note: string | null;
  }[];
  totals: { totalPayment: number; overpayment: number; maturityDate: string };
  withSignatures: boolean;
  createdOn: string;
}

export interface PaymentInput {
  date: string;
  accountId: string;
  principal: number;
  interest: number;
  scheduleId: string | null;
  recalcMode: "reduce_payment" | "reduce_term" | null;
}

export interface UpcomingPayment {
  debtId: string;
  scheduleId: string;
  counterparty: string;
  direction: Direction;
  dueDate: string;
  payment: number;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  overdue: boolean;
}

export interface DebtSummary {
  baseCurrency: string;
  baseSymbol: string;
  owedToMe: number;
  iOwe: number;
  /** Имущество по последней оценке. */
  assets: number;
  netWorth: number;
  accountsTotal: number;
  missingRates: string[];
  upcoming: UpcomingPayment[];
}

export const REPAYMENTS: Record<Repayment, string> = {
  annuity: "Аннуитет (равные платежи)",
  differentiated: "Дифференцированный",
  bullet: "Разовый возврат в конце",
};

export type ReportPeriodKind = "month" | "quarter" | "year";

export interface Period {
  /** «2026-11» */
  month: string;
  start: string;
  end: string;
}

export interface BudgetLine {
  canRebalance: boolean;
  categoryId: string;
  categoryName: string;
  parentId: string | null;
  kind: CategoryKind;
  /** Лимит вместе с перенесённым остатком. */
  limit: number;
  /** Лимит, заданный на этот месяц. */
  baseLimit: number;
  actual: number;
  remaining: number;
  percent: number;
  over: boolean;
  /** Р8: остаток переносится на следующий месяц. */
  rollover: boolean;
  /** Пришло с прошлого месяца. */
  carried: number;
  /** Р9: вид лимита. */
  limitKind: LimitKind;
  /** Неделя — сумма в неделю; доля — сотые процента дохода. */
  limitValue: number | null;
  /** Р10: группа бюджета категории. */
  groupId: string | null;
}

export type LimitKind = "month" | "week" | "percent";

/** Р10: итог группы бюджета. */
export interface BudgetGroupSummary {
  id: string;
  name: string;
  shareBp: number | null;
  planned: number;
  actual: number;
  target: number | null;
  savings: boolean;
}

export interface BudgetGroup {
  id: string;
  name: string;
  shareBp: number | null;
  sortOrder: number;
  categoryIds: string[];
}

export interface CopyResult {
  created: string[];
  replaced: string[];
  skipped: string[];
}

/** Р2: период Главной и «Своих цифр». */
export type HomePeriodKind = "month" | "week" | "payday";
export type FigurePeriod = HomePeriodKind | "quarter" | "year" | "days30" | "custom";
export type FigureMeasure = "expense" | "income" | "saldo" | "balance";

export interface HomeRange {
  kind: FigurePeriod;
  from: string;
  to: string;
  prevFrom: string;
  prevTo: string;
  /** «От зарплаты»: дата дохода; null — дохода не нашли, взят месяц. */
  payday: string | null;
  nextIncome: string | null;
}

/** Р1: «Своя цифра» на Главной. */
export interface Figure {
  id: string;
  title: string;
  measure: FigureMeasure;
  period: FigurePeriod;
  categoryId?: string | null;
  accountId?: string | null;
  tagId?: string | null;
  /** Только для period «custom». */
  from?: string | null;
  to?: string | null;
}

export interface FigureValue {
  id: string;
  range: HomeRange;
  value: number;
  prev: number | null;
  baseCurrency: string;
  missingRates: string[];
}

export interface YearBudget {
  year: number;
  months: string[];
  hasBudget: boolean[];
  rows: { categoryId: string; categoryName: string; parentId: string | null; kind: CategoryKind; limits: (number | null)[]; actuals: number[] }[];
  plannedExpense: number[];
  actualExpense: number[];
  /** Валюта бюджета каждого месяца (суммы не пересчитываются). */
  symbols: string[];
  minorUnits: number[];
}

export interface Budget {
  id: string | null;
  period: Period;
  currencyCode: string;
  currencySymbol: string;
  note: string | null;
  lines: BudgetLine[];
  plannedExpense: number;
  plannedIncome: number;
  actualExpense: number;
  actualIncome: number;
  unbudgetedExpense: number;
  /** Расходы поездок и событий за месяц: в факт бюджета не входят. */
  eventExpense: number;
  safeToSpendToday: number | null;
  /** Расходы по лимитам к концу месяца при текущем темпе (только текущий месяц). */
  forecastExpense: number | null;
  missingRates: string[];
  /** Р8: нет курса в прошлых месяцах — их остаток не перенесён. */
  carryMissingRates: string[];
  /** Р9, Р10: доход, от которого считаются доли. */
  incomeBasis: number;
  groups: BudgetGroupSummary[];
}

/** Откуда брать лимиты: среднее за 3 месяца или тот же месяц год назад. */
export type FillMode = "average3" | "last_year";

export interface Cushion {
  baseCurrency: string;
  baseSymbol: string;
  liquid: number;
  avgMonthlyExpense: number | null;
  /** Месяцы в десятых: 42 = 4,2 месяца. */
  monthsTenths: number | null;
  monthsCounted: number;
  goalMonths: number;
  missingRates: string[];
}

/** Известная по дате сумма прогноза: + приход, − расход, в основной валюте. */
export interface ForecastItem {
  date: string;
  title: string;
  /** `reminder`, `debt`, `planned` или `change` (изменение сценария). */
  kind: "reminder" | "debt" | "planned" | "change";
  amount: number;
}

/** Резерв внутри счёта в «Свободно до дохода», в основной валюте. */
export interface ReservePart {
  goalId: string;
  name: string;
  account: string;
  amount: number;
}

/** «Свободно до дохода» (0.27). */
export interface FreeMoney {
  baseCurrency: string;
  today: string;
  /** До какого дня (не включая его). */
  until: string;
  /** Ближайший известный доход; null — считаем до конца месяца. */
  income: ForecastItem | null;
  days: number;
  liquid: number;
  /** Платежи до дохода, суммы положительные. */
  payments: ForecastItem[];
  paymentsTotal: number;
  inflowTotal: number;
  reserves: ReservePart[];
  reservedTotal: number;
  free: number;
  perDay: number;
  missingRates: string[];
}

/** Цель со сроком внутри прогноза: `free` < 0 — к сроку не хватит. */
export interface GoalMark {
  id: string;
  name: string;
  deadline: string;
  month: string;
  need: number;
  closing: number;
  free: number;
}
export interface ForecastAccount {
  id: string;
  name: string;
  included: boolean;
}
export interface ForecastMonth {
  month: string;
  start: string;
  end: string;
  opening: number;
  regularIncome: number;
  regularExpense: number;
  plannedIncome: number;
  plannedExpense: number;
  /** Поправка на сезонность (со знаком), уже входит в `regular*`. */
  seasonIncome: number;
  seasonExpense: number;
  closing: number;
  items: ForecastItem[];
  scenario: { delta: number; closing: number; items: ForecastItem[] } | null;
}

export interface Forecast {
  baseCurrency: string;
  currencySymbol: string;
  minorUnits: number;
  today: string;
  liquid: number;
  historyMonths: number;
  avgIncome: number;
  avgExpense: number;
  excludedCategories: string[];
  /** Учтена сезонность: учёт ведётся не меньше года. */
  seasonal: boolean;
  /** Счета, выключенные из прогноза. */
  excludedAccounts: string[];
  goals: GoalMark[];
  months: ForecastMonth[];
  lowestMonth: string;
  lowestBalance: number;
  shortMonth: string | null;
  cushionTenths: number | null;
  scenarioId: string | null;
  scenarioName: string | null;
  scenarioLowestBalance: number | null;
  scenarioShortMonth: string | null;
  missingRates: string[];
}

export type ChangeKind = "once" | "monthly" | "income_pct" | "expense_pct";

export interface ChangeInput {
  kind: ChangeKind;
  title: string;
  /** Для once и monthly: + доход, − трата. */
  amount: number | null;
  /** Для income_pct и expense_pct: от −100 до 1000. */
  percent: number | null;
  startMonth: string;
  months: number | null;
}

export interface ScenarioChange extends ChangeInput {
  id: string;
}

export interface Scenario {
  id: string;
  name: string;
  changes: ScenarioChange[];
}

export interface FlowNode {
  id: string;
  name: string;
  amount: number;
  children?: FlowNode[];
}

export interface MoneyFlow {
  baseCurrency: string;
  currencySymbol: string;
  minorUnits: number;
  period: Period;
  income: FlowNode[];
  expense: FlowNode[];
  expenseCredits: FlowNode[];
  totalIncome: number;
  totalExpense: number;
  invested: number;
  saved: number;
  missingRates: string[];
}

export interface Valuation {
  date: string;
  value: number;
}

export type InvestPlanMode = "" | "amount" | "percent";

export interface InvestMonth {
  currency: Currency;
  month: string;
  start: string;
  end: string;
  /** onlyMonth — свой план только на этот месяц. */
  plan: { mode: InvestPlanMode; value: number; onlyMonth: boolean; currencyCode: string | null };
  /** План и отложенное выражены в currency. У старого плана без валюты planned отсутствует. */
  planned: number | null;
  income: number;
  incomeCurrency: Currency;
  incomeComplete: boolean;
  /** Отложено: переводы на брокерские счета минус выводы. */
  saved: number;
  savedComplete: boolean;
  percent: number | null;
  missingRates: string[];
}

export interface InvestAccount {
  id: string;
  name: string;
  investKind: InvestKind;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  invested: number;
  value: number;
  result: number;
  valuedOn: string | null;
  history: Valuation[];
}

export interface InvestOverview {
  baseCurrency: string;
  baseSymbol: string;
  accounts: InvestAccount[];
  invested: number;
  value: number;
  result: number;
  /** Результат в десятых процента: 67 = 6,7 %. */
  resultTenths: number | null;
  month: InvestMonth;
  tax: { year: number; contributed: number; limit: number; left: number; deduction: number } | null;
  passiveIncome: number;
  missingRates: string[];
}

export interface FxRow {
  accountId: string;
  name: string;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  startBalance: number;
  endBalance: number;
  startRate: string | null;
  endRate: string | null;
  gain: number | null;
  avgBuyRate: string | null;
  bought: number;
}

export interface FxReport {
  baseCurrency: string;
  baseSymbol: string;
  rows: FxRow[];
  totalGain: number;
  missingRates: string[];
}

export type ViewKind = "transactions" | "report";

/** Черновик операции из строки быстрого ввода или текста SMS банка. */
export interface QuickDraft {
  type: "expense" | "income" | "transfer";
  amount: number | null;
  date: string;
  accountId: string | null;
  toAccountId: string | null;
  categoryId: string | null;
  payee: string | null;
  merchant: string | null;
  ruleId: string | null;
  source: "line" | "sms";
  missing: string[];
  /** Теги из слов с «#»: «леруа 4500 #ремонт». */
  tags: string[];
}

/** Правило автокатегоризации: текст получателя → категория. */
export interface Rule {
  id: string;
  pattern: string;
  categoryId: string;
  categoryName: string;
  kind: "expense" | "income";
  payee: string | null;
}

export interface RuleInput {
  pattern: string;
  categoryId: string;
  payee: string | null;
}

export interface RuleHistorySelection {
  id: string;
  revision: string;
}

export interface RuleHistoryPreview {
  rows: (RuleHistorySelection & {
    date: string;
    accountName: string;
    amount: number;
    currencySymbol: string;
    minorUnits: number;
    oldCategory: string;
    newCategory: string;
    oldPayee: string;
    newPayee: string;
  })[];
  hasMore: boolean;
}

export type AssetKind = "realty" | "vehicle" | "other";

export interface AssetInput {
  name: string;
  kind: AssetKind;
  currencyCode: string;
  value: number;
  date: string;
  note: string | null;
}

export interface Asset {
  id: string;
  name: string;
  kind: AssetKind;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  note: string | null;
  value: number;
  valuedOn: string;
  history: { date: string; value: number }[];
}

export interface EventInput {
  name: string;
  startDate: string;
  endDate: string;
  budget: number | null;
  note: string | null;
}

export interface BudgetEvent {
  id: string;
  name: string;
  startDate: string;
  endDate: string;
  budget: number | null;
  note: string | null;
  spent: number;
  count: number;
  unassigned: number;
  baseSymbol: string;
  baseMinorUnits: number;
  state: "upcoming" | "current" | "past";
  missingRates: string[];
  reminderId: string | null;
}

export interface SplitInput {
  date: string;
  accountId: string;
  categoryId: string;
  payee: string | null;
  note: string | null;
  total: number;
  myShare: number;
  friends: { name: string; amount: number }[];
}

export interface WeekSummary {
  from: string;
  to: string;
  expense: number;
  income: number;
  prevExpense: number;
  noSpendDays: number;
  topCategory: string | null;
  topAmount: number;
  streak: number;
  currencySymbol: string;
  minorUnits: number;
}

export interface SavedView {
  id: string;
  name: string;
  kind: ViewKind;
  /** JSON с параметрами вида. */
  params: string;
}

export interface Setup {
  baseCurrency: string;
  accounts: AccountInput[];
  defaultCategories: boolean;
}

export type Settings = Record<string, string>;

export type Repeat = "once" | "daily" | "weekly" | "monthly" | "yearly";

export const REPEATS: Record<Repeat, string> = {
  once: "Один раз",
  daily: "Ежедневно",
  weekly: "Еженедельно",
  monthly: "Ежемесячно",
  yearly: "Ежегодно",
};

export interface ReminderKey {
  source: "reminder" | "debt";
  refId: string;
  scheduledAt: string;
}

export interface Occurrence {
  amountCurrency: string;
  key: ReminderKey;
  title: string;
  amount: number | null;
  currencySymbol: string;
  minorUnits: number;
  txnType: "expense" | "income" | null;
  accountId: string | null;
  categoryId: string | null;
  note: string | null;
  debtId: string | null;
  dueDate: string | null;
  status: "pending" | "done" | "snoozed" | "dismissed";
  dueAt: string;
  notifiedAt: string | null;
  completedAt: string | null;
  transactionId: string | null;
  /** Проводка выполненного платежа. Дата берётся из операции в журнале. */
  actualPayment: { date: string; type: TxnType } | null;
  /** День и время самого платежа (с учётом переноса). */
  payAt: string;
  linkedActual?: boolean;
  /** Сумма или дата этого платежа изменены отдельно от серии. */
  edited: boolean;
  /** Последний платёж серии с концом. */
  last: boolean;
  /** Сроки «заранее», дней. */
  leadDays: number[];
  /** Сколько не хватит на счёте к платежу. */
  shortfall: number | null;
}

export interface ReminderInput {
  title: string;
  /** «2026-11-10T09:00», местное время. */
  startAt: string;
  repeat: Repeat;
  dayOfMonth: number | null;
  endDate: string | null;
  amount: number | null;
  txnType: "expense" | "income" | null;
  accountId: string | null;
  categoryId: string | null;
  note: string | null;
  /** Сроки «заранее» в днях через запятую: null — как в Настройках, "" — не предупреждать. */
  leadDays?: string | null;
  /** «Повторить N раз» вместо даты конца. */
  count?: number | null;
  /** Последний платёж серии другой суммы. */
  lastAmount?: number | null;
  noteId?: string | null;
  eventId?: string | null;
}

export interface ReminderPaymentCandidate {
  transactionId: string;
  date: string;
  payee: string | null;
  note?: string | null;
  amount: number;
  expectedAmount: number;
  currencySymbol: string;
  minorUnits: number;
  matchReason: "payee" | "category";
  revision: string;
}

export interface ReminderPaymentReview {
  candidates: ReminderPaymentCandidate[];
  moreCandidates: boolean;
  revision: string;
}

export interface ReminderPaymentCreation {
  key: ReminderKey;
  revision: string;
  allowSeparate: boolean;
}

export interface Reminder extends ReminderInput {
  amountCurrency: string;
  minorUnits: number;
  currencySymbol: string;
  id: string;
  active: boolean;
  nextAt: string | null;
}

/** Итог «Оплачено» из напоминания. */
export type Paid = { kind: "transaction"; id: string } | { kind: "marked" } | { kind: "needsForm" };

export interface RemindersOverview {
  overdue: Occurrence[];
  upcoming: Occurrence[];
  done: Occurrence[];
  reminders: Reminder[];
}

export interface NoteInput {
  body: string;
  date: string | null;
  transactionId?: string | null;
  accountId?: string | null;
  debtId?: string | null;
  budgetId?: string | null;
}

export interface Note extends NoteInput {
  id: string;
  link: string | null;
  reminderId: string | null;
  /** Р25: закреплена сверху. */
  pinned: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface NoteFilter {
  query?: string;
  dateFrom?: string;
  dateTo?: string;
  transactionId?: string;
  accountId?: string;
  debtId?: string;
  budgetId?: string;
}

export interface DebtDue {
  debtId: string;
  scheduleId: string;
  counterparty: string;
  direction: Direction;
  payment: number;
  currencySymbol: string;
  minorUnits: number;
  status: ScheduleRow["status"];
}

export interface CalendarDay {
  date: string;
  income: number;
  expense: number;
  debts: DebtDue[];
  reminders: Occurrence[];
  notes: number;
  /** Заметки дня и комментарии к операциям — текст для клетки календаря. */
  memos: string[];
  /** День без трат (прошедший, учёт уже вёлся). */
  noSpend: boolean;
}

export interface CalendarMonth {
  month: string;
  baseCurrency: string;
  currencySymbol: string;
  minorUnits: number;
  days: CalendarDay[];
  income: number;
  expense: number;
  plannedExpense: number;
  plannedIncome: number;
  missingRates: string[];
}

export interface ImportRow {
  line: number;
  date: string;
  type: string;
  account: string;
  accountId?: string | null;
  amount: string;
  /** Сумма отдельного перевода округления, который предстоит создать. */
  rounding?: string;
  roundingCurrency?: string;
  category: string;
  categorySource?: string | null;
  payee: string;
  sourceNote?: string;
  error: string | null;
  duplicate: boolean;
  /** Свяжется с записанной вручную операцией: «19.10 · Питание». */
  linkedTo: string | null;
  /** Возможных совпадений, которые попросят подтверждения. */
  maybe: number;
  /** Возможный повтор с уточнённым временем или другим описанием банка. */
  timeConflict?: {
    canRemember?: boolean;
    remembered?: boolean;
    incomingStamp: string;
    existingStamp: string;
    existingStamps?: string[];
    /** Если описания отличаются, каждому existingStamps[i] соответствует своё описание. */
    existingPayees?: string[];
    existingDeleted?: boolean[];
    payee: string;
  };
  /** Уже загружена расходом или доходом, а это перевод своих денег: станет переводом. */
  toTransfer: boolean;
  transferGroup?: "own" | "externalOwn" | "savings" | "broker" | "other";
  ownerSource?: "rule" | "ask" | "manual";
  unpairedOwnTransfer?: boolean;
}

export interface ImportPreview {
  roundings?: number;
  plannedAccounts?: { id: string; name: string; currencyCode: string; openingDate: string; isBroker?: boolean }[];
  accountsToRestore?: { id: string; name: string; currencyCode: string; lines: number[] }[];
  /** Номер строки → закрытый счёт, на который поступит округление покупки. */
  roundingTargets?: Record<number, string>;
  accountIssues?: {
    sourceName: string;
    currencyCode: string;
    reason: "archived" | "currencyMismatch" | "ambiguous" | "conflictingHistory" | "unknownCurrency" | "brokerConflict";
    message: string;
    accounts: { id: string; name: string; currencyCode: string }[];
  }[];
  needsFallbackAccount?: boolean;
  analyticsRows?: number;
  fileDigest: string;
  rows: ImportRow[];
  matches?: Record<number, MatchSide[]>;
  valid: number;
  errors: number;
  duplicates: number;
  /** Строки, которые сами свяжутся с ручными записями. */
  linked: number;
  /** Строки с возможными совпадениями на подтверждение. */
  doubtful: number;
  /** «Сбер», «Т-Банк»; null — CSV по шаблону. */
  bank: string | null;
  accountId: string | null;
  /** Строки «Между своими счетами» в выписке банка. */
  selfTransfers: number;
  needsTransferChoice: boolean;
  /** Второй свой счёт для таких переводов (выбранный или запомненный). */
  selfAccountId: string | null;
  /** Уже загруженные расходом или доходом строки, которые станут переводами. */
  toTransfers: number;
}

export type CsvEncoding = "utf8" | "windows1251";
export type CsvDelimiter = "semicolon" | "comma" | "tab";
export type CsvDateFormat = "standard" | "dayFirstSlash" | "monthFirstSlash";

export interface CsvSample {
  headers: string[];
  rows: string[][];
  encoding: CsvEncoding;
  delimiter: CsvDelimiter;
}

export type BankImportDecision =
  | { action: "link"; transactionId: string }
  | { action: "add" }
  | { action: "skip" }
  | { action: "rememberSkip" };

export interface ImportImpactRequest {
  path: string;
  fileDigest: string;
  accountId: string | null;
  csvMapping: CsvMapping | null;
  transferOverrides: Record<number, string>;
  restoreArchivedAccounts: boolean;
  bankDecisions: Record<number, BankImportDecision>;
  reviewLine: number | null;
}

export interface ImportChanges {
  baseCurrency: string;
  income: number;
  expense: number;
  missingRates: string[];
  bank: {
    income: number;
    expense: number;
    missingRates: string[];
    withoutTransfers: boolean;
  } | null;
  accounts: {
    id: string;
    name: string;
    currencyCode: string;
    minorUnits: number;
    before: number;
    delta: number;
    after: number;
  }[];
}

export interface ImportImpact {
  totals: ImportChanges;
  /** Решение по текущей строке против пропуска. До выбора — пример добавления. */
  row: ImportChanges | null;
}

export interface CsvMapping {
  headers: string[];
  encoding: CsvEncoding;
  delimiter: CsvDelimiter;
  dateFormat: CsvDateFormat;
  date: number;
  amount: { kind: "signed"; column: number } | { kind: "debitCredit"; debit: number; credit: number };
  payee: number | null;
  note: number | null;
  currency: number | null;
}

export interface CsvProfile {
  id: string;
  name: string;
  accountId: string;
  mapping: CsvMapping;
}

export type CsvImportOptions = CsvMapping & { decisions: Record<number, boolean> };

export interface BackupStatus {
  lastBackupAt: string | null;
  autobackupDir: string;
  autobackupKeep: string;
  reminderDue: boolean;
  defaultName: string;
}

/** Папка сохранности: копия базы, прошлые копии и Excel-зеркало. */
export interface VaultStatus {
  on: boolean;
  dir: string;
  defaultDir: string;
  custom: boolean;
  syncedAt: string | null;
  error: string | null;
  keep: string;
  /** Последняя копия, прошедшая проверку восстановления. */
  verified: VerifiedBackup | null;
  /** Ошибка последней проверки восстановления. */
  verifyError: string | null;
  /** Когда была эта ошибка (UTC): она относится к копиям, сделанным до неё. */
  verifyFailedAt: string | null;
}

export interface VerifiedBackup {
  path: string;
  checkedAt: string;
  schemaVersion: number;
  accounts: number;
  transactions: number;
  lastDate: string | null;
}

export interface VaultPlace {
  label: string;
  path: string;
}

/** Данные, найденные для переноса: копия `.ptreasury` или «Все данные.xlsx». */
export interface VaultFound {
  path: string;
  name: string;
  kind: "copy" | "excel";
  accounts: number;
  transactions: number;
  lastDate: string | null;
  savedAt: string | null;
  folder: string | null;
}

export interface VaultPreview extends VaultFound {
  fileDigest: string;
}

export interface BackupInfo {
  path: string;
  fileDigest: string;
  schemaVersion: number;
  accounts: number;
  transactions: number;
  lastDate: string | null;
}

export interface UpdateInfo {
  configured: boolean;
  current: string;
  version: string | null;
  notes: string | null;
}

export interface TemplateInput {
  name: string;
  type: "expense" | "income" | "transfer";
  amount: number | null;
  accountId: string | null;
  toAccountId: string | null;
  categoryId: string | null;
  payee: string | null;
  note: string | null;
}

export interface Template extends TemplateInput {
  id: string;
  currencySymbol: string | null;
  minorUnits: number;
  /** Хватает данных, чтобы создать операцию сразу. */
  complete: boolean;
  useCount: number;
}

export interface UndoStep {
  id: number;
  label: string;
}

export interface UndoState {
  undo: UndoStep | null;
  redo: UndoStep | null;
}

export interface GoalInput {
  name: string;
  target: number;
  currencyCode: string;
  accountId: string | null;
  deadline: string | null;
  /** Резерв: деньги лежат на обычном счёте вместе с остальными. */
  reserve?: boolean;
}

export type GoalStatus = "reached" | "on_track" | "behind" | "no_pace";
export type GoalFunding =
  | { mode: "off" }
  | { mode: "monthly"; amount: number }
  | { mode: "refill" };

export interface Goal {
  id: string;
  name: string;
  target: number;
  currencyCode: string;
  currencySymbol: string;
  minorUnits: number;
  accountId: string | null;
  accountName: string | null;
  deadline: string | null;
  /** Резерв внутри счёта `accountId`: отложенное отмечается вручную. */
  reserve: boolean;
  saved: number;
  percent: number;
  remaining: number;
  pacePerMonth: number | null;
  forecastDate: string | null;
  /** Больше 100 лет при нынешнем темпе: даты нет. */
  forecastFar: boolean;
  needPerMonth: number | null;
  fundingMode: "monthly" | "refill" | null;
  monthlyAmount: number | null;
  needThisPeriod: number | null;
  status: GoalStatus;
  missingRate: boolean;
  /** Р26: место в очереди (1 — самая важная), 0 — не задано. */
  priority: number;
  /** Р26: доля свободных денег, сотые процента. */
  shareBp: number | null;
}

/** Р26: подсказка, как разложить свободные деньги по целям. */
export interface GoalSplit {
  baseCurrency: string;
  total: number;
  mode: "share" | "priority";
  parts: { goalId: string; name: string; amount: number }[];
  left: number;
  skipped: string[];
}

export type SubPeriod = "week" | "month" | "quarter" | "year";

export const SUB_PERIODS: Record<SubPeriod, string> = {
  week: "в неделю",
  month: "в месяц",
  quarter: "в квартал",
  year: "в год",
};

export type SubscriptionState = "active" | "paused" | "cancelled";
export interface Subscription {
  state: SubscriptionState;
  key: string;
  payee: string;
  currencyCode: string;
  paymentIds: string[];
  categoryName: string | null;
  period: SubPeriod;
  amount: number;
  currencySymbol: string;
  minorUnits: number;
  baseAmount: number | null;
  yearly: number | null;
  count: number;
  lastDate: string;
  nextDate: string;
  hidden: boolean;
}

export interface SubscriptionsReport {
  tracked: { key: string; currencyCode: string; payee: string; state: SubscriptionState; markedOn: string; charges: string[]; chargeCount: number }[];
  baseCurrency: string;
  items: Subscription[];
  yearlyTotal: number;
  monthlyTotal: number;
}

export interface YearReview {
  year: number;
  baseCurrency: string;
  income: number;
  expense: number;
  savingsRate: number | null;
  prevIncome: number;
  prevExpense: number;
  months: MonthRow[];
  bestMonth: string | null;
  costliestMonth: string | null;
  topCategories: CategoryItem[];
  biggestPurchase: { date: string; amount: number; payee: string | null; categoryName: string | null } | null;
  topPayee: { name: string; count: number; amount: number } | null;
  noSpendDays: number;
  days: number;
  transactionCount: number;
  missingRates: string[];
}

export interface SearchHit {
  /** `tag` — открыть операции с тегом (id тега). */
  kind: "note" | "event" | "debt" | "asset" | "goal" | "tag";
  id: string;
  title: string;
  detail: string | null;
}

export interface ImportFileResult {
  name: string;
  added: number;
  linked: number;
  suggested: number;
  skipped: number;
  error: string | null;
}

export interface ScanResult {
  files: ImportFileResult[];
  added: number;
}

// --- 0.22 «Понятные цифры» ---

/** Итог импорта (вручную или из папки). */
export interface ImportSaved {
  statementAccounts?: { accountId: string; date: string }[];
  analyticsRows?: number;
  restoredAccounts?: number;
  importId: string;
  added: number;
  /** Строки, сами связанные с записанными вручную операциями. */
  linked: number;
  /** Возможные совпадения на подтверждение. */
  suggested: number;
  /** Уже загруженные расходом или доходом строки, ставшие переводами. */
  converted: number;
  /** Зачисления из прошлых загрузок, для которых нашлись покупки. В added не входят. */
  matchedRefunds: number;
}

/** Уже загруженное зачисление, для которого подходят несколько покупок. */
export interface ImportRefundChoice {
  importId: string;
  creditId: string;
  date: string;
  amount: number;
  payee: string;
  account: string;
  currencyCode: string;
  purchases: {
    id: string;
    date: string;
    sourceStamp: string | null;
    amount: number;
    remaining: number;
  }[];
}

/** Запись истории импорта. */
export interface ImportBatch {
  id: string;
  createdAt: string;
  origin: "manual" | "folder";
  fileName: string;
  bank: string | null;
  added: number;
  linked: number;
  skipped: number;
  /** Операций импорта сейчас в базе. */
  present: number;
  /** Из них изменены после импорта. */
  edited: number;
  pending: number;
  undoneAt: string | null;
}

export interface MatchSide {
  unpairedOwnTransfer?: boolean;
  linkBlockedReason?: string | null;
  id: string;
  type: string;
  date: string;
  amount: number;
  accountId: string;
  account: string;
  toAccount: string | null;
  toAccountId: string | null;
  toAmount: number | null;
  toCurrency: string | null;
  currency: string;
  category: string | null;
  payee: string | null;
  note: string | null;
  parts: number;
  tags: number;
  imported: boolean;
}

/** Возможное совпадение: same — одна операция, transfer — две стороны перевода. */
export interface ImportSuggestion {
  id: string;
  importId: string;
  kind: "same" | "transfer";
  new: MatchSide;
  old: MatchSide;
}

export interface AccountPart {
  id: string;
  name: string;
  currency: string;
  balance: number;
  converted: number | null;
  status: "in" | "excluded" | "no_rate";
}

export interface BalanceExplain {
  baseCurrency: string;
  total: number;
  accounts: AccountPart[];
}

export interface CategoryPart {
  categoryId: string;
  name: string;
  amount: number;
  count: number;
}

export interface PeriodExplain {
  baseCurrency: string;
  total: number;
  categories: CategoryPart[];
  count: number;
  spreadParts: number;
  spreadAmount: number;
  splitParts: number;
  missingRates: string[];
  /** Валюты операций, пересчитанные в основную (кроме неё самой). */
  currencies: string[];
  planned: number;
  transfers: number;
  adjustments: number;
}

// --- 0.16 «Быстрые победы» ---

/** Дополнения формы операции: «Учитывать по месяцам» и теги. */
export interface TxnExtra {
  /** 2–24 или null — в месяце траты. Только для расхода. */
  spreadMonths: number | null;
  tags: string[];
}

/** Итог выделенных или найденных операций в основной валюте (Г1). */
export interface Sums {
  daily?: Record<string, { total: number; expense: number; missingRate: boolean }>;
  baseCurrency: string;
  count: number;
  expense: number;
  income: number;
  /** Доходы − расходы. */
  total: number;
  missingRates: string[];
}

export interface StatementInput {
  importId: string | null;
  rows: {
    accountId: string; date: string; actualBalance: number | null;
    revision?: string | null; fullHistory?: boolean; action?: "confirm" | "setOpening";
  }[];
}

export interface StatementRow {
  accountId: string; date: string; actualBalance: number | null;
  balance: number; openingBalance: number; openingDate: string; difference: number | null;
  revision: string; suggestedOpening: number | null; reason: string | null;
  credited: number; debited: number; transfersIn: number; transfersOut: number;
  refunds: number; roundings: number; adjustments: number; afterDate: number;
}

export interface ReviewScope {
  from?: string | null; to?: string | null; accountId?: string | null;
}

export interface ComparisonInput extends ReviewScope {
  withoutTransfers: boolean;
  counted: boolean;
}

export interface ComparisonRow {
  ids: string[]; date: string; payee: string | null; reason: string;
  regularIncome: number; regularExpense: number; bankIncome: number; bankExpense: number;
}

export interface TotalsComparison {
  regular: Sums; bank: Sums; rows: ComparisonRow[];
}

export interface TransferRule {
  id: string; revision: string; accountId: string; currencyCode: string;
  income: boolean; payee: string; category: string; own: boolean; askOnly: boolean;
}

export interface UnclearTransfer {
  importId: string | null;
  canRemember: boolean;
  category: string; rule: TransferRule | null; decisionSource: "manual" | "rule" | null; askOnly: boolean;
  sourceStamp: string | null;
  id: string; date: string; accountId: string; payee: string; amount: number; currencyCode: string;
  decision: boolean | null; revision: string;
  bankIfOwn: boolean; bankIfPerson: boolean; bankIfUnknown: boolean; regularIfPerson: boolean; bankTransfer: boolean;
}

export interface BankSums extends Sums {
  expenseByCategory?: Record<string, number>;
  sourceRows: number;
  countedRows: number;
  manualRows: number;
}

/** Результат массового действия (Г2). */
export interface BulkResult {
  changed: number;
  /** Пропущено: переводы и корректировки при смене категории, платежи по долгам, другая валюта. */
  skipped: number;
}

export interface ReceiptPartInput {
  categoryId: string;
  amount: number;
  note?: string | null;
}

export interface ReceiptInput {
  date: string;
  accountId: string;
  payee: string | null;
  note: string | null;
  /** Сумма чека; сумма строк должна быть равна ей. */
  total: number;
  parts: ReceiptPartInput[];
  tags?: string[];
  /** Событие всего чека; null снимает привязку при сохранении. */
  eventId?: string | null;
}

export interface ReceiptPart {
  id: string;
  categoryId: string;
  categoryName: string;
  amount: number;
  note: string | null;
}

/** Запись истории изменений операции. */
export interface TxnChange {
  /** Когда (UTC, ISO 8601). */
  at: string;
  kind: "update" | "delete";
  fields: { field: string; before: string; after: string; money: boolean }[];
}

export interface TxnHistory {
  /** Когда добавлена (UTC); null, если операции уже нет. */
  createdAt: string | null;
  imported: boolean;
  changes: TxnChange[];
}

export interface Receipt {
  splitId: string;
  date: string;
  accountId: string;
  payee: string | null;
  total: number;
  eventId: string | null;
  tags: string[];
  parts: ReceiptPart[];
}

export interface Tag {
  id: string;
  name: string;
  count: number;
}

export interface TagReport {
  tagId: string;
  name: string;
  baseCurrency: string;
  from: string;
  to: string;
  expense: number;
  income: number;
  count: number;
  byCategory: { categoryId: string; name: string; amount: number }[];
  byMonth: { month: string; expense: number; income: number }[];
  missingRates: string[];
}

/** Сравнение категории с обычным (А2). */
export interface UsualRow {
  categoryId: string;
  parentId: string | null;
  name: string;
  current: number;
  usual: number;
  diff: number;
  /** +34 или −40; null, если обычно 0. */
  percent: number | null;
  /** Разница ≥ 25 % и ≥ 1 000 в основной валюте. */
  notable: boolean;
}

export interface UsualReport {
  month: string;
  baseCurrency: string;
  baseSymbol: string;
  from: string;
  to: string;
  /** 0 — истории нет, сравнение не показывается. */
  monthsCounted: number;
  items: UsualRow[];
  /** «Необычно в этом месяце»: до трёх верхних категорий. */
  home: UsualRow[];
  missingRates: string[];
}

/** Строка карточки «Проверьте» (А3). */
export interface Check {
  key: string;
  kind: "duplicate" | "large" | "price";
  title: string;
  detail: string;
  date: string;
  transactionId: string;
  /** У дубля — операция для «Удалить второй». */
  secondId: string | null;
}

/** Предупреждение бюджета: что случилось, почему и за какой период. */
export interface BudgetWarning {
  key: string;
  month: string;
  categoryId: string;
  categoryName: string;
  level: 80 | 100;
  actual: number;
  limit: number;
  percent: number;
  text: string;
  reason: string;
  start: string;
  end: string;
}

/** Чистые активы на конец месяца (В3). */
export interface NetWorthPoint {
  month: string;
  date: string;
  cash: number;
  investments: number;
  assets: number;
  owedToMe: number;
  iOwe: number;
  net: number;
  change: number | null;
}

export interface NetWorthHistory {
  baseCurrency: string;
  baseSymbol: string;
  points: NetWorthPoint[];
  missingRates: string[];
}

export const isTauri = () => "__TAURI_INTERNALS__" in window;

export const api = {
  observeFreeMoney: (expected: Pick<FreeMoney, "today" | "until" | "baseCurrency" | "free" | "liquid" | "paymentsTotal" | "inflowTotal" | "reservedTotal">) =>
    invoke<import("./freeView").Comparison | null>("observe_free_money", { expected }),
  simulateDays: (input: import("./simulation").SimulationInput) => invoke<import("./simulation").Simulation>("simulate_days", { input }),
  appInfo: () => invoke<AppInfo>("app_info"),
  storageFootprint: () => invoke<StorageFootprint>("storage_footprint"),
  syncAppearanceIcon: (palette: UiPalette, theme: Exclude<Theme, "system">) =>
    invoke<void>("sync_appearance_icon", { palette, theme }),
  dragThreshold: () => invoke<[number, number] | null>("drag_threshold"),
  getSettings: () => invoke<Settings>("get_settings"),
  setSetting: async (key: string, value: string) => {
    await invoke<void>("set_setting", { key, value });
    rememberSavedSetting(key);
  },
  listCurrencies: () => invoke<Currency[]>("list_currencies"),
  listAllCurrencies: () => invoke<Currency[]>("list_currencies", { all: true }),
  listRates: () => invoke<ExchangeRate[]>("list_rates"),
  ratesOverview: (date: string) => invoke<RatesOverview>("rates_overview", { date }),
  setRate: (date: string, from: string, to: string, rate: string) => invoke<void>("set_rate", { date, from, to, rate }),
  deleteRate: (date: string, from: string, to: string) => invoke<void>("delete_rate", { date, from, to }),
  rateOn: (from: string, to: string, date: string) => invoke<string | null>("rate_on", { from, to, date }),
  loadCbrRates: (date: string) => invoke<CbrImport>("load_cbr_rates", { date }),
  /** Автозагрузка курсов раз в день; `null` — выключена или сегодня уже была. */
  autoCbrRates: (date: string) => invoke<CbrImport | null>("auto_cbr_rates", { date }),
  finishOnboarding: (setup: Setup) => invoke<void>("finish_onboarding", { setup }),
  seedDemo: () => invoke<void>("seed_demo"),
  clearDemo: () => invoke<void>("clear_demo"),
  listAccounts: (includeArchived = false) => invoke<Account[]>("list_accounts", { includeArchived }),
  createAccount: (input: AccountInput, options?: AccountOptions) => invoke<string>("create_account", { input, options }),
  updateAccount: (id: string, input: AccountInput, options?: AccountOptions) => invoke<void>("update_account", { id, input, options }),
  archiveAccount: (id: string, archived: boolean) => invoke<void>("archive_account", { id, archived }),
  setAccountIncludes: (id: string, inTotal: boolean, inBudget: boolean, inForecast: boolean) =>
    invoke<void>("set_account_includes", { id, inTotal, inBudget, inForecast }),
  setAccountLook: (id: string, icon: string | null, color: string | null) => invoke<void>("set_account_look", { id, icon, color }),
  setAccountGroup: (id: string, groupId: string | null) => invoke<void>("set_account_group", { id, groupId }),
  moveAccount: (id: string, groupId: string | null, beforeId: string | null) =>
    invoke<void>("move_account", { id, groupId, beforeId }),
  reorderAccounts: (ids: string[]) => invoke<void>("reorder_accounts", { ids }),
  listAccountGroups: (today: string) => invoke<AccountGroup[]>("list_account_groups", { today }),
  createAccountGroup: (name: string) => invoke<string>("create_account_group", { name }),
  renameAccountGroup: (id: string, name: string) => invoke<void>("rename_account_group", { id, name }),
  deleteAccountGroup: (id: string) => invoke<void>("delete_account_group", { id }),
  reorderAccountGroups: (ids: string[]) => invoke<void>("reorder_account_groups", { ids }),
  adjustBalance: (id: string, actualBalance: number, date: string, note: string | null) =>
    invoke<string | null>("adjust_balance", { id, actualBalance, date, note }),
  statementPreview: (input: StatementInput) => invoke<StatementRow[]>("statement_preview", { input }),
  completeStatement: (input: StatementInput) => invoke<void>("complete_statement", { input }),
  previewBankRefunds: (input: BankScreen, selected: string[]) =>
    invoke<BankPreview>("preview_bank_refunds", { input, selected }),
  confirmBankRefunds: (input: BankScreen, selected: string[], revision: string) =>
    invoke<void>("confirm_bank_refunds", { input, selected, revision }),
  compareBankScreen: (input: BankScreen) =>
    invoke<import("./guidance").BankMatch>("compare_bank_screen", { input }),
  dailyOutlook: (excluded?: string[]) => invoke<import("./guidance").Outlook>("daily_outlook", { excluded: excluded ?? null }),
  weeklyDigest: () => invoke<import("./guidance").Digest>("weekly_digest"),
  accountCoverage: () => invoke<import("./guidance").Coverage[]>("account_coverage"),
  compareTotals: (input: ComparisonInput) => invoke<TotalsComparison>("compare_totals", { input }),
  unclearTransfers: (scope: ReviewScope) => invoke<UnclearTransfer[]>("unclear_transfers", { scope }),
  similarTransfers: (id: string, revision: string) => invoke<UnclearTransfer[]>("similar_transfers", { id, revision }),
  saveTransferChoice: (input: {
    id: string; revision: string; own: boolean; remember: boolean;
    selection: { id: string; revision: string }[];
  }) => invoke<void>("save_transfer_choice", { input }),
  listTransferRules: () => invoke<TransferRule[]>("list_transfer_rules"),
  changeTransferRule: (id: string, revision: string, own: boolean | null) =>
    invoke<void>("change_transfer_rule", { id, revision, own }),
  clarifyTransfer: (id: string, revision: string, own: boolean | null) =>
    invoke<void>("clarify_transfer", { id, revision, own }),
  reconciliationPreview: (id: string, date: string) =>
    invoke<{ date: string; balance: number; revision: string; openingDate: string }>("reconciliation_preview", { id, date }),
  listReconciliations: () => invoke<{ accountId: string; date: string; balance: number; stale: boolean }[]>("list_reconciliations"),
  completeReconciliation: (id: string, date: string, actualBalance: number, revision: string) =>
    invoke<void>("complete_reconciliation", { id, date, actualBalance, revision }),
  adjustBalanceChecked: (id: string, date: string, actualBalance: number, revision: string) =>
    invoke<string | null>("adjust_balance_checked", { id, date, actualBalance, revision }),
  totals: (date: string) => invoke<Totals>("totals", { date }),
  listCategories: (includeArchived = false) => invoke<Category[]>("list_categories", { includeArchived }),
  createCategory: (input: { name: string; kind: CategoryKind; parentId: string | null }, look: { icon: string | null; color: string | null } = { icon: null, color: null }) =>
    invoke<string>("create_category", { input, icon: look.icon, color: look.color }),
  updateCategory: (id: string, name: string, parentId: string | null, look: { icon: string | null; color: string | null }) =>
    invoke<void>("update_category", { id, name, parentId, icon: look.icon, color: look.color }),
  categoryRenamePreview: () => invoke<CategoryRename[]>("category_rename_preview"),
  categoryRenameApply: (ids: string[]) => invoke<number>("category_rename_apply", { ids }),
  archiveCategory: (id: string, archived: boolean) => invoke<void>("archive_category", { id, archived }),
  setCategorySpendingExcluded: (id: string, excluded: boolean) =>
    invoke<void>("set_category_spending_excluded", { id, excluded }),
  deleteCategory: (id: string, moveTo: string | null) => invoke<void>("delete_category", { id, moveTo }),
  mergeCategories: (from: string, into: string) => invoke<void>("merge_categories", { from, into }),
  listTransactions: (filter: TxnFilter) => invoke<Page>("list_transactions", { filter }),
  getTransaction: (id: string) => invoke<Txn>("get_transaction", { id }),
  setTransactionSpendingExcluded: (id: string, excluded: boolean) =>
    invoke<void>("set_transaction_spending_excluded", { id, excluded }),
  setBankOperationIncluded: (id: string, accountId: string | null, included: boolean | null) =>
    invoke<void>("set_bank_operation_included", { id, accountId, included }),
  createTransaction: (input: TxnInput, eventId: string | null = null) => invoke<string>("create_transaction", { input, eventId }),
  moveTransaction: (id: string, date: string) => invoke<void>("move_transaction", { id, date }),
  splitExpense: (input: SplitInput, reminder?: ReminderPaymentCreation) =>
    invoke<{ expenseId: string | null; debtIds: string[] }>("split_expense", { input, reminder: reminder ?? null }),
  updateTransaction: (id: string, input: TxnInput) => invoke<void>("update_transaction", { id, input }),
  setUnpairedOwnTransfer: (id: string, own: boolean) => invoke<void>("set_unpaired_own_transfer", { id, own }),
  deleteTransaction: (id: string) => invoke<void>("delete_transaction", { id }),
  payeeHints: (kind: TxnType, query: string) => invoke<PayeeHint[]>("payee_hints", { kind, query }),
  transactionDefaults: (kind: TxnType) => invoke<Defaults>("transaction_defaults", { kind }),
  periodSummary: (from: string, to: string) => invoke<PeriodSummary>("period_summary", { from, to }),
  reportPeriod: (kind: ReportPeriodKind, month: string) => invoke<Period>("report_period", { kind, month }),
  reportHabits: (kind: ReportPeriodKind | "custom", from: string, to: string, fewerVisits: number, smallLimit?: number) =>
    invoke<import("./habits").HabitsReport>("report_habits", { kind, from, to, fewerVisits, smallLimit: smallLimit ?? null }),
  /** Р12: filter — отбор по счёту и тегу. */
  reportByCategory: (kind: CategoryKind, from: string, to: string, filter?: ReportFilter) => invoke<CategoryReport>("report_by_category", { kind, from, to, filter: filter ?? null }),
  comparePeriods: (kind: CategoryKind, by: CompareBy, periods: ComparePeriods) => invoke<Comparison>("compare_periods", { kind, by, periods }),
  reportByMonth: (fromMonth: string, toMonth: string, filter?: ReportFilter) => invoke<MonthsReport>("report_by_month", { fromMonth, toMonth, filter: filter ?? null }),
  reportBalances: (date: string) => invoke<BalancesReport>("report_balances", { date }),
  calcLoan: (input: LoanInput) => invoke<Schedule>("calc_loan", { input }),
  compareLoans: (input: LoanInput) => invoke<{ annuity: Schedule; differentiated: Schedule }>("compare_loans", { input }),
  listDebts: () => invoke<DebtCard[]>("list_debts"),
  /** Р17: «сначала дорогие» (costly) или «сначала маленькие» (small), extra — лишнее в месяц. */
  debtPayoff: (extra: number, strategy: "costly" | "small") => invoke<Payoff>("debt_payoff", { extra, strategy }),
  getDebt: (id: string) => invoke<DebtDetail>("get_debt", { id }),
  debtRemindDays: (id: string) => invoke<number | null>("debt_remind_days", { id }),
  setDebtRemindDays: (id: string, days: number | null) => invoke<void>("set_debt_remind_days", { id, days }),
  debtSummary: () => invoke<DebtSummary>("debt_summary"),
  createDebt: (input: DebtInput) => invoke<string>("create_debt", { input }),
  updateDebtInfo: (id: string, counterparty: string, note: string | null) => invoke<void>("update_debt_info", { id, counterparty, note }),
  deleteDebt: (id: string) => invoke<void>("delete_debt", { id }),
  payDebt: (id: string, input: PaymentInput) => invoke<string>("pay_debt", { id, input }),
  deleteDebtPayment: (paymentId: string) => invoke<void>("delete_debt_payment", { paymentId }),
  planLoan: (input: CalcInput) => invoke<CalcResult>("plan_loan", { input }),
  updateDebtTerms: (id: string, input: TermsInput) => invoke<void>("update_debt_terms", { id, input }),
  addDebtRateChange: (id: string, input: RateChangeInput) => invoke<string>("add_debt_rate_change", { id, input }),
  deleteDebtRateChange: (rateChangeId: string) => invoke<void>("delete_debt_rate_change", { rateChangeId }),
  addDebtHoliday: (id: string, input: HolidayInput) => invoke<string>("add_debt_holiday", { id, input }),
  deleteDebtHoliday: (holidayId: string) => invoke<void>("delete_debt_holiday", { holidayId }),
  setDebtRowAmount: (id: string, input: RowAmountInput) => invoke<string>("set_debt_row_amount", { id, input }),
  deleteDebtRowAmount: (rowAmountId: string) => invoke<void>("delete_debt_row_amount", { rowAmountId }),
  setDebtPlannedEarly: (id: string, list: PlannedEarlyInput[]) => invoke<void>("set_debt_planned_early", { id, list }),
  quoteDebtPayment: (id: string, input: QuoteInput) => invoke<Quote>("quote_debt_payment", { id, input }),
  debtForecast: (id: string) => invoke<Forecast>("debt_forecast", { id }),
  debtVersions: (id: string) => invoke<DebtVersions>("debt_versions", { id }),
  debtScheduleDoc: (id: string, withForecast: boolean) => invoke<ScheduleDoc>("debt_schedule_doc", { id, withForecast }),
  calcScheduleDoc: (input: CalcInput, currencyCode: string | null) => invoke<ScheduleDoc>("calc_schedule_doc", { input, currencyCode }),
  exportScheduleXlsx: (path: string, doc: ScheduleDoc) => invoke<void>("export_schedule_xlsx", { path, doc }),
  exportSchedulePdf: (path: string, doc: ScheduleDoc) => invoke<void>("export_schedule_pdf", { path, doc }),
  previewDebtTerms: (id: string, input: TermsInput) => invoke<TermsPreview>("preview_debt_terms", { id, input }),
  previewDebtChange: (id: string, input: LoanChangeInput) => invoke<LoanCompare>("preview_debt_change", { id, input }),
  getBudget: (month: string) => invoke<Budget>("get_budget", { month }),
  monthOf: (date: string) => invoke<Period>("month_of", { date }),
  createBudget: (month: string, copyPrevious: boolean) => invoke<string>("create_budget", { month, copyPrevious }),
  setBudgetLimit: (budgetId: string, categoryId: string, limit: number | null) =>
    invoke<void>("set_budget_limit", { budgetId, categoryId, limit }),
  setBudgetRollover: (budgetId: string, categoryId: string, on: boolean) => invoke<void>("set_budget_rollover", { budgetId, categoryId, on }),
  setBudgetLimitKind: (budgetId: string, categoryId: string, kind: LimitKind, value: number) =>
    invoke<void>("set_budget_limit_kind", { budgetId, categoryId, kind, value }),
  coverBudgetOverspend: (input: { month: string; budgetId: string; from: string; to: string; amount: number; fromLimit: number; toLimit: number; fromRemaining: number }) =>
    invoke<void>("cover_budget_overspend", { input }),
  copyBudgetForward: (month: string, months: number, overwrite: boolean) => invoke<CopyResult>("copy_budget_forward", { month, months, overwrite }),
  budgetYear: (year: number) => invoke<YearBudget>("budget_year", { year }),
  listBudgetGroups: () => invoke<BudgetGroup[]>("list_budget_groups"),
  createBudgetGroup: (name: string, shareBp: number | null) => invoke<string>("create_budget_group", { name, shareBp }),
  updateBudgetGroup: (id: string, name: string, shareBp: number | null) => invoke<void>("update_budget_group", { id, name, shareBp }),
  deleteBudgetGroup: (id: string) => invoke<void>("delete_budget_group", { id }),
  setCategoryBudgetGroup: (categoryId: string, groupId: string | null) => invoke<void>("set_category_budget_group", { categoryId, groupId }),
  applyBudgetTemplate: () => invoke<string[]>("apply_budget_template"),
  homeRange: (today: string, weekSunday: boolean) => invoke<HomeRange>("home_range", { today, weekSunday }),
  figureValues: (today: string, weekSunday: boolean) => invoke<FigureValue[]>("figure_values", { today, weekSunday }),
  saveFigures: (figures: Figure[]) => invoke<void>("save_figures", { figures }),
  setBudgetNote: (budgetId: string, note: string | null) => invoke<void>("set_budget_note", { budgetId, note }),
  deleteBudget: (budgetId: string) => invoke<void>("delete_budget", { budgetId }),
  fillBudget: (budgetId: string, mode: FillMode, categoryId: string | null = null) =>
    invoke<number>("fill_budget", { budgetId, mode, categoryId }),
  cushion: () => invoke<Cushion>("cushion"),
  /** Р15: months — горизонт 3, 6, 12, 24 или 60 месяцев (по умолчанию 12). */
  forecast: (scenarioId: string | null, months?: number) => invoke<Forecast>("forecast", { scenarioId, months: months ?? null }),
  listScenarios: () => invoke<Scenario[]>("list_scenarios"),
  forecastAccounts: () => invoke<ForecastAccount[]>("forecast_accounts"),
  setForecastExcluded: (ids: string[]) => invoke<void>("set_forecast_excluded", { ids }),
  createScenario: (input: { name: string; changes: ChangeInput[] }) => invoke<string>("create_scenario", { input }),
  updateScenario: (id: string, input: { name: string; changes: ChangeInput[] }) => invoke<void>("update_scenario", { id, input }),
  deleteScenario: (id: string) => invoke<void>("delete_scenario", { id }),
  moneyFlow: (kind: "month" | "year", month: string) => invoke<MoneyFlow>("money_flow", { kind, month }),
  investOverview: () => invoke<InvestOverview>("invest_overview"),
  investMonth: (month: string) => invoke<InvestMonth>("invest_month", { month }),
  setInvestValue: (accountId: string, date: string, value: number) => invoke<void>("set_invest_value", { accountId, date, value }),
  deleteInvestValue: (accountId: string, date: string) => invoke<void>("delete_invest_value", { accountId, date }),
  /** С `month` — план только на этот месяц, без — общий на каждый месяц. */
  setInvestPlan: (mode: InvestPlanMode, value: number, month: string | null = null, currencyCode: string | null = null) => invoke<void>("set_invest_plan", { mode, value, month, currencyCode }),
  confirmInvestPlanCurrency: (month: string | null, expectedValue: number, currencyCode: string) => invoke<void>("confirm_invest_plan_currency", { month, expectedValue, currencyCode }),
  clearInvestMonthPlan: (month: string) => invoke<void>("clear_invest_month_plan", { month }),
  reportFx: (from: string, to: string) => invoke<FxReport>("report_fx", { from, to }),
  listViews: (kind: ViewKind | null = null) => invoke<SavedView[]>("list_views", { kind }),
  createView: (name: string, kind: ViewKind, params: unknown) =>
    invoke<string>("create_view", { input: { name, kind, params: JSON.stringify(params) } }),
  deleteView: (id: string) => invoke<void>("delete_view", { id }),
  quickParse: (text: string) => invoke<QuickDraft>("quick_parse", { text }),
  rememberRule: (merchant: string, categoryId: string, payee: string | null) =>
    invoke<string>("remember_rule", { merchant, categoryId, payee }),
  listRules: () => invoke<Rule[]>("list_rules"),
  createRule: (input: RuleInput) => invoke<string>("create_rule", { input }),
  deleteRule: (id: string) => invoke<void>("delete_rule", { id }),
  ruleHistoryPreview: (id: string) => invoke<RuleHistoryPreview>("rule_history_preview", { id }),
  applyRuleHistory: (id: string, selection: RuleHistorySelection[]) =>
    invoke<number>("apply_rule_history", { id, selection }),
  openQuick: () => invoke<void>("open_quick"),
  hideQuick: (saved: boolean) => invoke<void>("hide_quick", { saved }),
  setQuickHotkey: async (hotkey: string) => {
    await invoke<void>("set_quick_hotkey", { hotkey });
    rememberSavedSetting("quick_hotkey");
  },
  listAssets: () => invoke<Asset[]>("list_assets"),
  createAsset: (input: AssetInput) => invoke<string>("create_asset", { input }),
  updateAsset: (id: string, input: AssetInput) => invoke<void>("update_asset", { id, input }),
  deleteAsset: (id: string) => invoke<void>("delete_asset", { id }),
  listEvents: () => invoke<BudgetEvent[]>("list_events"),
  createEvent: (input: EventInput) => invoke<string>("create_event", { input }),
  updateEvent: (id: string, input: EventInput) => invoke<void>("update_event", { id, input }),
  deleteEvent: (id: string) => invoke<void>("delete_event", { id }),
  assignEvent: (eventId: string | null, txnIds: string[]) => invoke<number>("assign_event", { eventId, txnIds }),
  eventCandidates: (id: string) => invoke<string[]>("event_candidates", { id }),
  eventsOn: (date: string) => invoke<[string, string][]>("events_on", { date }),
  lastWeek: () => invoke<WeekSummary>("last_week"),
  noSpendStreak: () => invoke<number>("no_spend_streak"),
  listFiles: () => invoke<BudgetFileRow[]>("list_files"),
  createFile: (name: string) => invoke<string>("create_file", { name }),
  openFile: (path: string) => invoke<void>("open_file", { path }),
  switchFile: (path: string) => invoke<void>("switch_file", { path }),
  renameFile: (path: string, name: string) => invoke<void>("rename_file", { path, name }),
  forgetFile: (path: string) => invoke<void>("forget_file", { path }),
  calendarMonth: (month: string) => invoke<CalendarMonth>("calendar_month", { month }),
  calendarRange: (from: string, to: string) => invoke<CalendarMonth>("calendar_range", { from, to }),
  /** Р7: траты по дням года в основной валюте. */
  calendarYear: (year: number) =>
    invoke<{ year: number; currencySymbol: string; minorUnits: number; days: { date: string; expense: number }[]; total: number; max: number; missingRates: string[] }>("calendar_year", { year }),
  /** Р6: общий баланс на конец каждого прошедшего дня; будущие — null. */
  calendarBalances: (from: string, to: string) => invoke<{ date: string; balance: number | null }[]>("calendar_balances", { from, to }),
  remindersOverview: () => invoke<RemindersOverview>("reminders_overview"),
  missedReminders: () => invoke<Occurrence[]>("missed_reminders"),
  createReminder: (input: ReminderInput) => invoke<string>("create_reminder", { input }),
  getRepeatPlan: (sourceId: string) => invoke<Reminder | null>("get_repeat_plan", { sourceId }),
  createRepeatPlan: (sourceId: string, input: ReminderInput) => invoke<string>("create_repeat_plan", { sourceId, input }),
  updateReminder: (id: string, input: ReminderInput) => invoke<void>("update_reminder", { id, input }),
  setReminderActive: (id: string, active: boolean) => invoke<void>("set_reminder_active", { id, active }),
  deleteReminder: (id: string) => invoke<void>("delete_reminder", { id }),
  completeReminder: (key: ReminderKey, transactionId: string | null = null) =>
    invoke<void>("complete_reminder", { key, transactionId }),
  snoozeReminder: (key: ReminderKey, until: string) => invoke<void>("snooze_reminder", { key, until }),
  dismissReminder: (key: ReminderKey) => invoke<void>("dismiss_reminder", { key }),
  reopenReminder: (key: ReminderKey) => invoke<void>("reopen_reminder", { key }),
  getReminder: (id: string) => invoke<Reminder>("get_reminder", { id }),
  editReminderOccurrence: (key: ReminderKey, amount: number | null, movedTo: string | null) =>
    invoke<void>("edit_reminder_occurrence", { key, amount, movedTo }),
  splitReminder: (key: ReminderKey, input: ReminderInput) => invoke<string>("split_reminder", { key, input }),
  payReminder: (key: ReminderKey) => invoke<Paid>("pay_reminder", { key }),
  reminderPaymentCandidate: (key: ReminderKey) =>
    invoke<ReminderPaymentCandidate | null>("reminder_payment_candidate", { key }),
  reminderPaymentReview: (key: ReminderKey) =>
    invoke<ReminderPaymentReview>("reminder_payment_review", { key }),
  attachReminderPayment: (key: ReminderKey, transactionId: string, revision: string) =>
    invoke<void>("attach_reminder_payment", { key, transactionId, revision }),
  listNotes: (filter: NoteFilter) => invoke<Note[]>("list_notes", { filter }),
  setNotePinned: (id: string, pinned: boolean) => invoke<void>("set_note_pinned", { id, pinned }),
  toggleNoteCheck: (id: string, line: number) => invoke<void>("toggle_note_check", { id, line }),
  createNote: (input: NoteInput) => invoke<string>("create_note", { input }),
  updateNote: (id: string, input: NoteInput) => invoke<void>("update_note", { id, input }),
  deleteNote: (id: string) => invoke<void>("delete_note", { id }),
  exportSummary: (from: string, to: string, path: string) => invoke<void>("export_summary", { from, to, path }),
  exportTransactions: (filter: TxnFilter, path: string) => invoke<void>("export_transactions", { filter, path }),
  exportReport: (report: "categories" | "months", from: string, to: string, path: string, filter?: ReportFilter) =>
    invoke<void>("export_report", { report, from, to, path, filter: filter ?? null }),
  exportComparison: (kind: CategoryKind, by: CompareBy, periods: ComparePeriods, path: string) =>
    invoke<void>("export_comparison", { kind, by, periods, path }),
  /** Для автоматического импорта selfAccountId = null. Построчное решение "@own" отмечает свой перевод
   * с одной стороной, "" сохраняет доход/расход, id задаёт второй счёт. Без решения действует правило импорта. */
  importPreview: (path: string, accountId?: string | null, selfAccountId?: string | null, csvMapping?: CsvMapping | null, transferOverrides?: Record<number, string>, restoreArchivedAccounts = false) =>
    invoke<ImportPreview>("import_preview", { path, accountId: accountId ?? null, selfAccountId: selfAccountId ?? null, csvMapping: csvMapping ?? null, transferOverrides: transferOverrides ?? null, restoreArchivedAccounts }),
  importImpact: (request: ImportImpactRequest) =>
    invoke<ImportImpact>("import_impact", { ...request, selfAccountId: null }),
  importCsv: async (
    path: string,
    fileDigest: string,
    skipErrors: boolean,
    accountId?: string | null,
    selfAccountId?: string | null,
    csvMapping?: CsvImportOptions | null,
    bankDecisions?: Record<number, BankImportDecision>,
    transferOverrides?: Record<number, string>,
    restoreArchivedAccounts = false,
  ) => {
    // WebDriver-only scheduling hook; the result always comes from the real command.
    if (navigator.webdriver) await window.__ptBeforeImport?.();
    return invoke<ImportSaved>("import_csv", { path, fileDigest, skipErrors, accountId: accountId ?? null, selfAccountId: selfAccountId ?? null, csvMapping: csvMapping ?? null, bankDecisions: bankDecisions ?? null, transferOverrides: transferOverrides ?? null, restoreArchivedAccounts });
  },
  inspectCsvProfile: (path: string, delimiter?: CsvDelimiter, encoding?: CsvEncoding) =>
    invoke<CsvSample>("inspect_csv_profile", { path, delimiter: delimiter ?? null, encoding: encoding ?? null }),
  listCsvProfiles: () => invoke<CsvProfile[]>("list_csv_profiles"),
  saveCsvProfile: (path: string, id: string | null, name: string, accountId: string, mapping: CsvMapping) =>
    invoke<CsvProfile>("save_csv_profile", { path, id, name, accountId, mapping }),
  deleteCsvProfile: (id: string) => invoke<void>("delete_csv_profile", { id }),
  importHistory: () => invoke<ImportBatch[]>("import_history"),
  importRefundChoices: () => invoke<ImportRefundChoice[]>("import_refund_choices"),
  importResolveRefund: (creditId: string, purchaseId: string | null) =>
    invoke<void>("import_resolve_refund", { creditId, purchaseId }),
  importUndo: (id: string) => invoke<number>("import_undo", { id }),
  importSuggestions: () => invoke<ImportSuggestion[]>("import_suggestions"),
  importAccept: (id: string) => invoke<string>("import_accept", { id }),
  importReject: (id: string) => invoke<void>("import_reject", { id }),
  explainBalance: (on: string) => invoke<BalanceExplain>("explain_balance", { on }),
  explainPeriod: (from: string, to: string, kind: "income" | "expense") => invoke<PeriodExplain>("explain_period", { from, to, kind }),
  saveBytes: (path: string, data: Uint8Array) => invoke<void>("save_bytes", { path, data: Array.from(data) }),
  writeImportTemplate: (path: string) => invoke<void>("write_import_template", { path }),
  backupStatus: () => invoke<BackupStatus>("backup_status"),
  backupNow: (path: string) => invoke<void>("backup_now", { path }),
  inspectBackup: (path: string) => invoke<BackupInfo>("inspect_backup", { path }),
  restoreBackup: ({ path, fileDigest }: BackupInfo) => invoke<string>("restore_backup", { path, fileDigest }),
  vaultStatus: () => invoke<VaultStatus>("vault_status"),
  vaultSync: () => invoke<VaultStatus>("vault_sync"),
  /** Пробное восстановление: свежая копия папки сохранности (без пути) или выбранный файл. */
  verifyBackup: (path?: string) => invoke<VaultStatus>("verify_backup", { path: path ?? null }),
  vaultPlaces: () => invoke<VaultPlace[]>("vault_places"),
  setVaultDir: (path: string | null) => invoke<VaultStatus>("set_vault_dir", { path }),
  vaultScan: (dirs?: string[]) => invoke<VaultFound[]>("vault_scan", { dirs: dirs ?? null }),
  vaultInspect: (path: string) => invoke<VaultPreview>("vault_inspect", { path }),
  vaultTransfer: (found: VaultPreview) => invoke<string>("vault_transfer", { found }),
  openFolder: (path: string) => invoke<void>("open_folder", { path }),
  checkUpdate: () => invoke<UpdateInfo>("check_update"),
  installUpdate: (expectedVersion: string) => invoke<void>("install_update", { expectedVersion }),
  changelog: () => invoke<string>("changelog"),
  listTemplates: () => invoke<Template[]>("list_templates"),
  createTemplate: (input: TemplateInput) => invoke<string>("create_template", { input }),
  deleteTemplate: (id: string) => invoke<void>("delete_template", { id }),
  applyTemplate: (id: string, date: string) => invoke<string>("apply_template", { id, date }),
  templateUsed: (id: string) => invoke<void>("template_used", { id }),
  undoState: () => invoke<UndoState>("undo_state"),
  undo: (expectedId?: number) => invoke<string | null>("undo", { expectedId }),
  listGoals: () => invoke<Goal[]>("list_goals"),
  setGoalPriority: (ids: string[]) => invoke<void>("set_goal_priority", { ids }),
  setGoalShare: (id: string, shareBp: number | null) => invoke<void>("set_goal_share", { id, shareBp }),
  goalSplit: (total: number | null = null) => invoke<GoalSplit>("goal_split", { total }),
  freeUntilIncome: () => invoke<FreeMoney>("free_until_income"),
  previewPurchase: (amount: number | null = null, baseCurrency: string | null = null, options: import("./purchase").PurchaseOptions | null = null) =>
    invoke<import("./purchase").PurchasePreview>("preview_purchase", { amount, baseCurrency, options }),
  refundInfo: (of: string, except?: string | null) => invoke<RefundInfo>("refund_info", { of, except: except ?? null }),
  createRefund: (input: RefundInput) => invoke<string>("create_refund", { input }),
  updateRefund: (id: string, input: RefundInput) => invoke<void>("update_refund", { id, input }),
  balanceChange: (from: string, to: string, accountIds: string[] | null, view?: import("./balanceChange").BalanceView) =>
    invoke<import("./balanceChange").BalanceChange>("balance_change", { from, to, accountIds, view }),
  accountForecast: (trial: import("./accountForecast").TransferTrial | null = null) =>
    invoke<import("./accountForecast").AccountForecast>("account_forecast", { trial }),
  habitGoal: (categoryId?: string) =>
    invoke<import("./habitGoal").HabitGoal | null>("habit_goal", { categoryId: categoryId ?? null }),
  startHabitGoal: (categoryId: string, start: string, target: number) =>
    invoke<void>("start_habit_goal", { categoryId, start, target }),
  finishHabitGoal: (id: string, cancel: boolean) => invoke<void>("finish_habit_goal", { id, cancel }),
  previewHabitGoal: (scope: import("./habitGoal").HabitScope, replaceId?: string) =>
    invoke<import("./habitGoal").HabitGoal>("preview_habit_goal", { scope, replaceId: replaceId ?? null }),
  createHabitGoal: (scope: import("./habitGoal").HabitScope, start: string, target: number, replaceId?: string) =>
    invoke<void>("create_habit_goal", { scope, start, target, replaceId: replaceId ?? null }),
  pauseHabitGoal: (id: string, paused: boolean, reason?: string) =>
    invoke<void>("pause_habit_goal", { id, paused, reason: reason ?? null }),
  habitGoalHistory: () => invoke<import("./habitGoal").HabitGoal[]>("habit_goal_history"),
  monthReview: (month: string, accountIds: string[] | null = null) =>
    invoke<MonthReview>("month_review", { month, accountIds }),
  closeMonth: (month: string, note: string | null, accountIds: string[] | null = null) =>
    invoke<void>("close_month", { month, note, accountIds }),
  suggestedMonthReview: () => invoke<string | null>("suggested_month_review"),
  reopenMonth: (month: string) => invoke<void>("reopen_month", { month }),
  accountReserves: () => invoke<Record<string, number>>("account_reserves"),
  /** shareBp: доля свободных денег в сотых процента; задаётся тем же шагом отмены. */
  createGoal: (input: GoalInput, shareBp?: number | null, funding?: GoalFunding) =>
    invoke<string>("create_goal", { input, shareBp: shareBp ?? null, funding: funding ?? null }),
  /** shareBp: undefined — долю не трогать, null — убрать. */
  updateGoal: (id: string, input: GoalInput, shareBp?: number | null, funding?: GoalFunding) =>
    invoke<void>("update_goal", { id, input, shareBp: shareBp ?? null, withShare: shareBp !== undefined, funding: funding ?? null }),
  deleteGoal: (id: string) => invoke<void>("delete_goal", { id }),
  goalDeposit: (id: string, date: string, amount: number) => invoke<void>("goal_deposit", { id, date, amount }),
  listSubscriptions: () => invoke<SubscriptionsReport>("list_subscriptions"),
  setSubscriptionState: (key: string, currencyCode: string, status: SubscriptionState) =>
    invoke<void>("set_subscription_state", { key, currencyCode, status }),
  hideSubscription: (key: string, currencyCode: string, hide: boolean) => invoke<void>("hide_subscription", { key, currencyCode, hide }),
  yearReview: (year: number) => invoke<YearReview>("year_review", { year }),
  globalSearch: (query: string) => invoke<SearchHit[]>("global_search", { query }),
  autoImportDir: () => invoke<string>("auto_import_dir"),
  autoImportNow: () => invoke<ScanResult>("auto_import_now"),
  createTransactionFull: (input: TxnInput, extra: TxnExtra, eventId: string | null = null, reminder?: ReminderPaymentCreation) =>
    invoke<string>("create_transaction_full", { input, eventId, extra, reminder: reminder ?? null }),
  saveQuickTransaction: (input: TxnInput, extra: TxnExtra, merchant: string | null) =>
    invoke<string>("save_quick_transaction", { input, extra, merchant }),
  updateTransactionFull: (id: string, input: TxnInput, extra: TxnExtra, eventChange?: { eventId: string | null }) =>
    invoke<void>("update_transaction_full", { id, input, extra, eventChange }),
  setTransactionSpread: (id: string, months: number | null) => invoke<void>("set_transaction_spread", { id, months }),
  sumSelected: (ids: string[]) => invoke<Sums>("sum_selected", { ids }),
  sumFiltered: (filter: TxnFilter, includeOwnTransfers = false, daily = false) => invoke<Sums>("sum_filtered", { filter, includeOwnTransfers, daily }),
  bankSums: (filter: TxnFilter, includeTransfers: boolean, daily = false) => invoke<BankSums>("bank_sums", { filter, includeTransfers, daily }),
  bulkSetCategory: (ids: string[], categoryId: string) => invoke<BulkResult>("bulk_set_category", { ids, categoryId }),
  bulkSetPayee: (ids: string[], payee: string | null) => invoke<BulkResult>("bulk_set_payee", { ids, payee }),
  bulkSetAccount: (ids: string[], accountId: string) => invoke<BulkResult>("bulk_set_account", { ids, accountId }),
  bulkTag: (ids: string[], tag: string, add: boolean) => invoke<BulkResult>("bulk_tag", { ids, tag, add }),
  bulkDelete: (ids: string[]) => invoke<BulkResult>("bulk_delete", { ids }),
  /** Сколько скрытых частей чеков затронет удаление, смена счёта или получателя. */
  bulkReceiptExtra: (ids: string[]) => invoke<number>("bulk_receipt_extra", { ids }),
  createReceipt: (input: ReceiptInput, reminder?: ReminderPaymentCreation) =>
    invoke<string>("create_receipt", { input, reminder: reminder ?? null }),
  updateReceipt: (splitId: string, input: ReceiptInput) => invoke<void>("update_receipt", { splitId, input }),
  deleteReceipt: (splitId: string) => invoke<void>("delete_receipt", { splitId }),
  getReceipt: (splitId: string) => invoke<Receipt>("get_receipt", { splitId }),
  transactionHistory: (id: string, splitId: string | null = null) => invoke<TxnHistory>("transaction_history", { id, splitId }),
  listTags: () => invoke<Tag[]>("list_tags"),
  setTransactionTags: (id: string, tags: string[]) => invoke<void>("set_transaction_tags", { id, tags }),
  renameTag: (id: string, name: string) => invoke<void>("rename_tag", { id, name }),
  mergeTags: (from: string, into: string) => invoke<void>("merge_tags", { from, into }),
  deleteTag: (id: string) => invoke<void>("delete_tag", { id }),
  reportByTag: (tagId: string, from: string, to: string) => invoke<TagReport>("report_by_tag", { tagId, from, to }),
  spendingVsUsual: (month: string) => invoke<UsualReport>("spending_vs_usual", { month }),
  listChecks: () => invoke<Check[]>("list_checks"),
  budgetWarnings: () => invoke<BudgetWarning[]>("budget_warnings"),
  dismissCheck: (key: string) => invoke<void>("dismiss_check", { key }),
  deleteDuplicate: (secondId: string) => invoke<void>("delete_duplicate", { secondId }),
  /** months: 12, 36 или null — всё время. */
  netWorthHistory: (months: number | null) => invoke<NetWorthHistory>("net_worth_history", { months }),
  redo: (expectedId?: number) => invoke<string | null>("redo", { expectedId }),
};

export const ACCOUNT_TYPES: Record<AccountType, string> = {
  cash: "Наличные",
  debit: "Карта",
  credit: "Кредитная карта",
  savings: "Вклад / сбережения",
  investment: "Брокерский счёт / ИИС",
};

export const INVEST_KINDS: Record<InvestKind, string> = {
  broker: "Брокерский счёт",
  iis: "ИИС",
  pds: "ПДС",
};

export const TXN_TYPES: Record<TxnType, string> = {
  expense: "Расход",
  income: "Доход",
  transfer: "Перевод",
  adjustment: "Корректировка",
};

// 0.29 «Возвраты и итоги месяца».
export interface RefundInput {
  of: string;
  date: string;
  accountId: string | null;
  amount: number;
  /** true — учесть в месяце покупки, false — в месяце возврата. */
  inPurchaseMonth: boolean;
  note: string | null;
}

export interface RefundInfo {
  purchase: Txn;
  purchaseMonth: string;
  refunded: number;
  left: number;
}

export interface MonthForecastCheck {
  income: number;
  expense: number;
  madeAt: string;
  partial: boolean;
  incomeDiff: number;
  expenseDiff: number;
}

export interface MonthReview {
  comparison: import("./monthComparison").MonthComparison | null;
  month: string;
  start: string;
  end: string;
  baseCurrency: string;
  ended: boolean;
  closedAt: string | null;
  note: string | null;
  income: number;
  expense: number;
  saved: number;
  savingsRate: number | null;
  refunds: number;
  forecast: MonthForecastCheck | null;
  over: { categoryId: string; categoryName: string; limit: number; actual: number }[];
  hasBudget: boolean;
  openMatches: number;
  plannedLeft: number;
  missingRates: string[];
}
