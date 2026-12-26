import { refreshBudgetQueries } from "../lib/queryPolicy";
import { useQueryClient } from "@tanstack/react-query";
import { FileUp } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, type BankImportDecision, type CsvMapping, type ImportPreview, type ImportRow, type ImportSaved } from "../lib/api";
import { CsvProfileEditor } from "./CsvProfileEditor";
import { changedDescription, groupImportProblems, importProblem, importRowExplanation, statementDescription, transferPartnerLine } from "../lib/importRowExplanation";
import { ImportHistoryDialog, MatchesDialog, StatementMatchSide } from "./ImportHistory";
import { ImportRefundChoices } from "./ImportRefundChoices";
import { formatDate, monthBounds, today } from "../lib/dates";
import { baseName, CSV, OFX, pickOpen, pickSave, STATEMENT, XLSX } from "../lib/files";
import { useAccounts, useSettings } from "../lib/queries";
import { useUi } from "../lib/store";
import { useAction } from "../lib/useAction";
import { PendingStatus } from "./PendingStatus";
import { AccountSelect, Field } from "./Fields";
import { ErrorText, Modal } from "./Modal";
import { DecorativeIcon } from "./DecorativeIcon";
import { ImportSaveGuard } from "../lib/importSaveGuard";
import { accountsToRestore } from "../lib/importRecovery";
import { HIDDEN_AMOUNT } from "../lib/money";
import { plural } from "../lib/receipt";
import { StatementRowReview } from "./StatementRowReview";
import { ImportImpactPanel, useImportImpact } from "./ImportImpact";
import { StatementReconciliation, statementDates } from "./StatementReconciliation";
import "./importOverview.css";

type Kind = "month" | "quarter" | "year" | "custom";

/** Период по виду: текущий месяц, квартал или год. */
function periodOf(kind: Kind, date: string): [string, string] {
  const [y, m] = date.split("-").map(Number);
  if (kind === "year") return [`${y}-01-01`, `${y}-12-31`];
  if (kind === "quarter") {
    const q = Math.floor((m - 1) / 3) * 3 + 1;
    const [, end] = monthBounds(`${y}-${String(q + 2).padStart(2, "0")}-01`);
    return [`${y}-${String(q).padStart(2, "0")}-01`, end];
  }
  return monthBounds(date);
}

/** Диалог «Сводка в Excel»: период и 6 листов. */
export function SummaryDialog({ onClose }: { onClose: () => void }) {
  const [kind, setKind] = useState<Kind>("month");
  const [[from, to], setRange] = useState(periodOf("month", today()));
  const [done, setDone] = useState<string | null>(null);
  const run = useAction(async (format: "xlsx" | "csv") => {
    const path = await pickSave(`Kazna — сводка ${from} — ${to}.${format}`, [format === "csv" ? CSV : XLSX]);
    if (!path) return;
    await api.exportSummary(from, to, path);
    setDone(path);
  });
  const choose = (k: Kind) => {
    setKind(k);
    if (k !== "custom") setRange(periodOf(k, today()));
  };
  return (
    <Modal title="Сводка в Excel или CSV" onClose={onClose}>
      <div className="form">
        <div className="tabs small" role="tablist">
          {(
            [
              ["month", "Месяц"],
              ["quarter", "Квартал"],
              ["year", "Год"],
              ["custom", "Свой период"],
            ] as [Kind, string][]
          ).map(([k, label]) => (
            <button key={k} type="button" role="tab" aria-selected={kind === k} className={kind === k ? "tab active" : "tab"} onClick={() => choose(k)}>
              {label}
            </button>
          ))}
        </div>
        <div className="row">
          <Field label="С">{(id) => <input id={id} name="summaryFrom" type="date" value={from} onChange={(e) => (setKind("custom"), setRange([e.target.value, to]))} />}</Field>
          <Field label="По">{(id) => <input id={id} name="summaryTo" type="date" value={to} onChange={(e) => (setKind("custom"), setRange([from, e.target.value]))} />}</Field>
        </div>
        <p className="hint">Листы: Сводка, По категориям, Бюджет, По месяцам, Долги, Операции. В Excel суммы записываются числами: работают формулы и сводные таблицы. В CSV все листы идут друг за другом в одном файле.</p>
        {done && (
          <p className="ok" data-testid="export-done">
            Сохранено: {baseName(done)}
          </p>
        )}
        <ErrorText error={run.error} />
        <div className="actions">
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Закрыть
          </button>
          <button type="button" className="btn" disabled={run.busy || !from || !to} onClick={() => run.run("csv")}>
            Скачать в CSV
          </button>
          <button type="button" className="btn primary" aria-busy={run.busy} data-done={run.done || undefined} disabled={run.busy || !from || !to} onClick={() => run.run("xlsx")}>
            Скачать в Excel
          </button>
        </div>
      </div>
    </Modal>
  );
}

const IMPORT_ROW_FILTERS = [
  { value: "all", label: "Все строки" },
  { value: "error", label: "С ошибками" },
  { value: "review", label: "Возможные совпадения" },
  { value: "duplicate", label: "Пропускаемые повторы" },
  { value: "rounding", label: "Округления ранее загруженных покупок" },
  { value: "link", label: "Связь с вашей записью" },
  { value: "conversion", label: "Станут переводами" },
  { value: "add", label: "Новые без совпадений" },
] as const;

type ImportRowFilter = (typeof IMPORT_ROW_FILTERS)[number]["value"];
const IMPORT_PAGE_SIZE = 80;

function importRowFilter(row: ImportRow): Exclude<ImportRowFilter, "all"> {
  if (row.error) return "error";
  if (row.toTransfer) return "conversion";
  if (row.duplicate) return row.rounding ? "rounding" : "duplicate";
  if (row.linkedTo) return "link";
  if (row.maybe > 0) return "review";
  return "add";
}

const actionList = new Intl.ListFormat("ru");

function importActionLabel(add: number, link: number, convert: number) {
  const actions = [];
  if (add > 0) actions.push(`загрузить ${add}`);
  if (link > 0) actions.push(`связать ${link}`);
  if (convert > 0) actions.push(`преобразовать в ${convert} ${plural(convert, "перевод", "перевода", "переводов")}`);
  const label = actionList.format(actions);
  return label ? label[0].toUpperCase() + label.slice(1) : "Завершить разбор";
}

function previewRowStatus(row: ImportRow, bank: boolean, mapped: boolean, showAmounts: boolean, accountMessages: ReadonlySet<string>, decision?: BankImportDecision) {
  if (decision?.action === "rememberSkip") return row.timeConflict?.remembered ? "Повтор. Применён ваш выбор для этого файла." : "Повтор. Запомним для этого файла.";
  if (row.timeConflict && decision?.action === "skip") return "Повтор. Пропустим эту строку.";
  if (row.timeConflict && decision?.action === "add") return changedDescription(row) ? "Добавим как новую операцию." : "Добавим как новую покупку.";
  if (decision?.action === "link") return "Свяжем с выбранной операцией.";
  if (decision?.action === "add") return "Добавим отдельную операцию.";
  if (decision?.action === "skip") return "Пропустим в этой загрузке.";
  if (row.error && !showAmounts) return importProblem(row.error, false, accountMessages);
  if (mapped && row.duplicate) return "Эта строка из того же файла уже была загружена.";
  if (mapped && row.maybe > 0) return "Похожа на запись в Kazna.";
  return importRowExplanation(row, bank);
}

/** Импорт: выписка Сбера или Т-Банка либо CSV по шаблону → предпросмотр с ошибками и повторами → загрузка. */
export function ImportDialog({ onClose, initialPath, saveGuard: suppliedSaveGuard }: {
  onClose: () => void;
  initialPath?: string;
  saveGuard?: ImportSaveGuard;
}) {
  const [path, setPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [activeMapping, setActiveMapping] = useState<CsvMapping | null>(null);
  const [restoreArchived, setRestoreArchived] = useState(false);
  const [mapperOpen, setMapperOpen] = useState(false);
  const [decisions, setDecisions] = useState<Record<number, BankImportDecision>>({});
  // Черновик нужен только для расчёта. «Назад» оставляет подтверждённые решения без изменений.
  const [review, setReview] = useState<{ line: number; choice?: BankImportDecision } | null>(null);
  const reviewLine = review?.line ?? null;
  const setReviewLine = (line: number | null) => setReview(line === null ? null : { line, choice: decisions[line] });
  const summaryFocus = useRef<HTMLHeadingElement>(null);
  const resultFocus = useRef<HTMLDivElement>(null);
  const bankFields = useRef<HTMLFieldSetElement>(null);
  const tableViewport = useRef<HTMLDivElement>(null);
  const pickerOpen = useRef(false);
  const restoreFocus = useRef(false);
  const settings = useSettings().data;
  const showAmounts = !!settings && settings.hide_amounts !== "1";
  const [rowFilter, setRowFilter] = useState<ImportRowFilter>("all");
  const [pageIndex, setPageIndex] = useState(0);
  const rowsByFilter = useMemo(() => {
    const groups: Record<ImportRowFilter, ImportRow[]> = {
      all: preview?.rows ?? [],
      error: [],
      review: [],
      duplicate: [],
      rounding: [],
      link: [],
      conversion: [],
      add: [],
    };
    for (const row of groups.all) groups[importRowFilter(row)].push(row);
    return groups;
  }, [preview]);
  const bank = !!preview?.bank;
  const accountMessages = useMemo(() => new Set(preview?.accountIssues?.map(i => i.message)), [preview]);
  const problems = useMemo(() => groupImportProblems(rowsByFilter.error, showAmounts, accountMessages), [rowsByFilter, showAmounts, accountMessages]);
  const paired = useMemo(() => rowsByFilter.duplicate.filter(row => transferPartnerLine(row, bank)).length, [rowsByFilter, bank]);
  const previousRows = rowsByFilter.duplicate.length - paired + rowsByFilter.rounding.length;
  const filtered = rowsByFilter[rowFilter];
  const page = Math.min(pageIndex, Math.max(0, Math.ceil(filtered.length / IMPORT_PAGE_SIZE) - 1));
  const startRow = page * IMPORT_PAGE_SIZE;
  useEffect(() => {
    if (tableViewport.current) tableViewport.current.scrollTop = 0;
  }, [rowFilter, page, path]);
  const filterRows = (value: ImportRowFilter) => {
    setRowFilter(value);
    setPageIndex(0);
  };
  const reviewRows = preview?.bank || activeMapping ? rowsByFilter.review : [];
  const remaining = reviewRows.filter((r) => !decisions[r.line]);
  const chosen = Object.values(decisions);
  const unresolved = remaining.length;
  const skipped = chosen.filter((decision) => decision.action === "skip" || decision.action === "rememberSkip").length;
  const pendingRoundings = (preview?.roundings ?? 0) - reviewRows.filter(row =>
    row.rounding && (!decisions[row.line] || decisions[row.line].action === "skip" || decisions[row.line].action === "rememberSkip")).length;
  const toLoad = preview ? preview.valid - reviewRows.length + chosen.filter((decision) => decision.action === "add").length + pendingRoundings : 0;
  const toLink = (preview?.linked ?? 0) + chosen.filter((decision) => decision.action === "link").length;
  const actionable = toLoad + (preview?.toTransfers ?? 0) + toLink;
  const canUpdateAnalytics = (preview?.analyticsRows ?? 0) > 0;
  const canCommit = actionable > 0 || skipped > 0 || canUpdateAnalytics;
  const saveLabel = !actionable && canUpdateAnalytics && !skipped ? "Обновить банковскую аналитику" : importActionLabel(toLoad, toLink, preview?.toTransfers ?? 0);
  const [accountId, setAccountId] = useState<string | null>(null);
  const [transferOverrides, setTransferOverrides] = useState<Record<number, string>>({});
  const [transferLine, setTransferLine] = useState<number | null>(null);
  const [loaded, setLoaded] = useState<(ImportSaved & { skippedErrors: number; duplicates: number; paired: number }) | null>(null);
  const result = loaded && [
    `Загружено операций: ${loaded.added}`,
    loaded.converted > 0 && `стали переводами: ${loaded.converted}`,
    loaded.linked > 0 && `связано с вашими записями: ${loaded.linked}`,
    loaded.matchedRefunds > 0 && `связали с покупками ${loaded.matchedRefunds} ${plural(loaded.matchedRefunds, "зачисление", "зачисления", "зачислений")} из прошлых загрузок`,
    loaded.duplicates > 0 && `повторов пропущено: ${loaded.duplicates}`,
    loaded.paired > 0 && `вторых сторон переводов: ${loaded.paired}`,
    !!loaded.restoredAccounts && `восстановлено счетов: ${loaded.restoredAccounts}`,
    skipped > 0 && `по вашему выбору пропущено: ${skipped}`,
    loaded.skippedErrors > 0 && `пропущено с ошибками: ${loaded.skippedErrors}`,
    loaded.suggested > 0 && `совпадений на проверку: ${loaded.suggested}`,
    !!loaded.analyticsRows && `строк с банковской аналитикой: ${loaded.analyticsRows}`,
  ].filter(Boolean).join(", ");
  const [loadedAccount, setLoadedAccount] = useState<string | null>(null);
  const [reconciling, setReconciling] = useState(false);
  const [next, setNext] = useState<"history" | "matches" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const accountQuery = useAccounts();
  const accounts = (accountQuery.data ?? []).filter((a) => !a.archived);
  const plannedAccounts = preview?.plannedAccounts ?? [];
  const proposedRestore = preview?.accountsToRestore ?? [];
  const restoreAccounts = accountsToRestore(preview, decisions);
  const canPlanRestore = !restoreArchived && !!preview?.accountIssues?.some(i => i.reason === "archived" && i.accounts.length);
  const saveWithAccounts = restoreAccounts.length
    ? `Восстановить ${restoreAccounts.length} ${plural(restoreAccounts.length, "счёт", "счёта", "счетов")} и ${saveLabel.toLowerCase()}`
    : saveLabel;
  const choices = [...accounts, ...[...plannedAccounts, ...proposedRestore].map(a => ({ ...a, currencySymbol: a.currencyCode, archived: false }))];
  const roundingCurrencies = [...new Set(preview?.rows.flatMap(row => row.roundingCurrency ? [row.roundingCurrency] : []))];
  const statementAccounts = useMemo(() => statementDates(preview?.rows ?? []), [preview]);
  const showFallback = preview?.bank !== "Т-Банк" || preview?.needsFallbackAccount !== false;
  const needsAccount = bank && showFallback && (rowsByFilter.error.some(row =>
    row.error === "выберите счёт для этой выписки") || preview?.accountIssues?.some(i => i.reason === "ambiguous"));
  const allInvalid = !!preview?.rows.length && preview.errors === preview.rows.length;
  const qc = useQueryClient();

  // Предпросмотр, по которому идёт загрузка: пока новый не пришёл, кнопки
  // загрузки выключены, а ответ на устаревший запрос не показывается.
  const [pending, setPending] = useState(false);
  const allAccountedFor = !pending && !mapperOpen && !!preview?.rows.length
    && previousRows + paired > 0 && previousRows + paired + preview.errors === preview.rows.length && actionable === 0;
  const statement = loaded?.statementAccounts ?? (allAccountedFor && bank ? statementAccounts : []);
  const statementSources = statement.flatMap(({ accountId, date }) => {
    const account = accounts.find(a => a.id === accountId);
    return account ? [{ account, date }] : [];
  });
  const request = useRef(0);
  const reading = useRef(false);
  const [localSaveGuard] = useState(() => new ImportSaveGuard());
  const saveGuard = suppliedSaveGuard ?? localSaveGuard;
  const dismiss = () => {
    if (!saveGuard.busy) onClose();
  };
  const [importing, setImporting] = useState(false);
  const [resolvingRefund, setResolvingRefund] = useState(false);
  const saving = importing || resolvingRefund;
  useEffect(() => {
    if (loaded && !importing) resultFocus.current?.focus();
  }, [loaded, importing]);
  const load = async (
    p: string,
    account: string | null = accountId,
    mapping: CsvMapping | null = null,
    overrides: Record<number, string> = transferOverrides,
    keepChoices = false,
    restore: boolean | "auto" = restoreArchived,
  ) => {
    if (saveGuard.busy) return;
    const n = ++request.current;
    reading.current = true;
    setError(null);
    setLoaded(null);
    if (!keepChoices) setDecisions({});
    setReviewLine(null);
    setLoadedAccount(null);
    setPending(true);
    setPath(p);
    try {
      let planRestore = restore === true;
      let r = await api.importPreview(p, account, null, mapping, overrides, planRestore);
      if (n !== request.current) return;
      // Первый запрос находит прежний счёт. Если весь файл заблокирован, сразу
      // рассчитываем вариант с восстановлением. Оба запроса только читают данные.
      if (restore === "auto" && r.errors > 0 && r.errors === r.rows.length &&
        r.accountIssues?.some(issue => issue.reason === "archived" && issue.accounts.length)) {
        const original = r;
        try {
          r = await api.importPreview(p, account, null, mapping, overrides, true);
          planRestore = true;
        } catch (e) {
          if (n !== request.current) return;
          setError(String(e));
        }
        if (original.fileDigest.split(":")[0] !== r.fileDigest.split(":")[0])
          throw new Error("Файл изменился во время проверки. Нажмите «Проверить снова».");
      }
      if (n !== request.current) return;
      const hasChoices = Object.keys(overrides).length > 0 || (keepChoices && Object.keys(decisions).length > 0);
      if (hasChoices && preview?.fileDigest.split(":")[0] !== r.fileDigest.split(":")[0]) {
        setPreview(null);
        setTransferOverrides({});
        setDecisions({});
        throw new Error("Файл изменился. Нажмите «Проверить снова» и заново проверьте строки.");
      }
      setPreview(r);
      const remembered: Record<number, BankImportDecision> = Object.fromEntries(
        r.rows.filter(row => row.timeConflict?.remembered && row.maybe > 0).map(row => [row.line, { action: "rememberSkip" }]),
      );
      setRestoreArchived(planRestore);
      setTransferOverrides(overrides);
      if (keepChoices && preview) {
        const previous = new Map(preview.rows.map(row => [row.line, row]));
        setDecisions(current => ({ ...remembered, ...Object.fromEntries(r.rows.filter(row =>
          current[row.line] && row.maybe > 0 && JSON.stringify(previous.get(row.line)) === JSON.stringify(row)
          && JSON.stringify(preview.matches?.[row.line]) === JSON.stringify(r.matches?.[row.line])
        ).map(row => [row.line, current[row.line]])) }));
        if (rowFilter !== "all" && !r.rows.some(row => importRowFilter(row) === rowFilter)) setRowFilter("all");
      } else {
        setDecisions(remembered);
        setTransferLine(null);
        filterRows("all");
      }
      const needsExplicitAccount = !account && r.accountIssues?.some(issue => issue.reason === "ambiguous");
      setAccountId(needsExplicitAccount ? null : r.accountId);
      setActiveMapping(mapping);
      if (mapping) setMapperOpen(false);
    } catch (e) {
      if (n !== request.current) return;
      if (!keepChoices) {
        setPreview(null);
        setTransferOverrides({});
      }
      setError(String(e));
    } finally {
      if (n === request.current) {
        reading.current = false;
        setPending(false);
      }
    }
  };
  const previewRecovery = (restore: boolean) => {
    if (path) void load(path, accountId, activeMapping, transferOverrides, true, restore);
  };
  const loadNew = (p: string) => {
    setPreview(null);
    setMapperOpen(false);
    setActiveMapping(null);
    setAccountId(null);
    setRestoreArchived(false);
    return load(p, null, null, {}, false, "auto");
  };
  const setTransferChoice = (row: ImportRow, choice: string) => {
    if (!path || pending || saving) return;
    const next = { ...transferOverrides };
    if (choice === "") delete next[row.line];
    else next[row.line] = choice === "as-income-expense" ? "" : choice;
    void load(path, accountId, activeMapping, next, true);
  };
  const transferSelect = (row: ImportRow) => {
    const choice = transferOverrides[row.line];
    const currency = choices.find(a => a.id === row.accountId)?.currencyCode;
    return (
      <>
        <select autoFocus name="transfer-row-account" aria-label={`Учёт перевода в строке ${row.line}`}
          value={choice === "" ? "as-income-expense" : choice ?? ""} disabled={saving} aria-disabled={pending || saving}
          onChange={e => setTransferChoice(row, e.target.value)}>
          <option value="">Автоматически</option>
          {!row.duplicate && <option value="as-income-expense">Доход или расход</option>}
          {!row.duplicate && <option value="@own">Свой перевод без второго счёта</option>}
          {choices.filter(a => a.id !== row.accountId && a.currencyCode === currency).map(a =>
            <option key={a.id} value={a.id}>Свой счёт · {a.name} ({a.currencySymbol})</option>)}
        </select>
        {row.duplicate && <div className="hint">Изменить учёт сохранённой строки можно в меню операции в журнале.</div>}
      </>
    );
  };
  // Файл, брошенный в окно: сразу предпросмотр.
  useEffect(() => {
    if (initialPath) void loadNew(initialPath);
    return () => { request.current++; };
  }, [initialPath]);
  const choose = async () => {
    if (pickerOpen.current || saveGuard.busy) return;
    const n = request.current;
    pickerOpen.current = true;
    try {
      const p = await pickOpen([STATEMENT, CSV]);
      if (p && n === request.current && !saveGuard.busy) void loadNew(p);
    } catch (e) {
      setError(String(e));
    } finally {
      pickerOpen.current = false;
    }
  };
  const template = async () => {
    setSaved(null);
    const p = await pickSave("Kazna — шаблон импорта.csv", [CSV]);
    if (!p) return;
    try {
      await api.writeImportTemplate(p);
      setSaved(`Шаблон сохранён: ${baseName(p)}`);
    } catch (e) {
      setError(String(e));
    }
  };
  const commit = async (skipErrors: boolean) => {
    if (reading.current || pending || mapperOpen || unresolved || !preview || !path || !canCommit || allInvalid) return;
    await saveGuard.run(async () => {
    setImporting(true);
    setError(null);
    try {
      const saved = await api.importCsv(
        path, preview.fileDigest, skipErrors,
        preview.bank || activeMapping ? accountId : null,
        null,
        activeMapping ? { ...activeMapping, decisions: Object.fromEntries(Object.entries(decisions).map(([line, d]) => [line, d.action === "add"])) } : null,
        preview.bank ? decisions : undefined,
        preview.bank ? transferOverrides : undefined,
        restoreArchived,
      );
      setLoaded({ ...saved, skippedErrors: skipErrors ? preview.errors : 0, duplicates: previousRows, paired });
      setLoadedAccount(preview.bank && statementAccounts.length === 1 ? statementAccounts[0].accountId : activeMapping ? accountId : null);
      setPreview(null);
      await refreshBudgetQueries(qc);
    } catch (e) {
      setError(String(e));
    } finally {
      setImporting(false);
    }
    });
  };

  useEffect(() => {
    if (reviewLine === null && restoreFocus.current) {
      restoreFocus.current = false;
      summaryFocus.current?.focus();
    }
  }, [reviewLine]);
  const finishReview = () => {
    restoreFocus.current = true;
    setReviewLine(null);
  };
  const reviewRow = reviewRows.find((row) => row.line === reviewLine);
  const impactRequest = useMemo(() => {
    if (!path || !preview || pending || mapperOpen || !showAmounts || allInvalid ||
        !preview.rows.length || next === "history" || next === "matches") return null;
    // Остальные нерешённые строки пропускаем. У открытой строки отсутствие
    // ответа означает пример добавления, явный пропуск даёт нулевой эффект.
    const bankDecisions: Record<number, BankImportDecision> = { ...decisions };
    if (preview.bank || activeMapping) {
      for (const row of rowsByFilter.review) {
        if (row.line !== review?.line) bankDecisions[row.line] ??= { action: "skip" };
      }
      if (review?.choice) bankDecisions[review.line] = review.choice;
    }
    return {
      path, fileDigest: preview.fileDigest, accountId: preview.bank || activeMapping ? accountId : null,
      csvMapping: activeMapping, transferOverrides, restoreArchivedAccounts: restoreArchived,
      bankDecisions, reviewLine: reviewRow?.line ?? null,
    };
  }, [path, preview, pending, mapperOpen, showAmounts, allInvalid, next, decisions, rowsByFilter,
    activeMapping, accountId, transferOverrides, restoreArchived, review, reviewRow, accountQuery.dataUpdatedAt,
    settings?.home_bank_without_transfers, settings?.bank_transfer_settings]);
  const impact = useImportImpact(impactRequest);
  const pendingChoices = review?.choice && !decisions[review.line] ? unresolved - 1 : unresolved;
  const impactPanel = <ImportImpactPanel result={impact} unresolved={pendingChoices} />;
  if (reviewRow && preview) {
    const nextRow = remaining.find((row) => row.line !== reviewLine);
    const used = new Set<string>();
    // Ключ ядра включает сторону счёта. Один перевод можно подтвердить с обеих сторон.
    for (const row of preview.rows) {
      if (row.line === reviewLine || !row.accountId || row.accountId !== reviewRow.accountId) continue;
      const choice = decisions[row.line];
      if (choice?.action === "link") used.add(choice.transactionId);
      if (row.linkedTo) for (const match of preview.matches?.[row.line] ?? []) used.add(match.id);
    }
    return <StatementRowReview key={reviewRow.line} row={reviewRow} matches={preview.matches?.[reviewRow.line] ?? []} impact={impactPanel}
      bank={!!preview.bank} currencySymbol={choices.find((a) => a.id === reviewRow.accountId)?.currencySymbol}
      showAmounts={showAmounts} used={used} choice={review?.choice} hasNext={!!nextRow} onBack={finishReview}
      onChoose={choice => setReview({ line: reviewRow.line, choice })}
      onAccept={(choice) => {
        setDecisions((previous) => ({ ...previous, [reviewRow.line]: choice }));
        if (nextRow) setReviewLine(nextRow.line);
        else finishReview();
      }} />;
  }
  if (next === "history") return <ImportHistoryDialog onClose={dismiss} saveGuard={saveGuard} />;
  if (next === "matches") return <MatchesDialog onClose={onClose} />;
  return (
    <>
    <Modal title="Импорт выписки или CSV" onClose={dismiss} dismissDisabled={saving} wide>
      <section className="import-overview-source" aria-labelledby="import-source-title">
        <div className="import-overview-intro">
          <h2 id="import-source-title" data-testid={preview?.bank ? "import-bank" : undefined}>
            {preview?.bank ? `Выписка ${preview.bank}` : "Файл для загрузки"}
          </h2>
          {!preview && <p className="muted">Сбер — PDF, Т-Банк — CSV или Excel. Для других CSV можно сопоставить столбцы.</p>}
        </div>
        <div className="import-overview-controls">
          <button type="button" className={preview ? "btn import-overview-pick" : "btn primary import-overview-pick"} disabled={saving} onClick={choose}>
            <DecorativeIcon icon={FileUp} size="control" />
            Выбрать файл
          </button>
          {path && !mapperOpen && (!allInvalid || canPlanRestore || needsAccount) && (
            <button type="button" className="btn" disabled={pending || saving} onClick={() => load(path, accountId, activeMapping)} title="Перечитать файл после исправлений">
              Проверить снова
            </button>
          )}
          {path && /\.csv$/i.test(path) && !preview?.bank && !mapperOpen && (
            <button type="button" className="btn" disabled={pending || saving} onClick={() => {
              setError(null);
              setMapperOpen(true);
            }}>Настроить столбцы CSV</button>
          )}
          <button type="button" className="link" disabled={saving} onClick={template}>Скачать шаблон CSV</button>
          <button type="button" className="link" disabled={saving} data-testid="open-import-history" onClick={() => {
            if (!saveGuard.busy) setNext("history");
          }}>История импорта</button>
        </div>
        <details className="import-overview-help">
          <summary>Как Kazna разбирает файл</summary>
          <p className="muted">
            Можно использовать таблицу CSV или Excel, в том числе выгрузку из «Операций».
            Kazna подбирает категории по правилам и данным банка, а новые помечает «(новая)».
            Повторы пропускаются, возвраты отмечаются отдельно. Найденные ручные операции связываются со строками выписки.
          </p>
          {preview?.rows.some(row => row.transferGroup) && <p className="hint" data-testid="import-transfer-policy">
            Перевод человеку входит в расходы, от человека — в доходы. Переводы между своими счетами видны в журнале и меняют остатки.
            В режиме «Без переводов» они исключены из итогов Kazna. Если владелец неизвестен, учтём сумму как доход или расход.
            Если в описании указан отправитель поступления или получатель списания, проверим точное совпадение с вашим правилом.
            Спорные совпадения предложим разобрать. Правила можно изменить в разделе «Уточнить переводы».
            Это можно уточнить в строке ниже.
          </p>}
        </details>
        <PendingStatus busy={pending}>Проверяем файл…</PendingStatus>
      </section>
      {path && mapperOpen && (
        <CsvProfileEditor
          key={path}
          path={path}
          accounts={accounts}
          showAmounts={showAmounts}
          initial={activeMapping && accountId ? { mapping: activeMapping, accountId } : null}
          pending={pending}
          onPreview={({ mapping, accountId }) => { void load(path, accountId, mapping, {}); }}
          onClose={() => { setMapperOpen(false); setError(null); }}
        />
      )}
      {preview && !mapperOpen && (
        <section className="import-overview-preview" aria-labelledby="import-preview-title">
          <div className="import-overview-heading">
            <h2 id="import-preview-title" ref={summaryFocus} tabIndex={-1}>
              {allInvalid ? "Пока нет строк для загрузки" : allAccountedFor ? (preview.errors ? "Остальные строки уже учтены" : "Все строки уже учтены")
                : reviewRows.length && !unresolved ? "Итог перед сохранением" : "Проверка перед загрузкой"}
            </h2>
            <p data-testid="import-summary" className={preview.errors ? "warn" : "muted"}>
              {baseName(path!)}: строк {preview.rows.length}, без ошибок {preview.rows.length - preview.errors}
              {preview.errors > 0 && `, с ошибками ${preview.errors}`}
              {previousRows > 0 && `, уже загружено раньше ${previousRows}`}
              {paired > 0 && `, вторых сторон переводов ${paired}`}
              {preview.toTransfers > 0 && `, станут переводами ${preview.toTransfers}`}
              {toLink > 0 && `, свяжутся с вашими записями ${toLink}`}
              {preview.doubtful > 0 && (activeMapping
                ? `, похожие строки ${preview.doubtful}`
                : `, возможные совпадения ${preview.doubtful}`)}
              {skipped > 0 && `, выбрано пропустить ${skipped}`}
            </p>
            {pendingRoundings > 0 && <p className="hint" data-testid="import-roundings">
              В Инвесткопилку · {pendingRoundings} {plural(pendingRoundings, "округление", "округления", "округлений")}. В тратах останется цена покупки.
            </p>}
            {allAccountedFor && canUpdateAnalytics && <p className="hint">Можно обновить отметки и категории из этой выписки для режима «Как в банке».</p>}
          </div>
          {impactPanel}
          {proposedRestore.length > 0 && <div className="import-restore-plan" data-testid="import-restore-plan">
            {restoreAccounts.length > 0 ? <>
              <strong>Выписка относится к закрытым счетам · {restoreAccounts.length}</strong>
              <ul>{restoreAccounts.map(a => <li key={a.id}>{a.name} · {a.currencyCode}</li>)}</ul>
              <p>При загрузке вернём эти счета из закрытых.</p>
            </> : <strong>Для выбранных действий счета можно оставить закрытыми.</strong>}
            <button type="button" className="link" disabled={pending || saving} data-testid="statement-keep-archived"
              onClick={() => previewRecovery(false)}>Оставить счета закрытыми</button>
          </div>}
          {preview.errors > 0 && <div className="import-problems" data-testid="import-problems">
            <strong>{allInvalid ? "Что мешает загрузке" : `Строки с ошибками · ${preview.errors}`}</strong>
            <ul>{problems.slice(0, 3).map(([reason, count]) =>
              <li key={reason}>{reason} <span className="muted">({count})</span></li>)}</ul>
            {problems.length > 3 && <p className="hint">Остальные причины указаны в строках таблицы.</p>}
            {needsAccount && !accounts.length && !canPlanRestore && <p>Добавьте счёт в валюте выписки в разделе «Счета».</p>}
            {canPlanRestore && !allInvalid && <button type="button" className="link" disabled={pending || saving}
              data-testid="statement-restore-preview" onClick={() => previewRecovery(true)}>
              Предпросмотр с восстановлением счетов
            </button>}
            {!allInvalid && rowFilter !== "error" && <button type="button" className="link" disabled={pending || saving}
              onClick={() => { filterRows("error"); tableViewport.current?.focus(); }}>Показать строки с ошибками</button>}
            {allInvalid && !canPlanRestore && !needsAccount && <p>После исправлений нажмите «Проверить снова» или выберите другой файл.</p>}
          </div>}
          {preview?.bank && (
            <fieldset ref={bankFields} className="row import-bank" disabled={pending || saving} style={{ border: 0, padding: 0, margin: 0 }}>
              {roundingCurrencies.map(currency => {
                const lines = preview.rows.filter(row => row.roundingCurrency === currency).map(row => row.line);
                return <Field key={currency} label={`Счёт для округлений · ${currency}`}>
                  {id => <select id={id} value={transferOverrides[lines[0]] ?? ""} onChange={e => {
                    const overrides = { ...transferOverrides };
                    for (const line of lines) {
                      if (e.target.value) overrides[line] = e.target.value;
                      else delete overrides[line];
                    }
                    void load(path!, accountId, activeMapping, overrides, true);
                  }}>
                    <option value="">Определить по выписке</option>
                    {accounts.filter(a => a.currencyCode === currency && a.type === "investment" && (a.investKind ?? "broker") === "broker")
                      .map(a => <option key={a.id} value={a.id}>{a.name}</option>)}
                  </select>}
                </Field>;
              })}
              {plannedAccounts.length > 0 && <div className="import-account-plan" data-testid="import-planned-accounts">
                <strong>Новые счета · {plannedAccounts.length}</strong>
                <ul>{plannedAccounts.map(a => <li key={a.id}>
                  {a.name} · {a.currencyCode}{a.isBroker && " · для учёта вложений"}
                </li>)}</ul>
                <p className="hint">Создадим при сохранении. Начальный остаток — ноль. Если на начало выписки уже были деньги, укажите остаток в разделе «Счета».</p>
              </div>}
              {showFallback && accounts.length > 0 && <Field label={preview.bank === "Т-Банк" ? "Счёт для неопределённых строк" : "На какой счёт"}
                hint="Используется для строк, где не удалось однозначно определить счёт. Запомним выбор для следующих выписок.">
                {(id) => <AccountSelect id={id} name="importAccount" accounts={accounts} value={accountId ?? ""} onChange={(v) => load(path!, v || null, null, {})} />}
              </Field>}
              {preview.rows.some(r => !r.error && !r.duplicate && r.unpairedOwnTransfer && (r.transferGroup === "broker" || r.transferGroup === "savings") && transferOverrides[r.line] === undefined) &&
                <p className="hint">У некоторых вложений известна только одна сторона. Второй счёт можно выбрать в строке кнопкой «Уточнить перевод». Если брокерский счёт был заведён как карта, в разделе «Счета» укажите для него тип «Брокерский счёт / ИИС» и вид «Брокерский счёт».</p>}
            </fieldset>
          )}
          {reviewRows.length > 0 && (
            <section className="statement-review-summary" aria-label="Итог по всему файлу" data-testid="statement-totals">
              <div><span>К добавлению</span><strong>{toLoad}</strong></div>
              <div><span>Связать</span><strong>{toLink}</strong></div>
              <div><span>Пропустить</span><strong>{skipped + rowsByFilter.duplicate.length}</strong></div>
              {preview.toTransfers > 0 && <div><span>Исправить переводы</span><strong>{preview.toTransfers}</strong></div>}
              {preview.errors > 0 && <div><span>С ошибками</span><strong>{preview.errors}</strong></div>}
              {unresolved > 0 && <p role="status">Требуют решения: {unresolved}
                {remaining.some(changedDescription) && " · Есть операции с совпадающими временем и суммой, но разными описаниями."}
                {remaining.some(row => row.timeConflict && !changedDescription(row)) && " · Есть покупки с разницей в одну секунду."}
              </p>}
              {reviewRows.some(r => r.timeConflict?.remembered && decisions[r.line]?.action === "rememberSkip") &&
                <p className="hint">Для повторов применён ваш выбор из прошлой загрузки этого файла. Его можно пересмотреть.</p>}
              {chosen.length > 0 && (
                <label className="statement-revisit">Пересмотреть выбор
                  <select name="statementReviewLine" value="" disabled={pending || saving} onChange={(e) => setReviewLine(Number(e.target.value))}>
                    <option value="" disabled>Выберите строку</option>
                    {reviewRows.filter((r) => decisions[r.line]).map((r) => (
                      <option value={r.line} key={r.line}>Строка {r.line} · {statementDescription(r, showAmounts) || r.category || r.type} · {decisions[r.line].action === "link" ? "связать" : decisions[r.line].action === "add" ? "добавить" : "пропустить"}</option>
                    ))}
                  </select>
                </label>
              )}
            </section>
          )}
          {preview.rows.length > 0 && (
            <div className="row import-overview-filter">
              <Field label="Показать строки" hint="Фильтр меняет только вид таблицы. При загрузке учитывается весь файл.">
                {(id) => (
                  <select id={id} name="importRowFilter" value={rowFilter} disabled={pending || saving}
                    onChange={(e) => filterRows(e.target.value as ImportRowFilter)}>
                    {IMPORT_ROW_FILTERS.filter(({ value }) => value === "all" || rowsByFilter[value].length > 0)
                      .map(({ value, label }) => <option key={value} value={value}>{label} ({rowsByFilter[value].length})</option>)}
                  </select>
                )}
              </Field>
            </div>
          )}
          {filtered.length > IMPORT_PAGE_SIZE && <div className="import-pages" aria-label="Страницы таблицы" role="group">
            <span aria-live="polite">Строки {startRow + 1}–{Math.min(startRow + IMPORT_PAGE_SIZE, filtered.length)} из {filtered.length}</span>
            <button type="button" className="btn small" disabled={pending || saving || page === 0}
              onClick={() => setPageIndex(page - 1)}>Предыдущие</button>
            <button type="button" className="btn small" disabled={pending || saving || startRow + IMPORT_PAGE_SIZE >= filtered.length}
              onClick={() => setPageIndex(page + 1)}>Следующие</button>
          </div>}
          <div className="import-table" role="region" ref={tableViewport} aria-label="Строки файла" tabIndex={0}>
            <table className="table" data-testid="import-preview">
              <thead>
                <tr>
                  <th>Строка</th>
                  <th>Дата</th>
                  <th>Тип</th>
                  <th>Счёт</th>
                  <th>Категория</th>
                  {(preview.bank || activeMapping) && <th>{activeMapping ? "Получатель и комментарий" : "Получатель"}</th>}
                  <th>Сумма</th>
                  <th>Проверка</th>
                </tr>
              </thead>
              <tbody>
                {filtered.slice(startRow, startRow + IMPORT_PAGE_SIZE).map((r) => (
                  <tr key={r.line} className={r.error ? "bad" : r.duplicate || r.linkedTo || r.toTransfer ? "dup" : undefined} data-testid="import-row" data-error={r.error ? "1" : "0"} data-duplicate={r.duplicate ? "1" : "0"} data-linked={r.linkedTo ? "1" : "0"}>
                    <td>{r.line}</td>
                    <td>{/^\d{4}-\d{2}-\d{2}$/.test(r.date) ? formatDate(r.date) : r.date}</td>
                    <td>{r.unpairedOwnTransfer ? "Свой перевод" : r.type}
                      {r.transferGroup && r.accountId && <>
                        {!r.error && <div className="hint" data-testid="import-transfer-source" aria-live={transferLine === r.line ? "polite" : undefined}>
                          {r.categorySource === "Из сохранённой операции" ? r.categorySource
                            : transferOverrides[r.line] !== undefined ? "Ваш выбор"
                            : r.ownerSource === "rule" ? "По вашему правилу"
                            : r.ownerSource === "ask" ? "Уточните владельца. Правило не применено" : "По выписке"}
                          {r.unpairedOwnTransfer && (r.type === "Доход" ? " · поступление" : " · списание")}
                        </div>}
                        {r.duplicate && r.type === "Перевод" ? null : transferLine === r.line
                        ? transferSelect(r)
                        : <button type="button" className="link small" disabled={pending || saving}
                            aria-label={`Уточнить перевод в строке ${r.line}`} onClick={() => setTransferLine(r.line)}>Уточнить перевод</button>}
                      </>}
                    </td>
                    <td>{r.account}</td>
                    <td>
                      {r.category}
                      {r.categorySource && !(r.transferGroup && r.categorySource === "Из сохранённой операции") &&
                        <div className="hint" data-testid="import-category-source">{r.categorySource}</div>}
                    </td>
                    {(preview.bank || activeMapping) && (
                      <td className="import-payee">
                        {statementDescription(r, showAmounts)}
                        {showAmounts && r.sourceNote && <div className="muted">{r.sourceNote}</div>}
                      </td>
                    )}
                    <td className="num">{showAmounts ? r.amount : HIDDEN_AMOUNT}
                      {r.rounding && <div className="hint">В Инвесткопилку · {showAmounts ? r.rounding : HIDDEN_AMOUNT}</div>}
                    </td>
                    <td className={r.error ? "error" : "muted"}>
                      {previewRowStatus(r, bank, !!activeMapping, showAmounts, accountMessages, decisions[r.line])}
                      {settings && !r.maybe && preview.matches?.[r.line]?.length ? (
                        <details data-testid="import-preview-matches">
                          <summary>Сравнить с учётом</summary>
                          <p className="hint">{activeMapping
                            ? "Совпали счёт, дата и сумма."
                            : "Совпали счёт и сумма операции или её стороны. Даты могут отличаться."}</p>
                          {preview.matches[r.line].map((s, i) => (
                            <StatementMatchSide key={s.id} s={showAmounts ? s : { ...s, note: null }} label={r.linkedTo ? "Запись в Kazna" : `Вариант ${i + 1}`} />
                          ))}
                        </details>
                      ) : null}
                      {(preview.bank || activeMapping) && r.maybe > 0 && (
                        <button type="button" className="link" disabled={pending || saving} onClick={() => setReviewLine(r.line)}>
                          {decisions[r.line] ? "Изменить решение" : "Разобрать строку"}
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}
      {saved && (
        <p className="ok" data-testid="template-saved">
          {saved}
        </p>
      )}
      <div className={loaded ? "ok" : undefined} data-testid={loaded ? "import-done" : undefined} ref={resultFocus} tabIndex={loaded ? -1 : undefined}>
        <PendingStatus busy={importing} result={result ?? undefined}>Сохраняем операции…</PendingStatus>
        {loaded && !importing && <ImportRefundChoices importId={loaded.importId || undefined} saveGuard={saveGuard} onBusyChange={setResolvingRefund} />}
        {loaded && loaded.suggested > 0 && (
          <button className="link" data-testid="open-matches" disabled={saving} onClick={() => setNext("matches")}>Разобрать</button>
        )}
        {loaded && !statement.length && loadedAccount && accounts.some((account) => account.id === loadedAccount && account.type !== "investment") && (
          <div><button type="button" className="link" data-testid="import-reconcile" disabled={saving} onClick={() => {
            onClose();
            useUi.getState().openReconciliation(loadedAccount);
          }}>Сверить остаток по выписке</button></div>
        )}
      </div>
      <ErrorText error={error} />
      {statementSources.length < statement.length && !saving && !accountQuery.isFetching &&
        <p role="alert" className="warn">Не все счета выписки доступны для сверки.{" "}
          <button type="button" className="link" onClick={() => void accountQuery.refetch()}>Обновить счета</button>
        </p>}
      <div className="actions import-overview-actions">
        {statementSources.length > 0 && <button type="button" className="btn" data-testid="import-reconcile"
          disabled={pending || saving || statementSources.length !== statement.length} onClick={() => setReconciling(true)}>Сверить счета</button>}
        <span className="spacer" />
        <button className={allAccountedFor ? "btn primary" : "btn"} disabled={saving} onClick={dismiss}>
          Закрыть
        </button>
        {preview && !mapperOpen && unresolved > 0 && (
          <button type="button" className="btn primary" disabled={pending || saving} data-testid="statement-start-review" onClick={() => setReviewLine(remaining[0].line)}>
            Разобрать {unresolved} {plural(unresolved, "строку", "строки", "строк")}
          </button>
        )}
        {preview && !mapperOpen && allInvalid && (
          canPlanRestore
            ? <button type="button" className="btn primary" data-testid="statement-restore-preview" disabled={pending || saving}
                onClick={() => previewRecovery(true)}>Предпросмотр с восстановлением счетов</button>
            : <button type="button" className="btn primary" data-testid="statement-recover" disabled={pending || saving} onClick={() => {
                if (!needsAccount) void load(path!, accountId, activeMapping);
                else if (accounts.length) bankFields.current?.querySelector("select")?.focus();
                else { dismiss(); useUi.getState().go("accounts"); }
              }}>{needsAccount ? (accounts.length ? "Выбрать счёт" : "Открыть счета") : "Проверить снова"}</button>
        )}
        {preview && !mapperOpen && !unresolved && !allInvalid && canCommit && (
          <button type="button" className="btn primary" data-testid="statement-save" disabled={pending || saving}
            aria-busy={saving} onClick={() => commit(preview.errors > 0)}>
            {saveWithAccounts}{preview.errors > 0 && ` · пропустить ${preview.errors} с ошибками`}
          </button>
        )}
      </div>
    </Modal>
    {reconciling && <StatementReconciliation sources={statementSources} importId={loaded?.importId || null}
      fromStatement skippedErrors={loaded?.skippedErrors ?? preview?.errors} saveGuard={saveGuard} onClose={() => setReconciling(false)} />}
    </>
  );
}

export { UpdatePrompt, UpdatesCard } from "./Updates";

export type ExportFormat = "csv" | "xlsx" | "ofx";
export const FORMATS: Record<ExportFormat, { label: string; filter: typeof XLSX }> = {
  csv: { label: "Скачать в CSV", filter: CSV },
  xlsx: { label: "Скачать в Excel", filter: XLSX },
  ofx: { label: "Скачать в OFX", filter: OFX },
};

/** Выгрузка списка или отчёта: формат выбирается в меню кнопки, затем — куда сохранить. */
export function useExport(name: string, run: (path: string) => Promise<void>, formats: ExportFormat[] = ["csv", "xlsx"], enabled = true) {
  const [done, setDone] = useState<string | null>(null);
  const action = useAction(async (format: ExportFormat) => {
    const path = await pickSave(`${name}.${format}`, [FORMATS[format].filter]);
    if (!path) return;
    await run(path);
    setDone(baseName(path));
  });
  const start = (format: ExportFormat) => {
    if (enabled && !action.busy) action.run(format);
  };
  return { run: start, formats, done, error: action.error, busy: action.busy || !enabled };
}

/** Кнопка «Выгрузить» с меню форматов: «Скачать в CSV», «Скачать в Excel», «Скачать в OFX». */
export function ExportButton({ exp, disabled, title }: { exp: ReturnType<typeof useExport>; disabled?: boolean; title?: string }) {
  return <FormatMenu label="Выгрузить" formats={exp.formats} onPick={exp.run} busy={exp.busy} done={!!exp.done} disabled={disabled} title={title} />;
}

/** Кнопка с меню форматов файла; выбор пункта вызывает `onPick`. */
export function FormatMenu({ label, formats, onPick, busy, done, disabled, title, className = "btn" }: { label: string; formats: ExportFormat[]; onPick: (f: ExportFormat) => void; busy?: boolean; done?: boolean; disabled?: boolean; title?: string; className?: string }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", esc, true);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", esc, true);
    };
  }, [open]);
  return (
    <div className="export-menu" ref={ref}>
      <button type="button" className={className} aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)} aria-busy={busy} data-done={done || undefined} disabled={disabled || busy} title={title}>
        {label}
      </button>
      {open && (
        <div className="export-pop" role="menu" data-testid="export-menu">
          {formats.map((f) => (
            <button
              key={f}
              type="button"
              role="menuitem"
              data-format={f}
              disabled={disabled || busy}
              onClick={() => {
                setOpen(false);
                onPick(f);
              }}
            >
              {FORMATS[f].label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
