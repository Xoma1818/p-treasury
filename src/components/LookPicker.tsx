import { useState } from "react";
import { ACCOUNT_ICONS, CATEGORY_COLORS, CATEGORY_NO_ICON, COLOR_LABEL, categoryIconsMatching, colorVar, isCategoryIcon, type CategoryColor } from "../lib/categoryLook";

/** У категории есть автоматическое оформление, у счёта оба поля необязательны. */
export function LookPicker({
  icon,
  color,
  onIcon,
  onColor,
  category = false,
}: {
  icon: string | null;
  color: CategoryColor | null;
  onIcon: (v: string | null) => void;
  onColor: (v: CategoryColor | null) => void;
  category?: boolean;
}) {
  const [search, setSearch] = useState("");
  const icons = category ? categoryIconsMatching(search) : Object.entries(ACCOUNT_ICONS);
  const automatic = !isCategoryIcon(icon) && icon !== CATEGORY_NO_ICON;
  return (
    <>
      <div className="field" role="group" aria-label="Значок">
        <span className="label">Значок</span>
        {category && <input type="search" aria-label="Найти значок" placeholder="Найти значок" value={search}
          onChange={(event) => setSearch(event.target.value)} onKeyDown={(event) => {
            if (event.key === "Enter") event.preventDefault();
          }} />}
        <div className="look-pick" data-testid="icon-pick">
          {category ? <>
            <button type="button" className="look-mode" data-icon="auto" aria-pressed={automatic} title="Подобрать значок автоматически" onClick={() => onIcon(null)}>Авто</button>
            <button type="button" className="look-mode" data-icon="none" aria-pressed={icon === CATEGORY_NO_ICON} onClick={() => onIcon(CATEGORY_NO_ICON)}>Без значка</button>
          </> : <button type="button" aria-pressed={!icon} title="Без значка" onClick={() => onIcon(null)}>—</button>}
          {icons.map(([k, v]) => (
            <button key={k} type="button" aria-pressed={icon === k} title={v.label} aria-label={v.label} data-icon={k} onClick={() => onIcon(k)}>
              <v.icon size={16} strokeWidth={1.9} aria-hidden="true" />
            </button>
          ))}
        </div>
        {category && icons.length === 0 && <span className="hint" role="status">Значки не найдены</span>}
      </div>
      <div className="field" role="group" aria-label="Цвет">
        <span className="label">Цвет</span>
        <div className="look-pick" data-testid="color-pick">
          {category ? <button type="button" className="look-mode" data-color="auto" aria-pressed={!color} title="Подобрать цвет автоматически" onClick={() => onColor(null)}>Авто</button>
            : <button type="button" aria-pressed={!color} title="Без цвета" onClick={() => onColor(null)}>—</button>}
          {CATEGORY_COLORS.map((c) => (
            <button key={c} type="button" className="swatch-btn" aria-pressed={color === c} title={COLOR_LABEL[c]} aria-label={COLOR_LABEL[c]} data-color={c} onClick={() => onColor(c)}>
              <span style={{ background: colorVar(c) }} />
            </button>
          ))}
        </div>
      </div>
    </>
  );
}
