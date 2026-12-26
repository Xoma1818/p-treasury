import { useQuery } from "@tanstack/react-query";
import { GuidancePanel } from "./DailyOutlook";
import { Bell, ChartColumn, Ellipsis, Keyboard, ListFilter, Moon, PanelsTopLeft, Search, Star, Sun } from "lucide-react";
import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../lib/api";
import { useModules } from "../lib/modules";
import { splitNavigation, useNavPrefs } from "../lib/navLayout";
import type { SectionId } from "../lib/sections";
import { moveRailMarker } from "../lib/motion";
import { useUi } from "../lib/store";
import { applyTheme, THEME_LABELS, useTheme } from "../lib/theme";
import { Brand } from "./Brand";
import { HideAmountsSwitch } from "./Convenience";
import { DecorativeIcon } from "./DecorativeIcon";
import { Modal } from "./Modal";
import { moveButtonFocus, RailMenu, RailTooltip } from "./RailOverlays";
import { SectionIcon } from "./SectionIcon";
import { TabSettings } from "./TabSettings";

let schemeQuery: MediaQueryList | undefined;
const systemScheme = () => schemeQuery ??= window.matchMedia("(prefers-color-scheme: dark)");
function watchSystemTheme(update: () => void) {
  const scheme = systemScheme();
  scheme.addEventListener("change", update);
  return () => scheme.removeEventListener("change", update);
}

function ThemeSwitch() {
  const theme = useTheme();
  const dark = useSyncExternalStore(watchSystemTheme, () => systemScheme().matches);
  const selected = theme === "system" ? (dark ? "dark" : "light") : theme;
  return (
    <div role="group" className="pulse-theme" data-testid="theme-switch" aria-label={`Тема: ${THEME_LABELS[theme]}`}>
      {(["light", "dark"] as const).map(value => (
        <button key={value} type="button" aria-pressed={selected === value} data-testid={`theme-${value}`}
          aria-label={THEME_LABELS[value]} data-rail-tip={`${THEME_LABELS[value]} тема`}
          onClick={() => { if (theme !== value) applyTheme(value); }}>
          <DecorativeIcon icon={value === "light" ? Sun : Moon} size="control" />
          <span>{THEME_LABELS[value]}</span>
        </button>
      ))}
    </div>
  );
}

export function Sidebar() {
  const [iconsOnly, setIconsOnly] = useState(() => {
    try { return localStorage.getItem("kazna.railCompact") === "1"; } catch { return false; }
  });
  const [dialog, setDialog] = useState<"tabs" | "views" | "guidance" | null>(null);
  const section = useUi(s => s.section);
  const { go, setHelp, setPalette, openView } = useUi.getState();
  const { sectionOn } = useModules();
  const { nav } = useNavPrefs();
  const views = useQuery({ queryKey: ["views", "all"], queryFn: () => api.listViews(null) }).data ?? [];
  const { tabs, more } = splitNavigation(nav, sectionOn);
  const rail = useRef<HTMLElement>(null);
  const previousMark = useRef<HTMLElement | null>(null);
  const activeTab = tabs.find(item => item.id === section)?.id;
  useLayoutEffect(() => {
    const current = rail.current?.querySelector<HTMLElement>('[aria-current="page"] .rail-mark') ?? null;
    const previous = previousMark.current;
    previousMark.current = current;
    if (!current) {
      previous?.getAnimations().forEach(animation => animation.cancel());
      return;
    }
    // Первое уведомление приходит уже после расчёта раскладки и до покраски.
    // Чтение координат при монтировании иначе синхронно раскладывает весь журнал.
    const observer = new ResizeObserver(() => {
      observer.disconnect();
      moveRailMarker(previous, current);
    });
    observer.observe(current);
    return () => observer.disconnect();
  }, [section, activeTab]);
  const visit = (id: SectionId) => { if (section !== id) go(id); };
  const viewsAction = views.length ? [{
    id: "views", name: "Мои виды", testId: "open-nav-views",
    icon: <DecorativeIcon icon={Star} />, pick: () => setDialog("views"),
  }] : [];
  const choices = [
    ...(nav.viewsTop ? viewsAction : []),
    ...more.map(item => ({
      id: item.id, name: item.title, section: item.id, current: section === item.id,
      icon: <SectionIcon id={item.id} />, pick: () => visit(item.id),
    })),
    ...(!nav.viewsTop ? viewsAction : []),
    { id: "guidance", name: "Уведомления и итоги недели", testId: "nav-guidance",
      icon: <DecorativeIcon icon={Bell} />, pick: () => setDialog("guidance") },
    { id: "tabs", name: "Настроить вкладки", testId: "customize-tabs",
      icon: <DecorativeIcon icon={PanelsTopLeft} />, pick: () => setDialog("tabs") },
    { id: "keys", name: "Горячие клавиши", testId: "hotkeys-open",
      icon: <DecorativeIcon icon={Keyboard} />, pick: () => setHelp(true) },
  ];
  return (
    <>
      <header className="pulse-nav" data-icons-only={iconsOnly || undefined}>
        <nav ref={rail} className="app-nav" aria-label="Разделы">
          <div className="pulse-brand">
            <button type="button" className="pulse-home-link" aria-label="На главную" onClick={() => visit("home")}>
              <Brand />
            </button>
            <button type="button" id="nav-search" className="pulse-tool" aria-label="Поиск" data-rail-tip="Поиск"
              onClick={() => setPalette(true)} data-testid="open-palette">
              <DecorativeIcon icon={Search} />
            </button>
          </div>
          <div className="pulse-dock">
            <ul data-testid="nav-list">
              {tabs.map(item => (
                <li key={item.id}>
                  <button type="button" className="pulse-tab" data-section={item.id} aria-label={item.title}
                    data-rail-tip={item.title} aria-current={section === item.id ? "page" : undefined}
                    onClick={() => visit(item.id)}>
                    <SectionIcon id={item.id} />
                    <span className="rail-label">{item.title}</span>
                    <span className="rail-mark" aria-hidden="true" />
                  </button>
                </li>
              ))}
              <li>
                <RailMenu label="Ещё" className="pulse-tab" testId="nav-more"
                  current={more.find(item => item.id === section)?.title}
                  icon={<><DecorativeIcon icon={Ellipsis} /><span className="rail-label">Ещё</span>
                    <span className="rail-mark" aria-hidden="true" /></>}
                  choices={choices} />
              </li>
            </ul>
          </div>
          <div className="pulse-tools">
            <HideAmountsSwitch />
            <ThemeSwitch />
            <button type="button" className="pulse-tool" data-section="settings" aria-label="Настройки"
              data-rail-tip="Настройки" aria-current={section === "settings" ? "page" : undefined}
              onClick={() => visit("settings")}>
              <SectionIcon id="settings" />
            </button>
          </div>
          <RailTooltip rail={rail} />
        </nav>
      </header>
      {dialog === "guidance" && <GuidancePanel onClose={() => setDialog(null)} />}
      {dialog === "tabs" && <TabSettings iconsOnly={iconsOnly} onSave={value => {
        setIconsOnly(value);
        try { localStorage.setItem("kazna.railCompact", value ? "1" : "0"); } catch { /* До выхода. */ }
      }} onClose={() => setDialog(null)} />}
      {dialog === "views" && (
        <Modal title="Мои виды" onClose={() => setDialog(null)}>
          <div data-testid="nav-views" className="pulse-views" onKeyDown={moveButtonFocus}>
            {views.map((view, index) => (
              <button key={view.id} type="button" className="btn" autoFocus={index === 0}
                onClick={() => { setDialog(null); openView(view); }}>
                <DecorativeIcon icon={view.kind === "report" ? ChartColumn : ListFilter} />
                {view.name}
              </button>
            ))}
          </div>
        </Modal>
      )}
    </>
  );
}
