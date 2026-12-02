import { useMemo, type CSSProperties, type ReactNode } from "react";
import type { Account, Category } from "../lib/api";
import { ACCOUNT_ICONS, CATEGORY_ICONS, colorVar, isCategoryIcon, isColor, lookOf, type Look } from "../lib/categoryLook";
import { useCategories } from "../lib/queries";
import "./categoryBadge.css";

/** Карта категорий по id для значков (общий кэш запроса категорий). */
export function useCategoryMap(): Map<string, Category> {
  const all = useCategories(true).data;
  return useMemo(() => new Map((all ?? []).map((c) => [c.id, c])), [all]);
}

function categoryStyle(look: Look): CSSProperties {
  return { "--category-color": look.color ? colorVar(look.color) : "var(--muted)" } as CSSProperties;
}

export function LookMark({ look, size = look.category ? 20 : 18 }: { look: Look; size?: number }) {
  const Icon = isCategoryIcon(look.icon) ? CATEGORY_ICONS[look.icon].icon : null;
  if (look.category) {
    if (!Icon) return null;
    return (
      <span className="cat-mark category-glyph" data-testid="cat-mark" data-icon={look.icon} data-color={look.color}
        aria-hidden="true" style={{ ...categoryStyle(look), width: size, height: size }}>
        <Icon size={Math.round(size * 0.61)} strokeWidth={2.25} />
      </span>
    );
  }
  if (!Icon && !look.color) return null;
  const color = look.color ? colorVar(look.color) : "var(--muted)";
  return (
    <span className="cat-mark" style={{ width: size, height: size, color, background: `color-mix(in srgb, ${color} 16%, transparent)` }} data-testid="cat-mark" aria-hidden="true">
      {Icon ? <Icon size={Math.round(size * 0.62)} strokeWidth={2} /> : <span className="cat-dot" style={{ background: color }} />}
    </span>
  );
}

/** Встраивается в ссылку, кнопку или обычную строку; формат и приватность суммы задаёт вызывающий экран. */
export function CategoryBadge({ look, name, amount }: { look: Look; name: string; amount?: ReactNode }) {
  return (
    <span className="category-badge" data-testid="category-badge" data-color={look.color} style={categoryStyle(look)}>
      <LookMark look={look} size={22} />
      <span className="category-badge-name">{name}</span>
      {amount != null && <span className="category-badge-amount">{amount}</span>}
    </span>
  );
}

export function CategoryMark({ id, size }: { id: string | null | undefined; size?: number }) {
  const map = useCategoryMap();
  return <LookMark look={lookOf(id, map)} size={size} />;
}

export function accountLook(a: Pick<Account, "icon" | "color">): Look {
  return { icon: a.icon && Object.hasOwn(ACCOUNT_ICONS, a.icon) ? a.icon : null, color: isColor(a.color) ? a.color : null };
}
