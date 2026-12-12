import { Clock3, Search, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { findSettings, listenHistory, recentSettings, SETTINGS } from "../lib/settingsDirectory";
import { useUi } from "../lib/store";

export function SettingsFinder() {
  const [query, setQuery] = useState("");
  const [recent, setRecent] = useState(recentSettings);
  const [open, setOpen] = useState(false);
  const [selected, setSelected] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const searching = !!query.trim();
  const items = searching ? findSettings(query) : recent.flatMap(k => SETTINGS.filter(s => s.key === k));
  const active = Math.min(selected, Math.max(items.length - 1, 0));
  const visible = open && (searching || items.length > 0);
  const choose = (item: typeof SETTINGS[number]) => {
    setOpen(false);
    setQuery("");
    setSelected(0);
    useUi.getState().openSettings({ section: item.section, field: item.field, dialog: item.dialog });
  };
  useEffect(() => listenHistory(() => setRecent(recentSettings())), []);
  useEffect(() => {
    if (!open) return;
    const dismiss = (e: PointerEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [open]);
  useEffect(() => {
    if (visible) document.getElementById("setting-hit-" + active)?.scrollIntoView({ block: "nearest" });
  }, [visible, active, query]);

  return <div ref={root} className="settings-finder" onBlur={e => {
    if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false);
  }} onKeyDown={e => {
    if (e.key === "Escape" && (open || query)) {
      e.stopPropagation();
      setQuery(""); setSelected(0); setOpen(false);
    }
  }}>
    <Search size={16} aria-hidden />
    <input role="combobox" aria-label="Поиск по настройкам" aria-autocomplete="list" autoComplete="off"
      placeholder="Найти настройку" data-testid="settings-search" value={query} ref={input}
      aria-expanded={visible} aria-controls={visible ? "settings-hits" : undefined}
      aria-activedescendant={visible && items.length ? "setting-hit-" + active : undefined}
      onFocus={() => setOpen(true)} onClick={() => setOpen(true)}
      onChange={e => { setSelected(0); setQuery(e.target.value); setOpen(true); }}
      onKeyDown={e => {
        if (e.nativeEvent.isComposing || !items.length) return;
        if (e.key === "Enter" && visible) { e.preventDefault(); choose(items[active]); }
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          setOpen(true);
          setSelected(visible ? (active + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length : 0);
        }
      }} />
    {query ? <button className="icon-btn" type="button" aria-label="Очистить поиск настроек"
      onClick={() => { setQuery(""); setSelected(0); input.current?.focus(); }}><X size={15} aria-hidden /></button>
      : recent.length > 0 && <button className="icon-btn" type="button" aria-label="Недавно изменённые настройки"
        title="Недавно изменённые настройки" onClick={() => { input.current?.focus(); setOpen(true); }}>
        <Clock3 size={16} aria-hidden />
      </button>}
    {visible && <div className="settings-finder-menu">
      <div className="muted" role="status">{!searching ? "Недавно изменённые" : !items.length
        ? "Совпадений нет. Попробуйте «цвет» или «копии»." : "Найдено · " + items.length}</div>
      <div id="settings-hits" role="listbox" aria-label="Подходящие настройки">
        {items.map((item, index) => <button key={item.key} id={"setting-hit-" + index}
          type="button" role="option" aria-selected={index === active} tabIndex={-1}
          onMouseDown={e => e.preventDefault()} onClick={() => choose(item)}>{item.title}</button>)}
      </div>
    </div>}
  </div>;
}
