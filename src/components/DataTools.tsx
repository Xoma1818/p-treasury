import { useQueryClient } from "@tanstack/react-query";
import { FileUp } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, type BankImportDecision, type CsvMapping, type ImportPreview, type ImportRow, type ImportSaved } from "../lib/api";
import { CsvProfileEditor } from "./CsvProfileEditor";
import { importRowExplanation } from "../lib/importRowExplanation";
import { ImportHistoryDialog, MatchesDialog, StatementMatchSide } from "./ImportHistory";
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
import { HIDDEN_AMOUNT } from "../lib/money";
import { plural } from "../lib/receipt";
import { StatementRowReview } from "./StatementRowReview";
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
  { value: "link", label: "Связь с вашей записью" },
  { value: "conversion", label: "Станут переводами" },
  { value: "add", label: "Новые без совпадений" },
] as const;

type ImportRowFilter = (typeof IMPORT_ROW_FILTERS)[number]["value"];

function importRowFilter(row: ImportRow): Exclude<ImportRowFilter, "all"> {
  if (row.error) return "error";
  if (row.toTransfer) return "conversion";
  if (row.duplicate) return "duplicate";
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

function previewRowStatus(row: ImportRow, bank: boolean, mapped: boolean, showAmounts: boolean, decision?: BankImportDecision) {
  if (decision?.action === "link") return "Свяжем с выбранной операцией.";
  if (decision?.action === "add") return "Добавим отдельную операцию.";
  if (decision?.action === "skip") return "Пропустим в этой загрузке.";
  if (!showAmounts && row.error) return "Проверьте данные строки.";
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
  const [mapperOpen, setMapperOpen] = useState(false);
  const [decisions, setDecisions] = useState<Record<number, BankImportDecision>>({});
  const [reviewLine, setReviewLine] = useState<number | null>(null);
  const summaryFocus = useRef<HTMLHeadingElement>(null);
  const restoreFocus = useRef(false);
  const settings = useSettings().data;
  const showAmounts = !!settings && settings.hide_amounts !== "1";
  const [rowFilter, setRowFilter] = useState<ImportRowFilter>("all");
  const rowsByFilter = useMemo(() => {
    const groups: Record<ImportRowFilter, ImportRow[]> = {
      all: preview?.rows ?? [],
      error: [],
      review: [],
      duplicate: [],
      link: [],
      conversion: [],
      add: [],
    };
    for (const row of groups.all) groups[importRowFilter(row)].push(row);
    return groups;
  }, [preview]);
  const reviewRows = preview?.bank || activeMapping ? rowsByFilter.review : [];
  const remaining = reviewRows.filter((r) => !decisions[r.line]);
  const chosen = Object.values(decisions);
  const unresolved = remaining.length;
  const skipped = chosen.filter((decision) => decision.action === "skip").length;
  const toLoad = preview ? preview.valid - reviewRows.length + chosen.filter((decision) => decision.action === "add").length : 0;
  const toLink = (preview?.linked ?? 0) + chosen.filter((decision) => decision.action === "link").length;
  const actionable = toLoad + (preview?.toTransfers ?? 0) + toLink;
  const canUpdateAnalytics = (preview?.analyticsRows ?? 0) > 0;
  const canCommit = actionable > 0 || skipped > 0 || canUpdateAnalytics;
  const saveLabel = !actionable && canUpdateAnalytics ? "Обновить банковскую аналитику" : importActionLabel(toLoad, toLink, preview?.toTransfers ?? 0);
  const [accountId, setAccountId] = useState<string | null>(null);
  // Второй счёт для переводов себе: null — запомненный, "" — «не перевод».
  const [selfId, setSelfId] = useState<string | null>(null);
  const [transferOverrides, setTransferOverrides] = useState<Record<number, string>>({});
  const [transferLine, setTransferLine] = useState<number | null>(null);
  const [loaded, setLoaded] = useState<ImportSaved | null>(null);
  const result = loaded && [
    `Загружено операций: ${loaded.added}`,
    loaded.converted > 0 && `стали переводами: ${loaded.converted}`,
    loaded.linked > 0 && `связано с вашими записями: ${loaded.linked}`,
    skipped > 0 && `по вашему выбору пропущено: ${skipped}`,
    loaded.suggested > 0 && `совпадений на проверку: ${loaded.suggested}`,
    !!loaded.analyticsRows && `строк с банковской аналитикой: ${loaded.analyticsRows}`,
  ].filter(Boolean).join(", ");
  const [loadedAccount, setLoadedAccount] = useState<string | null>(null);
  const [next, setNext] = useState<"history" | "matches" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const accounts = (useAccounts().data ?? []).filter((a) => !a.archived);
  const plannedAccounts = preview?.plannedAccounts ?? [];
  const choices = [...accounts, ...plannedAccounts.map(a => ({ ...a, currencySymbol: a.currencyCode, archived: false }))];
  const statementAccounts = new Set(preview?.rows.filter(row => !row.error).map(row => row.accountId));
  const statementCurrencies = new Set(choices.filter((a) => statementAccounts.has(a.id)).map((a) => a.currencyCode));
  const showFallback = preview?.bank !== "Т-Банк" || preview?.needsFallbackAccount !== false;
  const qc = useQueryClient();

  // Предпросмотр, по которому идёт загрузка: пока новый не пришёл, кнопки
  // загрузки выключены, а ответ на устаревший запрос не показывается.
  const [pending, setPending] = useState(false);
  const allAccountedFor = !pending && !mapperOpen && !!preview?.rows.length
    && rowsByFilter.duplicate.length === preview.rows.length && actionable === 0;
  const request = useRef(0);
  const [localSaveGuard] = useState(() => new ImportSaveGuard());
  const saveGuard = suppliedSaveGuard ?? localSaveGuard;
  const dismiss = () => {
    if (!saveGuard.busy) onClose();
  };
  const [saving, setSaving] = useState(false);
  const load = async (
    p: string,
    account: string | null = accountId,
    self: string | null = selfId,
    mapping: CsvMapping | null = null,
    overrides: Record<number, string> = transferOverrides,
    editingTransfer = false,
  ) => {
    if (saveGuard.busy) return;
    const n = ++request.current;
    setError(null);
    setLoaded(null);
    if (!editingTransfer) setDecisions({});
    setReviewLine(null);
    setLoadedAccount(null);
    setPending(true);
    setPath(p);
    try {
      const r = await api.importPreview(p, account, self, mapping, overrides);
      if (n !== request.current) return;
      if (Object.keys(overrides).length && preview?.fileDigest.split(":")[0] !== r.fileDigest.split(":")[0]) {
        throw new Error("Файл изменился. Нажмите «Проверить снова» и заново выберите счета для строк.");
      }
      setPreview(r);
      setTransferOverrides(overrides);
      if (editingTransfer && preview) {
        const previous = new Map(preview.rows.map(row => [row.line, row]));
        setDecisions(current => Object.fromEntries(r.rows.filter(row =>
          current[row.line] && row.maybe > 0 && JSON.stringify(previous.get(row.line)) === JSON.stringify(row)
          && JSON.stringify(preview.matches?.[row.line]) === JSON.stringify(r.matches?.[row.line])
        ).map(row => [row.line, current[row.line]])));
        if (rowFilter !== "all" && !r.rows.some(row => importRowFilter(row) === rowFilter)) setRowFilter("all");
      } else {
        setTransferLine(null);
        setRowFilter("all");
      }
      setSelfId(self);
      setAccountId(r.accountId);
      setActiveMapping(mapping);
      if (mapping) setMapperOpen(false);
    } catch (e) {
      if (n !== request.current) return;
      setPreview(null);
      setTransferOverrides({});
      setError(String(e));
    } finally {
      if (n === request.current) setPending(false);
    }
  };
  const loadNew = (p: string) => {
    setMapperOpen(false);
    setActiveMapping(null);
    setAccountId(null);
    setSelfId(null);
    return load(p, null, null, null, {});
  };
  const setTransferChoice = (rows: ImportRow[], choice: string) => {
    if (!path || pending || saving) return;
    const next = { ...transferOverrides };
    for (const row of rows) {
      if (choice === "") delete next[row.line];
      else next[row.line] = choice === "as-income-expense" ? "" : choice;
    }
    void load(path, accountId, selfId, null, next, true);
  };
  const transferSelect = (rows: ImportRow[], name: string, label: string) => {
    const choice = transferOverrides[rows[0].line];
    const mixed = rows.some(row => transferOverrides[row.line] !== choice);
    const sourceIds = new Set(rows.map(row => row.accountId));
    const currencies = new Set(choices.filter(a => sourceIds.has(a.id)).map(a => a.currencyCode));
    return (
      <select name={name} aria-label={label} value={mixed ? "mixed" : choice === "" ? "as-income-expense" : choice ?? ""}
        disabled={pending || saving} onChange={e => setTransferChoice(rows, e.target.value)}>
        {mixed && <option value="mixed" disabled>Разные решения по строкам</option>}
        <option value="">По выписке</option>
        <option value="as-income-expense">Доход или расход</option>
        {choices.filter(a => !sourceIds.has(a.id) && currencies.size === 1 && currencies.has(a.currencyCode)).map(a =>
          <option key={a.id} value={a.id}>Свой счёт · {a.name} ({a.currencySymbol})</option>)}
      </select>
    );
  };
  // Файл, брошенный в окно: сразу предпросмотр.
  useEffect(() => {
    if (initialPath) void loadNew(initialPath);
  }, [initialPath]);
  const choose = async () => {
    const p = await pickOpen([STATEMENT, CSV]);
    if (p) await loadNew(p);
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
    if (pending || mapperOpen || unresolved || !preview || preview.needsTransferChoice || !path) return;
    await saveGuard.run(async () => {
    setSaving(true);
    setError(null);
    try {
      setLoaded(await api.importCsv(
        path, preview.fileDigest, skipErrors,
        preview.bank || activeMapping ? accountId : null,
        preview.bank ? selfId : null,
        activeMapping ? { ...activeMapping, decisions: Object.fromEntries(Object.entries(decisions).map(([line, d]) => [line, d.action === "add"])) } : null,
        preview.bank ? decisions : undefined,
        preview.bank ? transferOverrides : undefined,
      ));
      setLoadedAccount(preview.bank && statementAccounts.size === 1 ? [...statementAccounts][0] ?? null : activeMapping ? accountId : null);
      setPreview(null);
      await qc.invalidateQueries();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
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
    return <StatementRowReview key={reviewRow.line} row={reviewRow} matches={preview.matches?.[reviewRow.line] ?? []}
      bank={!!preview.bank} currencySymbol={accounts.find((a) => a.id === reviewRow.accountId)?.currencySymbol}
      showAmounts={showAmounts} used={used} initial={decisions[reviewRow.line]} hasNext={!!nextRow} onBack={finishReview}
      onAccept={(choice) => {
        setDecisions((previous) => ({ ...previous, [reviewRow.line]: choice }));
        if (nextRow) setReviewLine(nextRow.line);
        else finishReview();
      }} />;
  }
  if (next === "history") return <ImportHistoryDialog onClose={onClose} />;
  if (next === "matches") return <MatchesDialog onClose={onClose} />;
  return (
    <Modal title="Импорт выписки или CSV" onClose={dismiss} dismissDisabled={saving} wide>
      <section className="import-overview-source" aria-labelledby="import-source-title">
        <div className="import-overview-intro">
          <h2 id="import-source-title">Файл для загрузки</h2>
          <p className="muted">Сбер — PDF, Т-Банк — CSV или Excel. Для других CSV можно сопоставить столбцы.</p>
        </div>
        <div className="import-overview-controls">
          <button type="button" className={preview ? "btn import-overview-pick" : "btn primary import-overview-pick"} disabled={saving} onClick={choose}>
            <DecorativeIcon icon={FileUp} size="control" />
            Выбрать файл
          </button>
          {path && !mapperOpen && (
            <button type="button" className="btn" disabled={pending || saving} onClick={() => load(path, accountId, selfId, activeMapping)} title="Перечитать файл после исправлений">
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
        </details>
        <PendingStatus busy={pending}>Проверяем файл…</PendingStatus>
      </section>
      {path && mapperOpen && (
        <CsvProfileEditor
          key={path}
          path={path}
          accounts={accounts}
          initial={activeMapping && accountId ? { mapping: activeMapping, accountId } : null}
          pending={pending}
          onPreview={({ mapping, accountId }) => { void load(path, accountId, null, mapping, {}); }}
          onClose={() => { setMapperOpen(false); setError(null); }}
        />
      )}
      {preview?.bank && (
        <fieldset className="row import-bank" disabled={saving} style={{ border: 0, padding: 0, margin: 0 }}>
          <span className="bank-chip" data-testid="import-bank">
            Выписка {preview.bank}
          </span>
          {plannedAccounts.length > 0 && <div className="import-account-plan" data-testid="import-planned-accounts">
            <strong>Новые счета · {plannedAccounts.length}</strong>
            <ul>{plannedAccounts.map(a => <li key={a.id}>{a.name} · {a.currencyCode}</li>)}</ul>
            <p className="hint">Создадим при сохранении. Начальный остаток — ноль. Если на начало выписки уже были деньги, укажите остаток в разделе «Счета».</p>
          </div>}
          {preview.bank === "Т-Банк" && !showFallback && <p className="hint">Счёт каждой строки определён по названию и валюте из выписки.</p>}
          {showFallback && <Field label={preview.bank === "Т-Банк" ? "Счёт для неопределённых строк" : "На какой счёт"}
            hint="Используется для строк, где не удалось однозначно определить счёт. Запомним выбор для следующих выписок.">
            {(id) => <AccountSelect id={id} name="importAccount" accounts={accounts} value={accountId ?? ""} onChange={(v) => load(path!, v || null, null, null, {})} />}
          </Field>}
          {preview.selfTransfers > 0 && (
            <Field label={`Переводы своих денег (${preview.selfTransfers}) — второй счёт`} hint="Выбор применяется к собственным переводам с одной известной стороной. Для копилки, брокерского счёта и отдельных строк можно выбрать другой счёт. Перевод человеку считается расходом, от человека — доходом.">
              {(id) => (
                <AccountSelect id={id} name="importSelfAccount"
                  accounts={choices.filter((a) => !statementCurrencies.size || statementCurrencies.has(a.currencyCode))}
                  exclude={statementAccounts.size === 1 ? [...statementAccounts][0] ?? undefined : undefined}
                  placeholder={preview.needsTransferChoice ? "Выберите, как учесть переводы" : "Определить по выписке"}
                  value={preview.selfAccountId || (selfId === "" ? "as-income-expense" : "")}
                  onChange={(v) => load(path!, accountId, v === "as-income-expense" ? "" : v || null)}>
                  <option value="as-income-expense">Записать как доходы и расходы</option>
                </AccountSelect>
              )}
            </Field>
          )}
          {(["savings", "broker"] as const).map(group => {
            const rows = preview.rows.filter(row => row.transferGroup === group && !(row.duplicate && row.type === "Перевод"));
            const label = group === "savings" ? "Инвесткопилка" : "Брокерский счёт";
            return rows.length > 0 && <label key={group} className="field">{label}
              {transferSelect(rows, `transfer-group-${group}`, label)}
            </label>;
          })}
          {preview.needsTransferChoice && <p className="hint warn" role="status">Для каждого перевода нужен другой счёт в той же валюте. Выберите второй счёт или явно укажите учёт в доходах и расходах.</p>}
        </fieldset>
      )}
      {preview && !mapperOpen && (
        <section className="import-overview-preview" aria-labelledby="import-preview-title">
          <div className="import-overview-heading">
            <h2 id="import-preview-title" ref={summaryFocus} tabIndex={-1}>
              {allAccountedFor ? "Все строки уже учтены" : reviewRows.length && !unresolved ? "Итог перед сохранением" : "Проверка перед загрузкой"}
            </h2>
            <p data-testid="import-summary" className={preview.errors ? "warn" : "muted"}>
              {baseName(path!)}: строк {preview.rows.length}, без ошибок {preview.rows.length - preview.errors}
              {preview.errors > 0 && `, с ошибками ${preview.errors}`}
              {preview.duplicates > 0 && `, уже загружено раньше ${preview.duplicates}`}
              {preview.toTransfers > 0 && `, станут переводами ${preview.toTransfers}`}
              {toLink > 0 && `, свяжутся с вашими записями ${toLink}`}
              {preview.doubtful > 0 && (activeMapping
                ? `, похожие строки ${preview.doubtful}`
                : `, возможные совпадения ${preview.doubtful}`)}
              {skipped > 0 && `, выбрано пропустить ${skipped}`}
            </p>
            {allAccountedFor && canUpdateAnalytics && <p className="hint">Можно обновить отметки и категории из этой выписки для режима «Как в банке».</p>}
          </div>
          {reviewRows.length > 0 && (
            <section className="statement-review-summary" aria-label="Итог по всему файлу" data-testid="statement-totals">
              <div><span>К добавлению</span><strong>{toLoad}</strong></div>
              <div><span>Связать</span><strong>{toLink}</strong></div>
              <div><span>Пропустить</span><strong>{skipped + rowsByFilter.duplicate.length}</strong></div>
              {preview.toTransfers > 0 && <div><span>Исправить переводы</span><strong>{preview.toTransfers}</strong></div>}
              {preview.errors > 0 && <div><span>С ошибками</span><strong>{preview.errors}</strong></div>}
              {unresolved > 0 && <p role="status">Требуют решения: {unresolved}</p>}
              {chosen.length > 0 && (
                <label className="statement-revisit">Пересмотреть выбор
                  <select name="statementReviewLine" value="" disabled={pending || saving} onChange={(e) => setReviewLine(Number(e.target.value))}>
                    <option value="" disabled>Выберите строку</option>
                    {reviewRows.filter((r) => decisions[r.line]).map((r) => (
                      <option value={r.line} key={r.line}>Строка {r.line} · {r.payee || r.category || r.type} · {decisions[r.line].action === "link" ? "связать" : decisions[r.line].action === "add" ? "добавить" : "пропустить"}</option>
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
                    onChange={(e) => setRowFilter(e.target.value as ImportRowFilter)}>
                    {IMPORT_ROW_FILTERS.filter(({ value }) => value === "all" || rowsByFilter[value].length > 0)
                      .map(({ value, label }) => <option key={value} value={value}>{label} ({rowsByFilter[value].length})</option>)}
                  </select>
                )}
              </Field>
            </div>
          )}
          <div className="import-table" role="region" aria-label="Строки файла" tabIndex={0}>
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
                {rowsByFilter[rowFilter].map((r) => (
                  <tr key={r.line} className={r.error ? "bad" : r.duplicate || r.linkedTo || r.toTransfer ? "dup" : undefined} data-testid="import-row" data-error={r.error ? "1" : "0"} data-duplicate={r.duplicate ? "1" : "0"} data-linked={r.linkedTo ? "1" : "0"}>
                    <td>{r.line}</td>
                    <td>{/^\d{4}-\d{2}-\d{2}$/.test(r.date) ? formatDate(r.date) : r.date}</td>
                    <td>{r.type}
                      {r.transferGroup && r.accountId && (r.duplicate && r.type === "Перевод" && r.categorySource === "Из сохранённой операции"
                        ? <span className="hint">Тип можно изменить в журнале операций.</span>
                        : transferLine === r.line
                        ? transferSelect([r], "transfer-row-account", `Учёт перевода в строке ${r.line}`)
                        : <button type="button" className="link small" disabled={pending || saving}
                            aria-label={`Уточнить перевод в строке ${r.line}`} onClick={() => setTransferLine(r.line)}>Уточнить перевод</button>)}
                    </td>
                    <td>{r.account}</td>
                    <td>
                      {r.category}
                      {r.categorySource && <div className="hint" data-testid="import-category-source">{r.categorySource}</div>}
                    </td>
                    {(preview.bank || activeMapping) && (
                      <td className="import-payee">
                        {r.payee}
                        {showAmounts && r.sourceNote && <div className="muted">{r.sourceNote}</div>}
                      </td>
                    )}
                    <td className="num">{showAmounts ? r.amount : HIDDEN_AMOUNT}</td>
                    <td className={r.error ? "error" : "muted"}>
                      {previewRowStatus(r, !!preview.bank, !!activeMapping, showAmounts, decisions[r.line])}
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
      <div className={loaded ? "ok" : undefined} data-testid={loaded ? "import-done" : undefined}>
        <PendingStatus busy={saving} result={result ?? undefined}>Сохраняем операции…</PendingStatus>
        {loaded && loaded.suggested > 0 && (
          <button className="link" data-testid="open-matches" disabled={saving} onClick={() => setNext("matches")}>Разобрать</button>
        )}
        {loaded && loadedAccount && accounts.some((account) => account.id === loadedAccount && account.type !== "investment") && (
          <div><button type="button" className="link" data-testid="import-reconcile" disabled={saving} onClick={() => {
            onClose();
            useUi.getState().openReconciliation(loadedAccount);
          }}>Сверить остаток по выписке</button></div>
        )}
      </div>
      <ErrorText error={error} />
      <div className="actions import-overview-actions">
        {preview && !mapperOpen && !unresolved && preview.errors > 0 && canCommit && (
          <button className="btn primary" disabled={pending || saving || preview.needsTransferChoice} aria-busy={saving} onClick={() => commit(true)}>
            {actionable || canUpdateAnalytics ? `${saveLabel} (без строк с ошибками)` : "Завершить без загрузки"}
          </button>
        )}
        <span className="spacer" />
        <button className={allAccountedFor ? "btn primary" : "btn"} disabled={saving} onClick={dismiss}>
          Закрыть
        </button>
        {preview && !mapperOpen && unresolved > 0 && (
          <button type="button" className="btn primary" disabled={pending || saving} data-testid="statement-start-review" onClick={() => setReviewLine(remaining[0].line)}>
            Разобрать {unresolved} {plural(unresolved, "строку", "строки", "строк")}
          </button>
        )}
        {preview && !mapperOpen && !unresolved && canCommit && (
          <button className={preview.errors ? "btn" : "btn primary"} data-testid="statement-save" disabled={pending || saving || preview.needsTransferChoice || preview.errors > 0} aria-busy={saving} onClick={() => commit(false)} title={preview.errors ? "Сначала исправьте строки с ошибками" : undefined}>
            {saveLabel}
          </button>
        )}
      </div>
    </Modal>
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
