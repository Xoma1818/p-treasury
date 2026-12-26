import { AGGREGATE_STALE_MS } from "../lib/queryPolicy";
import { ArrowUpRight, ChevronRight } from "lucide-react";
import { useModules } from "../lib/modules";
import { GoalsCard } from "../components/Goals";
import { SubscriptionsCard } from "../components/Subscriptions";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { create } from "zustand";
import { CbrButton } from "../components/CbrButton";
import { accountLook, CategoryMark, LookMark } from "../components/CategoryMark";
import { CushionCard } from "../components/Cushion";
import { AheadCard } from "../components/Ahead";
import { change, DaysCard, Delta, Sparkline, sparkSeries, SummaryCard, TrendCard, useDashboard } from "../components/Dashboard";
import { InvestCard } from "../components/Invest";
import { QuickEntry } from "../components/QuickEntry";
import { BaseMoney, Money } from "../components/Money";
import { TemplatesCard } from "../components/Templates";
import { OccurrenceItem } from "../components/Reminders";
import { TxnTable } from "../components/TxnTable";
import { BankSwitch, TransferTotals, TransferTotalsSwitch } from "../components/TransferTotals";
import { StatementReview } from "../components/StatementReview";
import { api } from "../lib/api";
import { formatDate, monthTitle, today } from "../lib/dates";
import { FreeBalance, PurchaseDialog } from "../components/PurchasePreview";
import { useAccounts, useBudget, useMonthOf, useSettings } from "../lib/queries";
import { overviewLayout, parseLayout, pulseLayout, toSetting, type HomeBlock, type HomeLayout } from "../lib/homeLayout";
import { PulseAccounts, PulseActions, PulseFree } from "./PulseHomeCards";
import { PulseSpendChart } from "./PulseSpendChart";
import { HomeCardGrid, HomeLayoutTools, type HomeVariant } from "../components/HomeCards";
import { currentBudgetGeneration, withBudgetWrite, watchBudgetGeneration } from "../lib/uiPrefs";
import { useAction } from "../lib/useAction";
import { SpendCard } from "../components/SpendCard";
import { ErrorText } from "../components/Modal";
import { spendAccount } from "../lib/directDrag";
import { useUi } from "../lib/store";
import { ScreenTitle } from "../components/SectionIcon";
import { Hint } from "../components/Hint";
import { barLevel } from "../lib/budgetLevel";
import { BudgetBar } from "../components/BudgetBar";
import { ChecksCard, NetWorthSpark, UnusualCard } from "../components/QuickWins";
import { ExplainDialog, type ExplainKind } from "../components/Explain";
import { MonthReviewBanner } from "../components/MonthReview";
import { BalanceChangeLink, restoredBalance } from "../components/BalanceChange";
import { AddMenu } from "../components/AddMenu";
import { FiguresCard } from "../components/Figures";
import { useFine } from "../lib/fine";
import type { HomePeriodKind } from "../lib/api";
import "./homeOverview.css";
import "./homeComposition.css";
import "./totalUpdates.css";

type HomeDraft = {
  mine: HomeLayout;
  overview?: HomeLayout;
  pulse?: HomeLayout;
  variant: HomeVariant;
  preview: boolean;
  baseline: string;
};

// Фильтры графика переживают переход в журнал, но не открытие другого бюджета.
const useHomeScope = create<{ generation: number; accountId: string; dates: { from: string; to: string } | null }>(
  () => ({ generation: -1, accountId: "", dates: null }),
);

export function Home() {
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration);
  const lastBudget = useRef(generation);
  if (generation !== null) lastBudget.current = generation;
  return lastBudget.current === null
    ? <section className="screen wide home-screen" aria-busy="true"><ScreenTitle id="home" /></section>
    : <BudgetHome key={lastBudget.current} generation={lastBudget.current} replacing={generation === null} />;
}

function BudgetHome({ generation, replacing }: { generation: number; replacing: boolean }) {
  const modules = useModules();
  const date = today();
  const [cbrUsed, setCbrUsed] = useState(false);
  // Месяц считается от настройки «первый день месяца», как в бюджете.
  const monthRange = useMonthOf(date);
  const period = monthRange.data;
  const totals = useQuery({ staleTime: AGGREGATE_STALE_MS, queryKey: ["totals", date], queryFn: () => api.totals(date) });
  const [purchase, setPurchase] = useState(false);
  const month = useQuery({
    staleTime: AGGREGATE_STALE_MS,
    queryKey: ["summary", period?.start, period?.end],
    queryFn: () => api.periodSummary(period!.start, period!.end),
    enabled: !!period,
  });
  const budget = useBudget(period?.month).data;
  const debts = useQuery({ queryKey: ["debtSummary", date], queryFn: api.debtSummary, staleTime: AGGREGATE_STALE_MS }).data;
  const reminders = useQuery({ queryKey: ["reminders"], queryFn: api.remindersOverview }).data;
  const backup = useQuery({ queryKey: ["backupStatus"], queryFn: api.backupStatus }).data;
  const vault = useQuery({ queryKey: ["vaultStatus"], queryFn: api.vaultStatus }).data;
  const syncVault = useAction(api.vaultSync);
  const accountList = useAccounts();
  const accounts = accountList.data ?? [];
  const homeEditorRequested = useUi(s => s.homeEditorRequested);
  const { showTransactions, go, openSettings, clearHomeEditorRequest } = useUi.getState();
  const [draft, setDraft] = useState<HomeDraft | null>(null);
  const editing = draft !== null;
  const [announcement, setAnnouncement] = useState("");
  const openButton = useRef<HTMLButtonElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const saveButton = useRef<HTMLButtonElement>(null);
  // Портал уже заполнен к первому показу сетки. Иначе при каждом возврате
  // предупреждения сначала попадают в «Проверьте», затем сдвигают баланс.
  const [overspendSlot] = useState(() => document.createElement("div"));
  const [explain, setExplain] = useState<ExplainKind | null>(null);
  const settings = useSettings().data;
  const includeOwnTransfers = settings?.home_show_transfer_turnover === "1";
  const bankMode = settings?.home_bank_mode === "1";
  const bankWithoutTransfers = settings?.home_bank_without_transfers === "1";
  const [lastScope] = useState(() => {
    const saved = useHomeScope.getState();
    return saved.generation === generation ? saved : null;
  });
  const [chosenAccount, setBankAccount] = useState(() => restoredBalance()?.bank?.accountId ?? lastScope?.accountId ?? "");
  const bankAccount = accountList.data && !accounts.some(a => a.id === chosenAccount) ? "" : chosenAccount;
  const [bankDates, setBankDates] = useState<{ from: string; to: string } | null>(() => restoredBalance()?.bank ?? lastScope?.dates ?? null);
  useEffect(() => {
    useHomeScope.setState({ generation, accountId: bankAccount, dates: bankDates });
  }, [generation, bankAccount, bankDates]);
  const client = useQueryClient();
  const bankOptions = useMutation({
    mutationFn: ({ key, on }: { key: "home_bank_mode" | "home_bank_without_transfers"; on: boolean }) =>
      withBudgetWrite(generation, () => api.setSetting(key, on ? "1" : "0")),
    networkMode: "always",
    onSuccess: () => client.invalidateQueries({ queryKey: ["settings"], exact: true }),
  });
  const transferMode = useMutation({
    mutationFn: (enabled: boolean) => withBudgetWrite(generation, () => api.setSetting("home_show_transfer_turnover", enabled ? "1" : "0")),
    networkMode: "always",
    onSuccess: () => client.invalidateQueries({ queryKey: ["settings"], exact: true }),
  });
  const personal = draft?.mine ?? parseLayout(settings?.home_layout);
  const editable = personal.order.filter(modules.blockOn);
  const layout = draft?.variant === "pulse" ? draft.pulse ?? pulseLayout(personal, editable)
    : draft?.variant === "overview" ? draft.overview ?? overviewLayout(personal, editable)
    : personal;
  // Р2: плитки доходов и расходов — за месяц, неделю или с зарплаты.
  const homeKind: HomePeriodKind = settings?.home_period === "week" || settings?.home_period === "payday" ? settings.home_period : "month";
  const week = useFine().week;
  const range = useQuery({
    queryKey: ["homeRange", date, week, homeKind],
    queryFn: () => api.homeRange(date, week === "sun"),
    enabled: homeKind !== "month",
  });
  const custom = homeKind !== "month" && range.data?.kind === homeKind ? range.data : null;
  const rangeSum = useQuery({
    staleTime: AGGREGATE_STALE_MS,
    queryKey: ["summary", custom?.from, custom?.to],
    queryFn: () => api.periodSummary(custom!.from, custom!.to),
    enabled: !!custom,
  }).data;
  const rangePrev = useQuery({
    staleTime: AGGREGATE_STALE_MS,
    queryKey: ["summary", custom?.prevFrom, custom?.prevTo],
    queryFn: () => api.periodSummary(custom!.prevFrom, custom!.prevTo),
    enabled: !!custom,
  }).data;
  const setPeriod = useMutation({
    mutationFn: (kind: HomePeriodKind) => withBudgetWrite(generation, () => api.setSetting("home_period", kind)),
    networkMode: "always",
    onSuccess: () => client.invalidateQueries({ queryKey: ["settings"], exact: true }),
  });
  const finishEditing = (message: string) => {
    setDraft(null);
    setAnnouncement(message);
    requestAnimationFrame(() => openButton.current?.focus());
  };
  const save = useAction((l: HomeLayout, baseline: string) => withBudgetWrite(generation, async () => {
    const current = (await api.getSettings()).home_layout;
    if (toSetting(parseLayout(current)) !== baseline) {
      throw new Error("Раскладку изменили во время редактирования. Отмените правки и откройте редактор заново.");
    }
    await api.setSetting("home_layout", toSetting(l));
  }), () => finishEditing("Раскладка Главной сохранена."), { singleSubmit: true, networkMode: "always" });
  const updateDraft = (next: HomeLayout, message: string) => {
    setDraft(current => current && { ...current, [current.variant]: next });
    save.setError(null);
    setAnnouncement(message);
  };
  const startEditing = (preview = false) => {
    if (!settings || currentBudgetGeneration() !== generation) return;
    const current = parseLayout(settings.home_layout);
    setDraft({ mine: current, variant: preview ? "pulse" : "mine", preview, baseline: toSetting(current) });
    save.setError(null);
    setAnnouncement("");
  };
  useEffect(() => {
    if (homeEditorRequested && settings) {
      clearHomeEditorRequest();
      if (!editing) startEditing();
    }
  }, [homeEditorRequested, settings, editing, clearHomeEditorRequest]);
  useEffect(() => {
    if (editing) cancelButton.current?.focus();
  }, [editing]);
  useEffect(() => {
    if (editing && save.error && !save.busy) saveButton.current?.focus();
  }, [editing, save.error, save.busy]);
  const edit = editing ? { busy: save.busy, update: updateDraft } : null;
  const monthName = period ? monthTitle(period.month).toLowerCase() : "";
  // В плитках месяц без года: так подпись умещается в строку и суммы стоят на одном уровне.
  const monthShort = monthName.replace(/ \d{4}$/, "");
  const dash = useDashboard(period);
  const spark = sparkSeries(dash.months, totals.data?.total);
  const prevMonth = dash.prevSame;
  // Что показывают плитки: месяц как раньше или период Р2 и такой же отрезок перед ним.
  const shown = homeKind === "month" ? month.data : custom ? rangeSum : undefined;
  const prev = homeKind === "month" ? prevMonth : rangePrev;
  const tileWhen = homeKind === "month" ? monthShort : homeKind === "week" ? "неделя" : "с зарплаты";
  const tileFrom = homeKind === "month" ? period?.start : custom?.from;
  const tileTo = homeKind === "month" ? period?.end : custom?.to;
  const periodOperations = tileFrom && tileTo
    ? { dateFrom: tileFrom, dateTo: tileTo, counted: true }
    : undefined;
  const bankFrom = bankDates ? bankDates.from : tileFrom ?? "";
  const bankTo = bankDates ? bankDates.to : tileTo ?? "";
  const invalidBankDates = Boolean(bankFrom && bankTo && bankFrom > bankTo);
  const bankScope = !invalidBankDates && (bankDates || periodOperations)
    ? { bankMode: true, dateFrom: bankFrom || undefined, dateTo: bankTo || undefined, accountId: bankAccount || undefined }
    : undefined;
  const openPeriodOperations = (type: "income" | "expense") => {
    if (tileFrom && tileTo) {
      showTransactions({ dateFrom: tileFrom, dateTo: tileTo, types: [type], counted: true });
    }
  };
  const visible = (block: HomeBlock) => layout.order.includes(block) && modules.blockOn(block) && !layout.hidden.includes(block);
  const recent = useQuery({
    queryKey: ["transactions", "recent"],
    queryFn: () => api.listTransactions({ limit: 8 }),
    enabled: !!settings && visible("recent"),
    staleTime: AGGREGATE_STALE_MS,
  });
  const limitBlock = (["tiles", "plans", "summary"] as const).find(visible);
  const budgetToday = budget?.id ? (
    <div className="home-budget-today">
      <span>Дневной лимит по бюджету</span>
      <b data-testid="home-safe-to-spend">
        {budget.safeToSpendToday != null ? <BaseMoney amount={Math.max(budget.safeToSpendToday, 0)} currencyCode={budget.currencyCode} animate /> : "—"}
      </b>
      <small className="hint">{budget.safeToSpendToday == null ? "Доступен в текущем бюджетном месяце." : `Остаток лимитов расходов распределён по дням с ${formatDate(date)} по ${formatDate(budget.period.end)} включительно.`}</small>
      {budget.missingRates.length > 0 && <small className="hint warn">Часть расходов не учтена. Нет курса для {budget.missingRates.join(", ")}.</small>}
      {budget.carryMissingRates.length > 0 && <small className="hint warn">Часть остатков прошлых месяцев не перенесена. Нет курса для {budget.carryMissingRates.join(", ")}.</small>}
    </div>
  ) : null;
  const prevHint = homeKind === "month" ? "к тем же дням прошлого месяца" : "к тем же дням прошлого периода";
  const sparks = homeKind === "month";
  const hasBalanceChart = spark.balance.length > 1;

  const pulse = layout.composition === "pulse";
  const overview = pulse || layout.composition === "overview";
  const balanceMain = (
    <div className="home-balance-main">
      <div className="tile-label">
        Общий баланс
        <Hint of="home.balance" />
        <Delta pct={spark.balance.length ? change(spark.balance[spark.balance.length - 1], spark.balance[0]) : null} hint="за полгода" />
      </div>
      <button type="button" className="tile-value tile-explain" title="Как посчитан общий баланс" aria-haspopup="dialog" data-testid="explain-balance" onClick={() => setExplain("balance")}>
        <span className="sr-only">Как посчитан общий баланс. </span>
        {totals.data ? <BaseMoney amount={totals.data.total} currencyCode={totals.data.baseCurrency} animate /> : "—"}
      </button>
      {hasBalanceChart && (
        <div className="home-balance-chart" role="img" aria-label="Динамика общего баланса по месяцам" title="Динамика общего баланса по месяцам">
          <Sparkline values={spark.balance} area />
        </div>
      )}
      {!editing && (bankMode ? bankScope && <BalanceChangeLink from={bankFrom} to={bankTo}
        view={bankWithoutTransfers ? "bankWithoutTransfers" : "bank"}
        bank={{ accountId: bankAccount, from: bankFrom, to: bankTo }} /> :
        tileFrom && tileTo && <BalanceChangeLink from={tileFrom} to={tileTo}
          view={includeOwnTransfers ? "turnover" : undefined} />)}
    </div>
  );
  const freeBalance = !visible("free") && <FreeBalance date={date} editing={editing} onExplain={() => setExplain("free")} onPurchase={() => setPurchase(true)} />;
  const balanceNotes = (
    <>
      {totals.data && (totals.data.missingRates.length > 0 || cbrUsed) && (
        // После загрузки подсказка остаётся, чтобы было видно итог.
        <div className={totals.data.missingRates.length > 0 ? "hint warn home-balance-detail" : "hint home-balance-detail"} data-testid="home-missing-rates">
          {totals.data.missingRates.length > 0 && <>Нет курса для {totals.data.missingRates.join(", ")}: такие счета не вошли.</>}
          <CbrButton small label="Загрузить курс ЦБ" onLoaded={() => setCbrUsed(true)} />
        </div>
      )}
      {debts && (debts.owedToMe !== 0 || debts.iOwe !== 0 || debts.assets !== 0) && (
        <div className="hint home-balance-detail home-net-worth" data-testid="home-net-worth" title="Счета + имущество + должны мне − должен я">
          <span>Чистые активы{debts.assets !== 0 ? " с имуществом и долгами" : " с долгами"}: <BaseMoney amount={debts.netWorth} currencyCode={debts.baseCurrency} animate /></span>
          <NetWorthSpark />
        </div>
      )}
    </>
  );
  const showPeriod = visible("tiles") || includeOwnTransfers || bankMode;
  const periodError = homeKind === "month" ? monthRange.error : range.error;
  const controlError = bankOptions.error ?? transferMode.error ?? setPeriod.error ?? periodError;
  const openFlows = <button type="button" className="link home-period-operations" data-testid="home-period-operations"
    disabled={bankMode ? !bankScope : !periodOperations} onClick={() => bankMode
      ? bankScope && showTransactions({ ...bankScope, bankWithoutTransfers })
      : periodOperations && showTransactions({ ...periodOperations, includeOwnTransfers })}>
    Открыть операции за период
  </button>;
  const periodPicker = (
    <div className="home-period">
      {showPeriod && <>
        <div className="tabs small motion-segments" role="group" aria-label="Период Главной" data-testid="home-period">
          {([
            ["month", "Месяц"],
            ["week", "Неделя"],
            ["payday", "От зарплаты"],
          ] as const).map(([k, label]) => (
            <button key={k} type="button" className={homeKind === k && !(bankMode && bankDates) ? "tab active" : "tab"} aria-pressed={homeKind === k && !(bankMode && bankDates)}
              disabled={!settings} onClick={() => { if (bankMode) setBankDates(null); setPeriod.mutate(k); }} data-testid={`home-period-${k}`}>
              {label}
            </button>
          ))}
        </div>
        <Hint of="home.period" />
      </>}
      <BankSwitch screen="home" checked={bankMode} disabled={!settings || bankOptions.isPending}
        onChange={on => bankOptions.mutate({ key: "home_bank_mode", on })} />
      {bankMode
        ? <BankSwitch screen="home" transfers checked={bankWithoutTransfers} disabled={bankOptions.isPending}
            onChange={on => bankOptions.mutate({ key: "home_bank_without_transfers", on })} />
        : <TransferTotalsSwitch checked={!includeOwnTransfers} disabled={!settings} busy={transferMode.isPending} testId="home-without-own-transfers"
            onChange={without => transferMode.mutate(!without)} />}
      {bankMode && <div className="bank-scope" role="group" aria-label="Банковская выборка">
        <label>Счёт<select data-testid="home-bank-account" value={bankAccount} onChange={e => setBankAccount(e.target.value)}>
          <option value="">Все счета</option>
          {accounts.map(a => <option key={a.id} value={a.id}>{a.name} ({a.currencyCode})</option>)}
        </select></label>
        <label>С даты<input type="date" data-testid="home-bank-from" value={bankFrom}
          onChange={e => setBankDates({ from: e.target.value, to: bankTo })} /></label>
        <label>По дату<input type="date" data-testid="home-bank-to" value={bankTo} aria-invalid={invalidBankDates}
          onChange={e => setBankDates({ from: bankFrom, to: e.target.value })} /></label>
        <button type="button" className="link" onClick={() => setBankDates({ from: date.slice(0, 4) + "-01-01", to: date })}>С начала года</button>
        <button type="button" className="link" onClick={() => setBankDates({ from: "", to: "" })}>Всё время</button>
        {invalidBankDates && <span className="error" role="alert">Конечная дата раньше начальной.</span>}
      </div>}
      <ErrorText error={controlError && String(controlError)} />
      {showPeriod && custom && !(bankMode && bankDates) && (
        <span className="muted small" data-testid="home-period-range">
          {custom.kind === "payday" && !custom.payday ? "За 45 дней зарплату не нашли. Показываем бюджетный месяц." : `${formatDate(custom.from)} – ${formatDate(custom.to)}`}
        </span>
      )}
      {bankMode && bankScope && <TransferTotals filter={bankScope} bankWithoutTransfers={bankWithoutTransfers} screen="home" />}
      {!bankMode && includeOwnTransfers && periodOperations && <TransferTotals filter={periodOperations} includeOwnTransfers screen="home" />}
      {bankMode && bankScope && <StatementReview filter={bankScope} withoutTransfers={bankWithoutTransfers} screen="home" />}
      {!bankMode && periodOperations && <StatementReview filter={periodOperations} withoutTransfers={!includeOwnTransfers} screen="home" />}
      {(bankMode || (includeOwnTransfers && !visible("tiles"))) && openFlows}
    </div>
  );
  const incomeTile = (
    <div className={overview ? "home-flow" : "card tile"} data-testid="month-income">
      <div className="tile-label">
        Доходы, {tileWhen}
        <Hint of="home.income" />
        {shown && <Delta pct={change(shown.income, prev?.income)} hint={prevHint} />}
      </div>
      <button type="button" className="tile-value tile-explain plus" title="Как посчитано" data-testid="explain-income" onClick={() => setExplain("income")}>{shown && <BaseMoney amount={shown.income} currencyCode={shown.baseCurrency} animate />}</button>
      {sparks && <Sparkline values={spark.income} className="income" />}
      {shown?.savingsRate != null && (
        <div className="hint" data-testid="home-savings-rate">
          Норма сбережений {shown.savingsRate} %
        </div>
      )}
      {shown && tileFrom && tileTo && (
        <button type="button" className="link home-period-operations" onClick={() => openPeriodOperations("income")}>
          Открыть доходы за период
        </button>
      )}
    </div>
  );
  const expenseTile = (
    <div className={overview ? "home-flow" : "card tile"} data-testid="month-expense">
      <div className="tile-label">
        Расходы, {tileWhen}
        <Hint of="home.expense" />
        {shown && <Delta pct={change(shown.expense, prev?.expense)} lowerIsBetter hint={prevHint} />}
      </div>
      <button type="button" className="tile-value tile-explain" title="Как посчитано" data-testid="explain-expense" onClick={() => setExplain("expense")}>{shown && <BaseMoney amount={shown.expense} currencyCode={shown.baseCurrency} animate />}</button>
      {sparks && <Sparkline values={spark.expense} className="expense" />}
      {shown && tileFrom && tileTo && (
        <button type="button" className="link home-period-operations" onClick={() => openPeriodOperations("expense")}>
          Открыть расходы и возвраты
        </button>
      )}
    </div>
  );
  const saldoTile = (
    <div className={overview ? "home-flow home-period-result" : "card tile"} data-testid="home-period-result">
      <div className="tile-label">
        Итог по всем счетам
        <Hint of="home.saldo" />
        {shown && prev && <Delta pct={change(shown.income - shown.expense, prev.income - prev.expense)} hint={prevHint} />}
      </div>
      <button type="button" className="tile-value tile-explain" title="Доходы минус расходы за выбранный период" disabled={!shown}
        data-testid="explain-saldo" onClick={() => setExplain("saldo")}>{shown ? <BaseMoney amount={shown.income - shown.expense} currencyCode={shown.baseCurrency} signed animate /> : "—"}</button>
      <div className="hint">Доходы минус расходы</div>
      {sparks && <Sparkline values={spark.saldo} />}
      {openFlows}
      {!!shown?.missingRates.length && <div className="hint warn">В этом периоде есть операции без курса {shown.missingRates.join(", ")}.</div>}
    </div>
  );

  const blocks: Record<HomeBlock, React.ReactNode> = {
    free: <PulseFree date={date} editing={editing} showForecast={!visible("accounts")} onExplain={() => setExplain("free")} onPurchase={() => setPurchase(true)} />,
    actions: <PulseActions date={date} onPayments={() => setExplain("free")} />,
    quick: (
          <div className="card quick-card">
            <span className="quick-hint">
              <Hint of="quick" />
            </span>
            <QuickEntry />
          </div>
    ),
    summary: period ? <SummaryCard period={period} dailyLimit={limitBlock === "summary" && budgetToday} /> : null,
    figures: <FiguresCard />,
    trend: period ? <TrendCard period={period} /> : null,
    days: pulse ? <PulseSpendChart date={date} accountId={bankAccount} onAccount={setBankAccount}
      bankDates={bankScope ? { from: bankFrom, to: bankTo } : bankDates}
      onBankDates={setBankDates} includeOwnTransfers={includeOwnTransfers} /> : <DaysCard />,
    goals: <GoalsCard />,
    subs: <SubscriptionsCard />,
    tiles: overview ? (
      <section className="card home-composed-balance" data-testid="total-balance" aria-label="Баланс и движение денег">
        {balanceMain}
        {periodPicker}
        {!bankMode && <div className="home-flows">
          {incomeTile}
          {expenseTile}
          {saldoTile}
        </div>}
        <div className="home-balance-support">
          {freeBalance}
          {limitBlock === "tiles" && budgetToday}
          {balanceNotes}
        </div>
      </section>
    ) : (
      <div className="tiles home-overview">
        <div className="card tile home-balance" data-testid="total-balance">
          <div className="home-balance-metrics">
            {balanceMain}
            {freeBalance}
            {limitBlock === "tiles" && budgetToday}
          </div>
          {balanceNotes}
        </div>
        {periodPicker}
        {!bankMode && <>{incomeTile}{expenseTile}{saldoTile}</>}
      </div>
    ),
    checks: <ChecksCard budget={budget} overspendSlot={overspendSlot} />,
    unusual: <UnusualCard />,
    cushion: <CushionCard />,
    ahead: <AheadCard />,
    invest: <InvestCard />,
    templates: <TemplatesCard />,
    spend: <SpendCard />,
    accounts: pulse ? (
      <PulseAccounts date={date} total={totals.data} totalError={totals.error} showForecast={visible("free") || !visible("tiles")}
        onBalance={() => setExplain("balance")} onFree={() => setExplain("free")}
        bankMode={bankMode} withoutTransfers={bankWithoutTransfers} editing={editing} />
    ) : (
            <div className={overview ? "card home-composed-accounts" : "card"}>
              <div className={overview ? "home-composed-heading" : undefined}>
                <h2>
                Счета
                <Hint of="home.accounts" />
                </h2>
                {overview && <button type="button" className="icon-btn home-open-accounts" data-testid="home-all-accounts"
                  aria-label="Все счета" title="Все счета" onClick={() => go("accounts")}>
                  <ArrowUpRight size={18} aria-hidden="true" />
                </button>}
              </div>
              {accounts.length === 0 && <p className="muted">Счетов нет.</p>}
              <ul className="account-list home-account-list">
                {accounts.map((a) => (
                  <li
                    key={a.id}
                    onClick={() => showTransactions({ accountId: a.id, bankMode: bankMode || undefined, bankWithoutTransfers: bankMode ? bankWithoutTransfers : undefined })}
                    className="clickable draggable"
                    data-testid="home-account"
                    {...(!editing ? spendAccount.source(a.id) : {})}
                    title="Перетащите на категорию в «Куда тратите», чтобы записать расход"
                  >
                    <span className="home-account-name">
                      <LookMark look={a.icon || a.color ? accountLook(a) : { icon: "wallet", color: null }} size={30} />
                      <span>{a.name}</span>
                    </span>
                    {totals.data?.balancesOnDate[a.id] == null ? "—" :
                      <Money amount={totals.data.balancesOnDate[a.id]} symbol={a.currencySymbol} currencyCode={a.currencyCode} minorUnits={a.minorUnits} animate />}
                    <button type="button" className="icon-btn small" aria-label={`Операции по счёту «${a.name}»`}>
                      <ChevronRight size={15} aria-hidden="true" />
                    </button>
                  </li>
                ))}
              </ul>
            </div>
    ),
    recent: (
            <div className={overview ? "card home-composed-recent" : "card"} data-testid="home-recent">
              <div className={overview ? "home-composed-heading" : undefined}>
                <h2 data-txn-focus tabIndex={-1}>
                  Последние операции
                  <Hint of="home.recent" />
                </h2>
                {(overview || includeOwnTransfers || bankMode) && <button type="button" className={pulse ? "icon-btn pulse-open" : "btn small primary"}
                  title="Все операции" aria-label="Все операции" data-testid="home-all-transactions"
                  onClick={() => showTransactions({ includeOwnTransfers, bankMode: bankMode || undefined, bankWithoutTransfers: bankMode ? bankWithoutTransfers : undefined })}>
                  {!pulse && "Все операции "}<ArrowUpRight size={pulse ? 18 : 15} aria-hidden="true" />
                </button>}
              </div>
              {!visible("tiles") && periodPicker}
              <ErrorText error={recent.error && String(recent.error)} />
              {settings && recent.data && <TxnTable items={recent.data.items} compact={overview ? "overview" : true} />}
            </div>
    ),
    plans: (
          <div className="columns home-bottom">
          {budget && !budget.id ? (
            <button type="button" className="card empty-line" data-testid="home-budget" onClick={() => go("budget")}>
              Бюджета на {monthShort} нет <span className="go">Составить →</span>
            </button>
          ) : (
            <div className="card home-budget-card" data-testid="home-budget">
              <h2>
                <button type="button" className="home-budget-link" onClick={() => go("budget")}>
                  Бюджет{monthName && `, ${monthName}`}
                  <span aria-hidden="true">→</span>
                </button>
              </h2>
              {budget?.id && (
                <>
                  {limitBlock === "plans" && budgetToday}
                  <ul className="budget-brief">
                    {budget.lines
                      .filter((l) => l.kind === "expense" && !l.parentId)
                      .sort((a, b) => b.percent - a.percent)
                      .slice(0, 5)
                      .map((l) => (
                        <li key={l.categoryId} className={l.over ? "over" : undefined}>
                          <span><CategoryMark id={l.categoryId} size={18} />{l.categoryName}</span>
                          <BudgetBar percent={l.percent} level={barLevel(l.actual, l.limit)} />
                        </li>
                      ))}
                  </ul>
                </>
              )}
            </div>
          )}
          {!modules.on("debts") ? null : debts && debts.upcoming.length === 0 ? (
            <button type="button" className="card empty-line" data-testid="home-upcoming" onClick={() => go("debts")}>
              Платежей по долгам нет <span className="go">Займы и долги →</span>
            </button>
          ) : (
            <div className="card clickable" data-testid="home-upcoming" onClick={() => go("debts")}>
              <h2>
                Ближайшие платежи по долгам
                <Hint of="debts.upcoming" />
              </h2>
              <ul className="account-list">
                {debts?.upcoming.slice(0, 4).map((u) => (
                  <li key={u.scheduleId} className={u.overdue ? "over" : undefined}>
                    <span>
                      {formatDate(u.dueDate)} · {u.counterparty}
                    </span>
                    <Money amount={u.payment} symbol={u.currencySymbol} currencyCode={u.currencyCode} minorUnits={u.minorUnits} />
                  </li>
                ))}
              </ul>
            </div>
          )}
          </div>
    ),
    reminders: (
          <div className="card" data-testid="home-reminders">
            <div className="notes-head">
              <h2>
                Ближайшие напоминания
                <Hint of="reminders" />
              </h2>
              <button className="link" onClick={() => go("calendar")}>
                Календарь
              </button>
            </div>
            {reminders && reminders.overdue.length + reminders.upcoming.length === 0 && <p className="muted">Напоминаний нет.</p>}
            <ul className="occ-list">
              {reminders && [...reminders.overdue, ...reminders.upcoming].slice(0, 5).map((o) => <OccurrenceItem key={o.key.refId + o.key.scheduledAt} o={o} />)}
            </ul>
          </div>
    ),
  };

  const actions = editing ? (
    <div className="home-actions">
      <button type="button" className="btn" ref={cancelButton} disabled={save.busy} data-testid="home-cancel"
        onClick={() => finishEditing("Изменения отменены.")}>Отмена</button>
      <button type="button" className="btn primary" ref={saveButton} disabled={save.busy} aria-busy={save.busy} data-testid="home-save"
        onClick={() => save.run(layout, draft.baseline)}>{save.busy ? "Сохраняем…" : "Сохранить"}</button>
    </div>
  ) : (
    <div className="home-actions">
      {!pulse && settings && <button type="button" className="link" data-testid="home-try-pulse" onClick={() => startEditing(true)}>
        Примерить «Пульс»
      </button>}
      <button type="button" className="btn" ref={openButton} disabled={!settings} onClick={() => startEditing()} data-testid="home-customize">
        Настроить Главную
      </button>
      <AddMenu />
    </div>
  );
  return (
    <section className={pulse ? "screen wide home-screen pulse-home" : "screen wide home-screen"} inert={replacing} aria-busy={replacing || undefined}
      onKeyDown={e => {
        if (!editing || save.busy || e.key !== "Escape" || e.defaultPrevented || e.repeat ||
            (e.target instanceof Element && e.target.closest('[role="dialog"]'))) return;
        e.preventDefault();
        finishEditing("Изменения отменены.");
      }}>
      <div className={pulse && !editing ? "pulse-heading" : "screen-head home-screen-head"}>
        <ScreenTitle id="home" />
        {(!pulse || editing) && actions}
      </div>
      {draft && edit && (
        <HomeLayoutTools layout={layout} edit={edit} saveButton={saveButton}
          variant={draft.variant} preview={draft.preview} sameLayout={draft.preview && draft.variant !== "mine" && toSetting(personal) === toSetting(layout)}
          onSelect={variant => setDraft(current => current && { ...current, variant })}
          onPreview={preview => setDraft(current => current && {
            ...current, preview,
            variant: preview && current.variant === "mine" && current.mine.composition !== "pulse" ? "pulse" : current.variant,
          })} />
      )}
      {editing && <ErrorText error={save.error} />}
      <span className="sr-only" role="status" data-testid="move-result" aria-atomic="true">{announcement}</span>
      {!editing && <MonthReviewBanner />}
      {!editing && backup?.reminderDue && (
        <div className="card banner warn" data-testid="backup-reminder">
          <span>
            Резервной копии не было больше месяца.{" "}
            <span className="muted" data-testid="backup-reason">
              {backup.lastBackupAt ? `Последняя — ${formatDate(backup.lastBackupAt.slice(0, 10))}` : "Копия ещё не делалась"}
              {vault && !vault.on ? ", папка сохранности выключена" : vault?.error ? `, папка сохранности не обновляется: ${vault.error}` : ""}. Если компьютер сломается, данные пропадут.
            </span>
          </span>
          {vault?.on && (
            <button className="btn primary" onClick={() => syncVault.run()} disabled={syncVault.busy} aria-busy={syncVault.busy}>
              Сохранить сейчас
            </button>
          )}
          <button className="btn" onClick={() => openSettings({ section: "vault" })}>
            Открыть резервные копии
          </button>
        </div>
      )}
      {!editing && vault?.verifyError && (
        <div className="card banner warn" data-testid="verify-warning">
          <span>
            Последняя копия не прошла проверку восстановления.{" "}
            <span className="muted">
              Причина: {vault.verifyError}. {vault.verified ? `Последняя исправная копия проверена ${formatDate(vault.verified.checkedAt.slice(0, 10))}.` : "Исправной копии пока нет."}
            </span>
          </span>
          {vault.on && (
            <button className="btn primary" onClick={() => syncVault.run()} disabled={syncVault.busy} aria-busy={syncVault.busy}>
              Сделать новую копию
            </button>
          )}
          <button className="btn" onClick={() => openSettings({ section: "vault" })}>
            Открыть резервные копии
          </button>
        </div>
      )}

      <HomeCardGrid layout={layout} childrenByBlock={blocks} overspendSlot={overspendSlot}
        toolbar={pulse && !editing && actions}
        edit={draft?.preview ? null : edit} preview={draft?.preview ? draft.variant : undefined} />
      {purchase && !replacing && <PurchaseDialog date={date} onClose={() => setPurchase(false)} />}
      {explain && (explain === "free" || explain === "balance" || (tileFrom && tileTo)) && (
        <ExplainDialog kind={explain} on={date} from={tileFrom ?? date} to={tileTo ?? date} onClose={() => setExplain(null)} />
      )}
    </section>
  );
}
