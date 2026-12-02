import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { CategorySelect, Field } from "../components/Fields";
import { ErrorText, Modal } from "../components/Modal";
import { api, type Category, type CategoryKind, type CategoryRename } from "../lib/api";
import { useCategories } from "../lib/queries";
import { useUi } from "../lib/store";
import { useAction } from "../lib/useAction";
import { ScreenTitle } from "../components/SectionIcon";
import "./secondaryScreens.css";
import { CategoryRules, RulesCard } from "../components/Rules";
import { TagsCard } from "../components/Tags";
import { CategoryBadge, useCategoryMap } from "../components/CategoryMark";
import { isColor, lookOf, resolveCategoryLook, type CategoryColor } from "../lib/categoryLook";
import { LookPicker } from "../components/LookPicker";
import { categoryGroup } from "../lib/directDrag";
import { useMoveNotice } from "../components/MoveNotice";
import { SpendingRuleDialog } from "../components/SpendingRuleDialog";

type Edit = { mode: "new"; kind: CategoryKind; parentId: string | null } | { mode: "edit"; category: Category };

export function Categories() {
  const [showArchived, setShowArchived] = useState(false);
  const all = useCategories(true).data ?? [];
  const [edit, setEdit] = useState<Edit | null>(null);
  const [deleting, setDeleting] = useState<Category | null>(null);
  const [merging, setMerging] = useState<Category | null>(null);
  const [spendingRule, setSpendingRule] = useState<Category | null>(null);
  // Р23: подкатегорию можно перетащить под другую верхнюю категорию того же типа.
  const moveUnder = useAction((c: Category, parentId: string) => api.updateCategory(c.id, c.name, parentId, { icon: c.icon ?? null, color: c.color ?? null }), undefined, { singleSubmit: true });
  const notice = useMoveNotice();
  const archive = useAction(api.archiveCategory);
  const showTransactions = useUi((s) => s.showTransactions);
  const visible = all.filter((c) => showArchived || !c.archived);
  const byId = useCategoryMap();

  const column = (kind: CategoryKind, title: string) => (
    <div className="card" data-testid={`categories-${kind}`}>
      <div className="screen-head">
        <h2>{title}</h2>
        <button className="btn small" onClick={() => setEdit({ mode: "new", kind, parentId: null })}>
          + Категория
        </button>
      </div>
      <ul className="tree">
        {visible
          .filter((c) => c.kind === kind)
          .map((c) => (
            <li
              key={c.id}
              className={(c.parentId ? "child" : "parent") + (c.archived ? " archived" : "")}
              data-testid="category-item"
              data-name={c.name}
              tabIndex={-1}
              {...(c.parentId && !c.archived && !moveUnder.busy ? categoryGroup.source(c.id) : {})}
              {...(!c.parentId && !c.archived ? categoryGroup.target((id) => {
                const source = byId.get(id);
                return !moveUnder.busy && !!source?.parentId && !source.archived && source.kind === c.kind && source.parentId !== c.id;
              }, (id) => {
                const source = byId.get(id)!;
                return notice.confirm(moveUnder.runAsync(source, c.id), `«${source.name}» теперь в категории «${c.name}».`);
              }) : {})}
            >
              <span className="name">
                <CategoryBadge name={c.name} look={lookOf(c.id, byId)} />
                {c.spendingExcludedEffective && <span className="tag-chip">Вне расходов</span>}
              </span>
              {c.transactionCount > 0 && (
                <button className="link count" onClick={() => showTransactions({ categoryId: c.id })} title="Операции категории">
                  {c.transactionCount}
                </button>
              )}
              <span className="row-actions">
                {!c.parentId && !c.archived && (
                  <button className="link" onClick={() => setEdit({ mode: "new", kind, parentId: c.id })}>
                    + подкатегория
                  </button>
                )}
                <button className="link" onClick={() => setEdit({ mode: "edit", category: c })}>
                  Изменить
                </button>
                {c.kind === "expense" && <button type="button" className="link" onClick={() => setSpendingRule(c)}>
                  Учёт расходов
                </button>}
                <button className="link" onClick={() => archive.run(c.id, !c.archived)}>
                  {c.archived ? "Вернуть" : "В архив"}
                </button>
                <button className="link" onClick={() => setMerging(c)} title="Перенести всё в другую категорию и убрать эту">
                  Объединить
                </button>
                <button className="link danger" onClick={() => setDeleting(c)}>
                  Удалить
                </button>
              </span>
            </li>
          ))}
      </ul>
    </div>
  );

  return (
    <section className="screen secondary-screen">
      <div className="screen-head">
        <ScreenTitle id="categories" />
        <label className="check category-archive-filter">
          <input type="checkbox" checked={showArchived} onChange={(e) => setShowArchived(e.target.checked)} />
          Показать архивные
        </label>
      </div>
      <ErrorText error={archive.error ?? moveUnder.error} />
      {notice.status}
      <RenameOffer />
      <div className="columns">
        {column("expense", "Расходы")}
        {column("income", "Доходы")}
      </div>
      <p className="hint">Подкатегорию можно перетащить под другую категорию. «Объединить» переносит всё в другую категорию.</p>
      <TagsCard />
      <RulesCard />
      {edit && <CategoryForm edit={edit} all={all} onClose={() => setEdit(null)} />}
      {deleting && <DeleteForm category={deleting} all={all} onClose={() => setDeleting(null)} />}
      {merging && <MergeForm category={merging} all={all} onClose={() => setMerging(null)} />}
      {spendingRule && <SpendingRuleDialog target={{ category: spendingRule }} categories={byId} onClose={() => setSpendingRule(null)} />}
    </section>
  );
}

function CategoryForm({ edit, all, onClose }: { edit: Edit; all: Category[]; onClose: () => void }) {
  const current = edit.mode === "edit" ? edit.category : null;
  const kind = current?.kind ?? (edit.mode === "new" ? edit.kind : "expense");
  const [name, setName] = useState(current?.name ?? "");
  const [parentId, setParentId] = useState(current?.parentId ?? (edit.mode === "new" ? edit.parentId : null) ?? "");
  const [icon, setIcon] = useState<string | null>(current?.icon ?? null);
  const [color, setColor] = useState<CategoryColor | null>(isColor(current?.color) ? (current!.color as CategoryColor) : null);
  const look = { icon, color };
  const byId = useCategoryMap();
  const preview = resolveCategoryLook({ name, kind, parentId: parentId || null, ...look }, byId);
  const save = useAction(
    () => (current ? api.updateCategory(current.id, name, parentId || null, look) : api.createCategory({ name, kind, parentId: parentId || null }, look)),
    onClose,
    { singleSubmit: true },
  );
  const parents = all.filter((c) => c.kind === kind && !c.parentId && !c.archived && c.id !== current?.id);
  return (
    <Modal title={current ? "Категория" : "Новая категория"} onClose={onClose}>
      <form className="form" onSubmit={(e) => (e.preventDefault(), save.run())}>
        <Field label="Название">{(id) => <input id={id} name="name" value={name} onChange={(e) => setName(e.target.value)} autoFocus />}</Field>
        <Field label="Входит в категорию">
          {(id) => (
            <select id={id} name="parent" value={parentId} onChange={(e) => setParentId(e.target.value)}>
              <option value="">— верхний уровень —</option>
              {parents.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <div className="category-look-preview" data-testid="category-look-preview">
          <span className="muted small">Предпросмотр</span>
          <CategoryBadge name={name.trim() || "Категория"} look={preview} />
        </div>
        <LookPicker category icon={icon} color={color} onIcon={setIcon} onColor={setColor} />
        {current && <CategoryRules categoryId={current.id} />}
        <ErrorText error={save.error} />
        <div className="actions">
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Отмена
          </button>
          <button type="submit" className="btn primary" aria-busy={save.busy} data-done={save.done || undefined} disabled={save.busy}>
            Сохранить
          </button>
        </div>
      </form>
    </Modal>
  );
}

function DeleteForm({ category, all, onClose }: { category: Category; all: Category[]; onClose: () => void }) {
  const children = all.filter((c) => c.parentId === category.id);
  const used = category.transactionCount + children.reduce((s, c) => s + c.transactionCount, 0);
  const [target, setTarget] = useState("");
  const remove = useAction(() => api.deleteCategory(category.id, target || null), onClose);
  return (
    <Modal title={`Удалить «${category.name}»`} onClose={onClose}>
      <form className="form" onSubmit={(e) => (e.preventDefault(), remove.run())}>
        {children.length > 0 && <p>Вместе с категорией удалятся подкатегории: {children.map((c) => c.name).join(", ")}.</p>}
        {used > 0 ? (
          <Field label={`Перенести операции (${used}) в категорию`}>
            {(id) => (
              <CategorySelect
                id={id}
                name="moveTo"
                categories={all.filter((c) => !c.archived)}
                kind={category.kind}
                value={target}
                onChange={setTarget}
                exclude={(c) => c.id === category.id || c.parentId === category.id}
              />
            )}
          </Field>
        ) : (
          <p className="muted">Операций в категории нет.</p>
        )}
        <ErrorText error={remove.error} />
        <div className="actions">
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Отмена
          </button>
          <button type="submit" className="btn danger" aria-busy={remove.busy} data-done={remove.done || undefined} disabled={remove.busy || (used > 0 && !target)}>
            Удалить
          </button>
        </div>
      </form>
    </Modal>
  );
}

/** Предложение для баз до 0.28: переименовать категории набора по умолчанию в новые
 *  «деловые короткие» названия. Показывается, только пока есть что переименовать. */
function RenameOffer() {
  const preview = useQuery({ queryKey: ["categories", "rename-preview"], queryFn: api.categoryRenamePreview });
  const [open, setOpen] = useState(false);
  const items = preview.data ?? [];
  if (items.length === 0) return null;
  return (
    <div className="card banner" data-testid="rename-offer">
      <span>
        Есть новые, более формальные названия для {items.length} категорий: например, «{items[0].from}» → «{items[0].to}».{" "}
        <span className="muted">Операции, лимиты и правила останутся на месте.</span>
      </span>
      <button className="btn" onClick={() => setOpen(true)} data-testid="rename-open">
        Переименовать по новому списку
      </button>
      {open && <RenameDialog items={items} onClose={() => setOpen(false)} />}
    </div>
  );
}

function RenameDialog({ items, onClose }: { items: CategoryRename[]; onClose: () => void }) {
  const [picked, setPicked] = useState<Set<string>>(() => new Set(items.map((i) => i.id)));
  const apply = useAction(() => api.categoryRenameApply([...picked]), onClose, { singleSubmit: true });
  const toggle = (id: string) =>
    setPicked((p) => {
      const n = new Set(p);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  return (
    <Modal title="Новые названия категорий" onClose={onClose}>
      <p className="muted">Отметьте, что переименовать. Категории, которые вы называли по-своему, сюда не попали. Отменить можно Ctrl+Z.</p>
      <ul className="rename-list" data-testid="rename-list">
        {items.map((i) => (
          <li key={i.id}>
            <label className="check">
              <input type="checkbox" checked={picked.has(i.id)} onChange={() => toggle(i.id)} />
              <span className="muted">{i.parent ? `${i.parent} → ` : ""}</span>
              {i.from} <span className="muted">→</span> <strong>{i.to}</strong>
              <span className="muted small">{i.kind === "income" ? " · доход" : ""}</span>
            </label>
          </li>
        ))}
      </ul>
      <ErrorText error={apply.error} />
      <div className="actions">
        <button type="button" className="btn" onClick={onClose}>
          Отмена
        </button>
        <button type="button" className="btn primary" onClick={() => apply.run()} disabled={apply.busy || picked.size === 0} aria-busy={apply.busy} data-testid="rename-apply">
          Переименовать ({picked.size})
        </button>
      </div>
    </Modal>
  );
}

/** Р23: объединить категорию с другой — операции, лимиты, правила, шаблоны и напоминания переходят туда. */
function MergeForm({ category, all, onClose }: { category: Category; all: Category[]; onClose: () => void }) {
  const [target, setTarget] = useState("");
  const children = all.filter((c) => c.parentId === category.id);
  const choices = all.filter((c) => c.kind === category.kind && c.id !== category.id && c.parentId !== category.id && !c.archived);
  const into = all.find((c) => c.id === target);
  const merge = useAction(() => api.mergeCategories(category.id, target), onClose);
  return (
    <Modal title={`Объединить «${category.name}»`} onClose={onClose}>
      <form className="form" onSubmit={(e) => (e.preventDefault(), merge.run())}>
        <Field label="С какой категорией">
          {(id) => <CategorySelect id={id} name="mergeInto" categories={choices} value={target} onChange={setTarget} />}
        </Field>
        <p className="hint" data-testid="merge-hint">
          {into
            ? `Операции (${category.transactionCount}), лимиты бюджета, правила, шаблоны и напоминания перейдут в «${into.name}», а «${category.name}» исчезнет.`
            : "Всё, что было в этой категории, перейдёт в выбранную, а эта исчезнет."}
          {children.length > 0 &&
            (into && !into.parentId
              ? ` Подкатегории (${children.map((c) => c.name).join(", ")}) переедут под «${into.name}»; одноимённые сольются.`
              : ` Подкатегории (${children.map((c) => c.name).join(", ")}) тоже сольются.`)}{" "}
          Отменить можно Ctrl+Z.
        </p>
        <ErrorText error={merge.error} />
        <div className="actions">
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Отмена
          </button>
          <button type="submit" className="btn primary" disabled={!target || merge.busy} aria-busy={merge.busy}>
            Объединить
          </button>
        </div>
      </form>
    </Modal>
  );
}
