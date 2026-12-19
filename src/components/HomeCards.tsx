import { ArrowDown, ArrowUp, Columns2, GripVertical, MoveHorizontal, Plus } from "lucide-react";
import { Fragment, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import {
  HOME_BLOCKS, moveBlock, pulseRows, resetLayout, restorePulseWidth, setCardWidth,
  toggleBlock, toggleHalf, withOverspendSlot, type HomeBlock, type HomeLayout,
} from "../lib/homeLayout";
import { homeBlock } from "../lib/directDrag";
import { useHorizontalDrag } from "../lib/useHorizontalDrag";
import { useModules } from "../lib/modules";
import { useSettings } from "../lib/queries";
import { useUi } from "../lib/store";
import { CrashGuard } from "./Crash";
import { Hint } from "./Hint";
import { Modal } from "./Modal";
import "./homeResize.css";

export function HomeCardsCard() {
  const settings = useSettings().data;
  const openEditor = useUi(s => s.openHomeEditor);
  return (
    <div className="card" data-testid="home-cards">
      <h2>Карточки Главной <Hint of="homeCards" /></h2>
      <p className="hint">Настройте порядок и ширину карточек или примерьте «Пульс 2.0» в предпросмотре.</p>
      <button type="button" className="btn" onClick={openEditor} disabled={!settings}>Настроить Главную</button>
    </div>
  );
}

type EditCards = {
  busy: boolean;
  update: (next: HomeLayout, announcement: string) => void;
};

export type HomeVariant = "mine" | "pulse" | "overview";
const variantLabels: Record<HomeVariant, string> = { mine: "Моя раскладка", pulse: "Пульс 2.0", overview: "Обзор" };

export function HomeLayoutTools({ layout, edit, saveButton, variant, preview, sameLayout, onSelect, onPreview }: {
  layout: HomeLayout;
  edit: EditCards;
  saveButton: RefObject<HTMLButtonElement | null>;
  variant: HomeVariant;
  preview: boolean;
  sameLayout: boolean;
  onSelect: (variant: HomeVariant) => void;
  onPreview: (show: boolean) => void;
}) {
  const [catalog, setCatalog] = useState(false);
  const catalogWasOpen = useRef(false);
  const selectedVariant = useRef<HTMLButtonElement>(null);
  const modules = useModules();
  const enabled = layout.order.filter(modules.blockOn);
  const available = enabled.filter(block => layout.hidden.includes(block));
  useLayoutEffect(() => {
    // Кнопка открытия каталога отключается после добавления последней карточки.
    if (catalogWasOpen.current && !catalog && available.length === 0) saveButton.current?.focus();
    catalogWasOpen.current = catalog;
  }, [catalog, available.length, saveButton]);
  useLayoutEffect(() => {
    if (preview) selectedVariant.current?.focus({ preventScroll: true });
  }, [preview]);
  return (
    <div className="home-layout-tools" data-testid="home-editor">
      <div>
        <h2>{preview ? "Предпросмотр Главной" : variant === "mine" ? "Раскладка Главной" : variantLabels[variant]}</h2>
        <p className="hint">{preview
          ? sameLayout ? "Обе раскладки совпадают." : "«Сохранить» применит выбранный вариант к этому бюджету."
          : "Перетащите карточку на нужное место. Потяните за ↔ под ней влево для половины строки или вправо для всей строки. Можно использовать клавиши со стрелками."}</p>
      </div>
      <div className="home-layout-actions">
        {preview && (
          <div className="tabs small motion-segments" role="group" aria-label="Сравнить раскладки">
            {(["mine", "pulse", "overview"] as const).map(option => (
              <button key={option} type="button" className={variant === option ? "tab active" : "tab"}
                ref={variant === option ? selectedVariant : undefined}
                aria-pressed={variant === option} disabled={edit.busy}
                data-testid={`home-preview-${option}`} onClick={() => onSelect(option)}>
                {variantLabels[option]}
              </button>
            ))}
          </div>
        )}
        <button type="button" className="btn" data-testid={preview ? "home-preview-edit" : "home-preview-open"}
          disabled={edit.busy} onClick={() => onPreview(!preview)}>
          <Columns2 size={16} aria-hidden="true" /> {preview ? "К редактированию" : layout.composition === "pulse" ? "Сравнить раскладки" : "Примерить «Пульс 2.0»"}
        </button>
        {!preview && (
          <>
            <button type="button" className="btn" data-testid="home-catalog-open" disabled={edit.busy || !available.length}
              aria-haspopup="dialog" onClick={() => setCatalog(true)}>
              <Plus size={16} aria-hidden="true" /> Добавить карточку
            </button>
            <button type="button" className="link" data-testid="home-cards-default" disabled={edit.busy}
              onClick={() => edit.update(resetLayout(layout, enabled), "Восстановлено стандартное расположение. Сохраните его или отмените изменения.")}>
              Вернуть по умолчанию
            </button>
          </>
        )}
      </div>
      {catalog && (
        <Modal title="Добавить карточку" onClose={() => setCatalog(false)}>
          <ul className="home-catalog">
            {available.map(block => (
              <li key={block}>
                <button type="button" className="home-catalog-item" data-add-block={block} onClick={() => {
                  edit.update(toggleBlock(layout, block), `Добавлена карточка «${HOME_BLOCKS[block]}».`);
                  setCatalog(false);
                }}>
                  {HOME_BLOCKS[block]} <Plus size={16} aria-hidden="true" />
                </button>
              </li>
            ))}
          </ul>
          {available.length > 1 && (
            <button type="button" className="btn" data-testid="home-cards-all" onClick={() => {
              edit.update({ ...layout, hidden: layout.hidden.filter(block => !modules.blockOn(block)) }, "Добавлены все доступные карточки.");
              setCatalog(false);
            }}>Показать все</button>
          )}
        </Modal>
      )}
    </div>
  );
}

const widthLabels = { auto: "по макету", half: "половина строки", full: "вся строка" };

function WidthHandle({ title, width, disabled, resize, move }: {
  title: string; width: keyof typeof widthLabels; disabled: boolean;
  resize: (half: boolean) => void; move: (delta: number) => void;
}) {
  const drag = useHorizontalDrag();
  const [half, setHalf] = useState<boolean | null>(null);
  const shown = widthLabels[half === null ? width : half ? "half" : "full"];
  return (
    <button type="button" className="home-resize" data-testid="home-resize" disabled={disabled}
      data-sizing={half === null ? undefined : half ? "half" : "full"}
      aria-label={`Ширина карточки «${title}» — ${shown}. Влево и вправо меняют ширину, вверх и вниз меняют порядок.`}
      title="Влево — половина строки, вправо — вся строка. Ширина применяется в широком окне."
      onPointerDown={e => {
        const start = e.clientX;
        drag(e, x => x < start, setHalf, resize);
      }}
      onClick={() => resize(width !== "half")}
      onKeyDown={e => {
        if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
        if (e.key === "ArrowLeft" || e.key === "ArrowRight") resize(e.key === "ArrowLeft");
        else if (e.key === "ArrowUp" || e.key === "ArrowDown") move(e.key === "ArrowUp" ? -1 : 1);
        else return;
        e.preventDefault();
      }}>
      <MoveHorizontal size={17} aria-hidden="true" /> {shown}
    </button>
  );
}

export function HomeCardGrid({ layout, childrenByBlock, overspendRef, edit, preview, toolbar }: {
  layout: HomeLayout;
  childrenByBlock: Record<HomeBlock, ReactNode>;
  overspendRef: (slot: HTMLDivElement | null) => void;
  edit: EditCards | null;
  preview?: HomeVariant;
  toolbar?: ReactNode;
}) {
  const modules = useModules();
  const visible = layout.order.filter(b => modules.blockOn(b) && !layout.hidden.includes(b));
  const isHalf = (block: HomeBlock) => !!layout.half?.includes(block);
  const grouped = layout.groupedMain && visible.includes("accounts") && visible.includes("recent");
  const grid = withOverspendSlot(visible, layout.composition);
  const { pair, trio, fitted } = pulseRows(layout, grid);
  const width = (block: HomeBlock): keyof typeof widthLabels => fitted(block) ? "auto" : isHalf(block) ? "half" : "full";

  // После распаковки прежней пары карточек React заменяет их родительский узел.
  // Вернём фокус действию, с которого пользователь изменил раскладку.
  function keepFocus(block: HomeBlock | undefined, control: string) {
    const previous = document.activeElement;
    requestAnimationFrame(() => {
      const active = document.activeElement;
      if (active !== document.body && active !== previous) return;
      if (active === previous && previous instanceof HTMLButtonElement && previous.isConnected && !previous.disabled) {
        previous.scrollIntoView({ block: "nearest", inline: "nearest" });
        return;
      }
      const row = document.querySelector<HTMLElement>(`.home-grid [data-block="${block}"]`);
      const target = row?.querySelector<HTMLButtonElement>(`${control}:not(:disabled)`) ??
        row?.querySelector<HTMLButtonElement>(".home-block-actions button:not(:disabled)") ??
        document.querySelector<HTMLButtonElement>('[data-testid="home-catalog-open"]');
      target?.focus();
    });
  }

  function move(block: HomeBlock, next: HomeLayout) {
    const position = next.order.filter(b => visible.includes(b)).indexOf(block) + 1;
    edit?.update(next, `«${HOME_BLOCKS[block]}» — позиция ${position} из ${visible.length}.`);
  }

  function dropAt(block: HomeBlock, index: number) {
    keepFocus(block, ".home-block-actions .icon-btn");
    move(block, moveBlock(layout, block, index - visible.indexOf(block), visible));
  }

  function renderBlock(block: HomeBlock, child = false) {
    const title = HOME_BLOCKS[block];
    const body = <CrashGuard card={title}>{childrenByBlock[block]}</CrashGuard>;
    const className = [child ? "home-group-child" : "home-block", !child && isHalf(block) && "half", edit && "home-card-editing"].filter(Boolean).join(" ");
    if (!edit) return <div key={block} className={className} data-block={block}>{body}</div>;

    const index = visible.indexOf(block);
    return (
      <div key={block} className={className} data-block={block} data-testid="home-block" tabIndex={-1}
        {...(!edit.busy ? homeBlock.source(block) : {})}
        {...homeBlock.target(
          src => !edit.busy && visible.includes(src) && src !== block,
          src => dropAt(src, index)
        )}>
        <div className="home-block-bar">
          <span className="home-block-title"><GripVertical className="grip" size={16} aria-hidden="true" />{title}
            {fitted(block) && <small className="muted"> · по макету</small>}
          </span>
          <div className="home-block-actions">
            <button type="button" className="icon-btn" aria-label={`Выше: ${title}`} title="Выше" disabled={edit.busy || index === 0}
              onClick={() => { keepFocus(block, '[title="Выше"]'); move(block, moveBlock(layout, block, -1, visible)); }}><ArrowUp size={15} aria-hidden="true" /></button>
            <button type="button" className="icon-btn" aria-label={`Ниже: ${title}`} title="Ниже" disabled={edit.busy || index === visible.length - 1}
              onClick={() => { keepFocus(block, '[title="Ниже"]'); move(block, moveBlock(layout, block, 1, visible)); }}><ArrowDown size={15} aria-hidden="true" /></button>
            <button type="button" className="link" data-testid="home-half" disabled={edit.busy}
              title="Изменить ширину карточки в широком окне"
              onClick={() => {
                keepFocus(block, '[data-testid="home-half"]');
                edit.update(toggleHalf(layout, block), `«${title}» — ${isHalf(block) ? "вся строка" : "половина строки"}.`);
              }}>
              {isHalf(block) ? "Во всю ширину" : "Половина"}
            </button>
            {layout.manualWidths?.includes(block) && <button type="button" className="link" data-testid="home-auto"
              disabled={edit.busy} title="Вернуть карточке ширину по макету" onClick={() => {
                keepFocus(block, '[data-testid="home-half"]');
                edit.update(restorePulseWidth(layout, block), `«${title}» — ширина по макету.`);
              }}>По макету</button>}
            <button type="button" className="link" data-testid="home-hide" disabled={edit.busy} onClick={() => {
              keepFocus(visible[index + 1] ?? visible[index - 1], '[data-testid="home-hide"]');
              edit.update(toggleBlock(layout, block), `Карточка «${title}» скрыта. Вернуть её можно через «Добавить карточку».`);
            }}>Скрыть</button>
          </div>
        </div>
        <div className="home-block-body" inert>{body}</div>
        <WidthHandle title={title} width={width(block)} disabled={edit.busy}
          move={delta => {
            keepFocus(block, ".home-resize");
            move(block, moveBlock(layout, block, delta, visible));
          }}
          resize={half => {
            keepFocus(block, ".home-resize");
            edit.update(setCardWidth(layout, block, half), `«${title}» — ${half ? "половина строки" : "вся строка"}.`);
          }} />
      </div>
    );
  }

  return (
    <>
      {preview && (
        <p className="sr-only" role="status" aria-atomic="true">
          {variantLabels[preview]}. {visible.length ? visible.map(block => `${HOME_BLOCKS[block]} (${widthLabels[width(block)]})`).join(". ") : "Все карточки скрыты."}
        </p>
      )}
      <div className="home-grid" inert={preview ? true : undefined} data-preview={preview}
        data-pulse-pair={pair || undefined} data-pulse-trio={trio || undefined}>
        {!(pair && trio) && toolbar}
        {grid.map((block, index) => {
          if (block === "overspend") return <div key={block} className="home-overspend-slot" ref={overspendRef} inert={edit ? true : undefined} />;
          if (grouped && block === "recent") return null;
          if (grouped && block === "accounts") return (
            <div key="main" className={isHalf(block) ? "home-block half" : "home-block"} data-block="main">
              <div className="columns home">{renderBlock("accounts", true)}{renderBlock("recent", true)}</div>
            </div>
          );
          if (toolbar && pair && trio && index === 4) return <Fragment key={block}>{renderBlock(block)}{toolbar}</Fragment>;
          return renderBlock(block);
        })}
        {edit && visible.length > 1 && (
          <div className="home-drop-end" aria-hidden="true"
            {...homeBlock.target(block => !edit.busy && visible.includes(block) && visible.at(-1) !== block,
              block => dropAt(block, visible.length - 1))}>
            Переместить в конец
          </div>
        )}
      </div>
    </>
  );
}
