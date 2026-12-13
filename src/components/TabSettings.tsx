import { useState } from "react";
import { useModules } from "../lib/modules";
import { DEFAULT_NAV, replaceTab, saveNav, splitNavigation, useNavPrefs } from "../lib/navLayout";
import { type SectionId } from "../lib/sections";
import { Modal } from "./Modal";
import { SectionIcon } from "./SectionIcon";

export function TabSettings({ iconsOnly, onSave, onClose }: {
  iconsOnly: boolean; onSave: (value: boolean) => void; onClose: () => void;
}) {
  const [compact, setCompact] = useState(iconsOnly);
  const { nav } = useNavPrefs();
  const { sectionOn } = useModules();
  const [draft, setDraft] = useState(nav.tabs);
  const { sections, tabs } = splitNavigation({ ...nav, tabs: draft }, sectionOn);

  return (
    <Modal title="Вкладки верхней панели" onClose={onClose}>
      <p className="muted">Остальные разделы будут в меню «Ещё». Сочетания Ctrl+1…9 останутся прежними.</p>
      <div className="pulse-tab-list">
        {tabs.map((item, index) => (
          <label key={item.slot}>
            <SectionIcon id={item.id} />
            <span>Вкладка {index + 1}</span>
            <select name={`nav-tab-${index + 1}`} value={item.id}
              onChange={event => setDraft(replaceTab(draft, tabs, index, event.target.value as SectionId))}>
              {sections.map(option => <option key={option.id} value={option.id}>{option.title}</option>)}
            </select>
          </label>
        ))}
      </div>
      <p className="hint">Если раздел уже закреплён, вкладки поменяются местами.</p>
      <label className="check">
        <input type="checkbox" name="navIconsOnly" checked={compact} onChange={event => setCompact(event.target.checked)} />
        Только значки на панели
      </label>
      <div className="actions">
        <button type="button" className="link" onClick={() => { setDraft(DEFAULT_NAV.tabs); setCompact(false); }}>По умолчанию</button>
        <button type="button" className="btn" onClick={onClose}>Отмена</button>
        <button type="button" className="btn primary" data-testid="save-tabs"
          onClick={() => { saveNav({ ...nav, tabs: draft }); onSave(compact); onClose(); }}>Сохранить</button>
      </div>
    </Modal>
  );
}
