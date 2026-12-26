import { CrashGuard, Opening } from "./components/Crash";
import { lazy, Suspense, useEffect, useState } from "react";
import { watchDragThreshold } from "./lib/dragThreshold";
import { FORM_KEY, notifyForm } from "./lib/txnFormPrefs";
import { HEAD_KEY, notifyHead } from "./lib/headBar";
import { notifyTable, TABLE_KEY } from "./lib/txnTable";
import { FINE_KEY, notifyFine } from "./lib/fine";
import { LOOK_KEY, savedLook, showLook } from "./lib/look";
import { actionFor, comboOf, KEYS_KEY, notifyKeys, usable, useKeyMap } from "./lib/keymap";
import { ADD_KEY, NAV_KEY, navSections, notifyNav, savedNav } from "./lib/navLayout";
import { loadPrefs, prefsLoaded, prefsToApply, prefsWrite, retryPrefs, uiPrefsReadRevision } from "./lib/uiPrefs";
import { applyTheme, savedTheme } from "./lib/theme";
import { applyScale, savedScale } from "./lib/scale";
import { useModules } from "./lib/modules";
import { ContextMenuHost } from "./components/ContextMenu";
import { AutoRates } from "./components/AutoRates";
import { DemoBanner } from "./components/DemoBanner";
import { MissedReminders } from "./components/MissedReminders";
import { Palette } from "./components/Palette";
import { navigateFromShortcut } from "./components/Modal";
import { CurrencyWarning } from "./components/FormCurrency";
import { HotkeysHelp, UndoBar } from "./components/Convenience";
import { JournalActionsSlot } from "./components/SelectionBar";
import { UpdatePrompt } from "./components/DataTools";
import { Sidebar } from "./components/Sidebar";
import { TxnForm } from "./components/TxnForm";
import { isTauri } from "./lib/api";
import { useAmountPrivacyToggle, useAppInfo, useSettingsSnapshot } from "./lib/queries";
import { useStore } from "zustand";
import { amountPrivacy } from "./lib/amountPrivacy";
import { type SectionId } from "./lib/sections";
import { useUi } from "./lib/store";
import { Accounts } from "./screens/Accounts";
import { Budget } from "./screens/Budget";
import { Calendar } from "./screens/Calendar";
import { Home } from "./screens/Home";
import { Onboarding } from "./screens/Onboarding";
import { Placeholder } from "./screens/Placeholder";
import { Transactions } from "./screens/Transactions";

// Главная и журнал доступны сразу. Модули дополнительных разделов
// WebView загружает из пакета приложения при первом переходе.
const SCREENS: Partial<Record<SectionId, React.ComponentType>> = {
  home: Home,
  transactions: Transactions,
  budget: Budget,
  reports: lazy(() => import("./screens/Reports").then(m => ({ default: m.Reports }))),
  forecast: lazy(() => import("./screens/Forecast").then(m => ({ default: m.Forecast }))),
  accounts: Accounts,
  categories: lazy(() => import("./screens/Categories").then(m => ({ default: m.Categories }))),
  debts: lazy(() => import("./screens/Debts").then(m => ({ default: m.Debts }))),
  calendar: Calendar,
  notes: lazy(() => import("./screens/Notes").then(m => ({ default: m.Notes }))),
  settings: lazy(() => import("./screens/Settings").then(m => ({ default: m.Settings }))),
};

/** Ctrl+F: поле поиска на текущем экране, а если его нет — поиск в Операциях. */
function focusSearch(go: (s: SectionId) => void) {
  const field = () => document.querySelector<HTMLInputElement>("main [data-search]");
  if (field()) return field()!.focus();
  go("transactions");
  // Экран откроется на следующей отрисовке.
  let tries = 0;
  const wait = () => (field() ? field()!.focus() : ++tries < 20 && setTimeout(wait, 50));
  setTimeout(wait, 0);
}

export function App() {
  useEffect(watchDragThreshold, []);
  const [actionsSlot, setActionsSlot] = useState<HTMLDivElement | null>(null);
  const info = useAppInfo();
  // Форму слушает TxnForm. Открытие и отмена не должны заново строить экран под ней.
  const section = useUi(s => s.section);
  const visit = useUi(s => s.visit);
  const help = useUi(s => s.help);
  const palette = useUi(s => s.palette);
  const { go, openTxnForm, setHelp, setPalette } = useUi.getState();
  const settingsSnapshot = useSettingsSnapshot().data;
  const togglePrivacy = useAmountPrivacyToggle();
  const privacyFailed = useStore(amountPrivacy.state, s => s.failed);
  const prefsFailed = useStore(prefsWrite, s => s.failed);
  // Г13: настройки вида — копия в базе; после восстановления копии берём их оттуда.
  // Копия вида в базе: при запуске и после восстановления копии в открытой программе.
  useEffect(() => {
    if (!settingsSnapshot || settingsSnapshot.prefsRevision === null || settingsSnapshot.prefsRevision !== uiPrefsReadRevision()) return;
    const raw = settingsSnapshot.settings.ui_prefs;
    if (!prefsToApply(raw)) return;
    // Уже работающее окно получило другую копию из базы (восстановление): база главнее.
    const restored = loadPrefs(raw, localStorage, { restore: prefsLoaded() });
    if (restored.includes("p-treasury-theme")) applyTheme(savedTheme());
    if (restored.includes("p-treasury-scale")) applyScale(savedScale());
    if (restored.some((k) => k === NAV_KEY || k === ADD_KEY)) notifyNav();
    if (restored.includes(FORM_KEY)) notifyForm();
    if (restored.includes(HEAD_KEY)) notifyHead();
    if (restored.includes(LOOK_KEY)) showLook(savedLook());
    if (restored.includes(KEYS_KEY)) notifyKeys();
    if (restored.includes(TABLE_KEY)) notifyTable();
    if (restored.includes(FINE_KEY)) notifyFine();
  }, [settingsSnapshot]);
  // Г3: выключенный модуль — его раздел недоступен; если он открыт, возвращаемся на Главную.
  const { sectionOn } = useModules();
  const sectionHidden = !sectionOn(section);
  useEffect(() => {
    if (sectionHidden) go("home");
  }, [sectionHidden, go]);

  // Ctrl+1…9: разделы меню (закреплены). Остальное — по своим клавишам (Г10, lib/keymap.ts):
  // по умолчанию Ctrl+N расход, Ctrl+T перевод, Ctrl+K поиск по всему, Ctrl+F поиск, Ctrl+H суммы, F1 справка.
  const keyMap = useKeyMap();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing) return;
      if (e.ctrlKey && !e.altKey && !e.shiftKey) {
        const n = Number(e.key);
        const menu = navSections(savedNav(), sectionOn);
        if (n >= 1 && n <= 9 && menu[n - 1]) {
          e.preventDefault();
          const target = menu[n - 1].id;
          if (!e.repeat && useUi.getState().section !== target) navigateFromShortcut(() => go(target));
          return;
        }
      }
      const combo = comboOf(e);
      const action = combo && usable(combo) ? actionFor(keyMap, combo) : null;
      if (!action) return;
      e.preventDefault();
      if (e.repeat) return;
      if (action === "hideAmounts") return togglePrivacy();
      navigateFromShortcut(() => {
        if (action === "help") setHelp(true);
        else if (action === "newExpense") openTxnForm({ mode: "new", type: "expense" });
        else if (action === "newIncome") openTxnForm({ mode: "new", type: "income" });
        else if (action === "newTransfer") openTxnForm({ mode: "new", type: "transfer" });
        else if (action === "palette") setPalette(true);
        else if (action === "search") focusSearch(go);
      });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [go, openTxnForm, setHelp, setPalette, togglePrivacy, keyMap, sectionOn]);

  if (!isTauri()) {
    return <div className="wizard"><div className="card wizard-card">Kazna работает как приложение для ПК. Откройте его через установленную программу.</div></div>;
  }
  if (info.error) {
    return (
      <div className="wizard">
        <div className="card wizard-card">
          <h1>Не удалось открыть данные</h1>
          <p className="error">{String(info.error)}</p>
        </div>
      </div>
    );
  }
  if (!info.data) return <Opening />;
  if (!info.data.onboardingDone) return <Onboarding />;

  const Screen = SCREENS[section];
  return (
    <div className="layout">
      <Sidebar />
      <main className="content" data-section={section}>
        {privacyFailed && <p className="error" role="alert">Не удалось сохранить настройку видимости. Суммы скрыты.</p>}
        {prefsFailed && (
          <p className="error" role="alert">
            Не удалось сохранить настройки оформления в бюджете.{" "}
            <button type="button" className="link" onClick={retryPrefs}>Повторить сохранение</button>
          </p>
        )}
        <CurrencyWarning />
        <DemoBanner />
        <JournalActionsSlot.Provider value={actionsSlot}>
          <CrashGuard key={`${section}-${visit}`} inline>
            <Suspense fallback={<div className="section-opening" role="status">Открываем раздел…</div>}>
              {Screen ? <Screen key={visit} /> : <Placeholder id={section} />}
            </Suspense>
          </CrashGuard>
        </JournalActionsSlot.Provider>
        <div className="journal-feedback">
          <div ref={setActionsSlot} />
          <UndoBar />
        </div>
      </main>
      <AutoRates />
      <MissedReminders />
      <UpdatePrompt />
      {help && <HotkeysHelp onClose={() => setHelp(false)} />}
      {palette && <Palette />}
      <TxnForm />
      <ContextMenuHost />
    </div>
  );
}
