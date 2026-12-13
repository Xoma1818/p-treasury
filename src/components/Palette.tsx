import { useQuery } from "@tanstack/react-query";
import { useModules } from "../lib/modules";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { api, type SearchHit } from "../lib/api";
import { formatDate, today } from "../lib/dates";
import { comboFor, useKeyMap } from "../lib/keymap";
import { useAmountPrivacyToggle, useSettings } from "../lib/queries";
import { SECTIONS, type SectionId } from "../lib/sections";
import { navSections, useNavPrefs } from "../lib/navLayout";
import { useUi } from "../lib/store";
import { SETTINGS } from "../lib/settingsDirectory";
import { applyTheme, savedTheme } from "../lib/theme";
import { currentBudgetGeneration, watchBudgetGeneration } from "../lib/uiPrefs";
import { SectionIcon } from "./SectionIcon";
import { Money } from "./Money";

interface Item {
  key: string;
  group: string;
  title: string;
  detail?: ReactNode;
  section: SectionId;
  run: () => void;
  /** Другие слова, по которым находится пункт («тема», «тёмная»…). */
  words?: string;
}


const HIT_GROUP: Record<SearchHit["kind"], [string, SectionId]> = {
  note: ["Заметки", "notes"],
  event: ["Поездки и события", "budget"],
  debt: ["Займы и долги", "debts"],
  asset: ["Имущество", "accounts"],
  goal: ["Цели", "home"],
  tag: ["Теги", "transactions"],
};

const norm = (s: string) => s.toLowerCase().replace(/ё/g, "е");

/** После восстановления даже тот же файл может содержать другие записи с теми же ID.
 * При повторной загрузке и ошибке React Query сохраняет прошлые данные. Их не предлагаем. */
function usePaletteData<T>(generation: number | null, key: readonly unknown[], queryFn: () => Promise<T>, enabled = true) {
  const ready = enabled && generation !== null;
  const query = useQuery({ queryKey: ["palette", generation, ...key], queryFn, enabled: ready });
  return ready && query.isSuccess && query.fetchStatus === "idle" && !query.isPlaceholderData ? query.data : undefined;
}

/** Поиск по всему (Ctrl+K): разделы, действия, счета, категории, виды,
 *  заметки, события, долги, цели и операции. Стрелки, Enter, Esc. */
export function Palette() {
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration, currentBudgetGeneration);
  const { setPalette, go, showTransactions, openTxnForm, openDebt, openView, openReport, openSettings, setHelp } = useUi();
  const settings = useSettings().data;
  const hidden = !settings || settings.hide_amounts === "1";
  const togglePrivacy = useAmountPrivacyToggle();
  const { sectionOn, on } = useModules();
  const subsEnabled = on("subs");
  const { nav } = useNavPrefs();
  const keys = useKeyMap();
  const [q, setQ] = useState("");
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [deb, setDeb] = useState("");
  const list = useRef<HTMLUListElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const active = document.activeElement;
    if (active !== input.current) opener.current = active instanceof HTMLElement && active !== document.body ? active : null;
    input.current?.focus();
  }, []);
  const accounts = usePaletteData(generation, ["accounts", today()], () => api.listAccounts()) ?? [];
  const categories = usePaletteData(generation, ["categories"], () => api.listCategories()) ?? [];
  const views = usePaletteData(generation, ["views"], () => api.listViews(null)) ?? [];
  useEffect(() => {
    const t = setTimeout(() => setDeb(q.trim()), 150);
    return () => clearTimeout(t);
  }, [q]);
  // В отключённом запросе остаются данные из кеша. До совпадения текста не даём по ним перейти.
  const current = deb.length >= 2 && deb === q.trim();
  const hits = usePaletteData(generation, ["globalSearch", deb], () => api.globalSearch(deb), current) ?? [];
  const txns = usePaletteData(generation, ["transactions", deb], () => api.listTransactions({ search: deb, limit: 6 }), current)?.items ?? [];
  const close = () => setPalette(false);
  const cancel = () => {
    close();
    const target = opener.current;
    if (target?.isConnected) target.focus();
    if (!target || document.activeElement !== target) document.getElementById("nav-search")?.focus();
  };

  const items = useMemo<Item[]>(() => {
    const n = norm(q.trim());
    const has = (...s: (string | null | undefined)[]) => !n || s.some((x) => x && norm(x).includes(n));
    const out: Item[] = [];
    const actions: Item[] = [
      { key: "a-exp", group: "Действия", title: "Новый расход", detail: comboFor(keys, "newExpense"), section: "transactions", run: () => openTxnForm({ mode: "new", type: "expense" }) },
      { key: "a-inc", group: "Действия", title: "Новый доход", detail: comboFor(keys, "newIncome"), section: "transactions", run: () => openTxnForm({ mode: "new", type: "income" }) },
      { key: "a-tr", group: "Действия", title: "Новый перевод", detail: comboFor(keys, "newTransfer"), section: "transactions", run: () => openTxnForm({ mode: "new", type: "transfer" }) },
    ];
    if (subsEnabled) actions.push({ key: "a-subs", group: "Действия", title: "Подписки и регулярные платежи", section: "reports", run: () => openReport("subs") });
    actions.push({ key: "a-year", group: "Действия", title: "Итоги года", section: "reports", run: () => openReport("year") });
    // Переключатели — только по запросу, чтобы пустой список оставался коротким.
    if (n) {
      const theme = savedTheme();
      const themeTitle = theme === "system" ? "Переключить светлую и тёмную тему"
        : theme === "dark" ? "Светлая тема" : "Тёмная тема";
      actions.push(
        { key: "a-hide", group: "Действия", title: hidden ? "Показать суммы" : "Скрыть суммы", detail: comboFor(keys, "hideAmounts"), words: "скрыть показать суммы деньги глаз", section: "settings", run: togglePrivacy },
        { key: "a-theme", group: "Действия", title: themeTitle, words: "тема светлая тёмная тёмный оформление цвет", section: "settings", run: () => applyTheme(document.documentElement.dataset.theme === "dark" ? "light" : "dark") },
        { key: "a-theme-system", group: "Действия", title: "Тема как в системе", words: "тема оформление windows цвет", section: "settings", run: () => applyTheme("system") },
        { key: "a-keys", group: "Действия", title: "Горячие клавиши", detail: comboFor(keys, "help"), words: "клавиши сочетания справка", section: "settings", run: () => setHelp(true) },
      );
    }
    out.push(...actions.filter((a) => has(a.title, a.words)));
    const menu = navSections(nav, sectionOn);
    for (const s of SECTIONS) {
      if (!sectionOn(s.id) || !has(s.title, s.hint)) continue;
      const index = menu.findIndex((item) => item.id === s.id);
      out.push({ key: `s-${s.id}`, group: "Разделы", title: s.title, detail: index >= 0 && index < 9 ? `Ctrl+${index + 1}` : s.hint, section: s.id, run: () => go(s.id) });
    }
    if (n)
      SETTINGS.filter((x) => has(x.title, x.words)).forEach((x) =>
        out.push({ key: `set-${x.key}`, group: "Настройки", title: x.title, section: "settings", run: () => openSettings({ section: x.section, field: x.field, dialog: x.dialog }) }),
      );
    if (n) {
      accounts.filter((a) => has(a.name)).slice(0, 5).forEach((a) => out.push({
        key: `acc-${a.id}`, group: "Счета", title: a.name, section: "accounts",
        detail: <Money amount={a.balance} symbol={a.currencySymbol} currencyCode={a.currencyCode} minorUnits={a.minorUnits} />,
        run: () => showTransactions({ accountId: a.id }),
      }));
      categories.filter((c) => has(c.name)).slice(0, 5).forEach((c) => out.push({ key: `cat-${c.id}`, group: "Категории", title: c.name, detail: c.kind === "income" ? "доход" : "расход", section: "categories", run: () => showTransactions({ categoryId: c.id }) }));
      views.filter((v) => has(v.name)).slice(0, 5).forEach((v) => out.push({ key: `v-${v.id}`, group: "Сохранённые виды", title: v.name, section: v.kind === "report" ? "reports" : "transactions", run: () => openView(v) }));
      hits.forEach((h) => {
        const [group, section] = HIT_GROUP[h.kind];
        const run = h.kind === "debt" ? () => openDebt(h.id) : h.kind === "tag" ? () => showTransactions({ tagId: h.id }) : () => go(section);
        const detail = h.detail && /^\d{4}-\d{2}-\d{2}$/.test(h.detail) ? formatDate(h.detail) : (h.detail ?? undefined);
        out.push({ key: `h-${h.kind}-${h.id}`, group, title: h.title, detail, section, run });
      });
      txns.forEach((t) =>
        out.push({
          key: `t-${t.id}`,
          group: "Операции",
          title: t.payee || t.categoryName || t.note || "Операция",
          detail: <>{formatDate(t.date)} · <Money amount={t.amount} symbol={t.currencySymbol} currencyCode={t.currencyCode} minorUnits={t.minorUnits} /></>,
          section: "transactions",
          run: () => openTxnForm({ mode: "edit", txn: t }),
        }),
      );
      out.push({ key: "all", group: "Операции", title: `Все операции с «${q.trim()}»`, section: "transactions", run: () => showTransactions({ search: q.trim() }) });
    }
    return out;
  }, [q, keys, accounts, categories, views, hits, txns, go, showTransactions, openTxnForm, openDebt, openView, openReport, openSettings, setHelp, hidden, togglePrivacy, sectionOn, subsEnabled, nav]);

  const active = activeKey === null ? 0 : items.findIndex(it => it.key === activeKey);
  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, q]);

  const pick = (it: Item | undefined) => {
    if (!it || generation === null || generation !== currentBudgetGeneration()) return;
    close();
    it.run();
  };
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      return cancel();
    }
    if (e.key === "Tab") e.preventDefault(); // Единственное поле, варианты выбирают стрелками.
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next = e.key === "ArrowDown" ? Math.min(items.length - 1, active + 1) : Math.max(0, active - 1);
      setActiveKey(items[next]?.key ?? null);
    } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (!e.repeat) pick(items[active]);
    }
  };

  let lastGroup = "";
  return (
    <div className="palette" onMouseDown={(e) => {
      if (e.target === e.currentTarget) { e.preventDefault(); cancel(); }
    }}>
      <div className="palette-box" role="dialog" aria-modal="true" aria-label="Поиск по всему" data-testid="palette"
        onMouseDown={(e) => { if (e.target !== input.current) e.preventDefault(); }}>
        <input
          ref={input}
          name="paletteQuery"
          placeholder="Найти раздел, счёт, заметку, операцию…"
          value={q}
          onChange={(e) => { setQ(e.target.value); setActiveKey(null); }}
          onKeyDown={onKey}
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-list"
          aria-activedescendant={items[active] ? `pal-${items[active].key}` : undefined}
        />
        <ul className="palette-list" id="palette-list" role="listbox" ref={list}>
          {items.map((it, i) => {
            const head = it.group !== lastGroup ? it.group : null;
            lastGroup = it.group;
            return (
              <li key={it.key} role="presentation">
                {head && <div className="palette-group">{head}</div>}
                <div
                  id={`pal-${it.key}`}
                  role="option"
                  aria-selected={i === active}
                  className="palette-item"
                  data-testid="palette-item"
                  onMouseMove={() => it.key !== activeKey && setActiveKey(it.key)}
                  onClick={() => pick(it)}
                >
                  <SectionIcon id={it.section} />
                  <span className="p-title">{it.title}</span>
                  {it.detail && <span className="p-detail">{it.detail}</span>}
                </div>
              </li>
            );
          })}
        </ul>
        {items.length === 0 && <div className="palette-empty">Ничего не нашлось</div>}
        <div className="palette-foot">
          <span>
            <kbd>↑</kbd> <kbd>↓</kbd> выбрать
          </span>
          <span>
            <kbd>Enter</kbd> открыть
          </span>
          <span>
            <kbd>Esc</kbd> закрыть
          </span>
        </div>
      </div>
    </div>
  );
}
