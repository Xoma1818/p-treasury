/** Карточки Главной: порядок и скрытые сохраняются в настройке `home_layout` (JSON). */
export const HOME_BLOCKS = {
  quick: "Быстрый ввод",
  summary: "Сводка месяца",
  tiles: "Баланс и месяц",
  checks: "Проверьте",
  unusual: "Необычно в этом месяце",
  figures: "Свои цифры",
  trend: "Полгода и куда ушли деньги",
  cushion: "Финансовая подушка",
  ahead: "Взгляд вперёд",
  invest: "Инвестиции",
  goals: "Цели накоплений",
  subs: "Регулярные платежи",
  days: "Траты по дням",
  templates: "Шаблоны",
  spend: "Куда тратите",
  accounts: "Счета",
  recent: "Последние операции",
  plans: "Бюджет и платежи по долгам",
  reminders: "Ближайшие напоминания",
  free: "Свободно до зарплаты",
  actions: "Быстрые действия и платежи",
} as const;

export type HomeBlock = keyof typeof HOME_BLOCKS;
export type CardWidth = "third" | "half" | "twoThirds" | "full";
type Thirds = Partial<Record<HomeBlock, 1 | 2>>;

export interface HomeLayout {
  order: HomeBlock[];
  hidden: HomeBlock[];
  /** В макете обзора доходы и расходы входят в карточку баланса. */
  composition?: "overview" | "pulse";
  /** Старая общая строка «Счета и последние операции» сохраняет свои пропорции. */
  groupedMain?: boolean;
  /** Г7: карточки в половину ширины (две в ряд); остальные — во всю строку. */
  half?: HomeBlock[];
  /** Явные доли широкой строки. Старая настройка half остаётся без изменений. */
  thirds?: Thirds;
  /** Явный выбор в редакторе имеет приоритет над пропорциями верхних рядов. */
  manualWidths?: HomeBlock[];
}

const ALL = Object.keys(HOME_BLOCKS) as HomeBlock[];
const PULSE_ONLY: HomeBlock[] = ["free", "actions"];
const CLASSIC = ALL.filter(block => !PULSE_ONLY.includes(block));

/** Основные карточки. Счета и последние операции изначально занимают общую строку. */
export const DEFAULT_SHOWN: HomeBlock[] = ["quick", "tiles", "checks", "plans", "accounts", "recent"];

export const LEGACY_LAYOUT: HomeLayout = { order: CLASSIC, hidden: CLASSIC.filter((b) => !DEFAULT_SHOWN.includes(b)), groupedMain: true };

const OVERVIEW_TOP: HomeBlock[] = ["tiles", "accounts", "recent"];

function keepThirds(source: unknown, blocks: HomeBlock[]): Pick<HomeLayout, "thirds"> {
  if (!source || typeof source !== "object") return {};
  const thirds: Thirds = {};
  for (const id of blocks) {
    const value = (source as Record<string, unknown>)[id];
    if (value === 1 || value === 2) thirds[id] = value;
  }
  return Object.keys(thirds).length ? { thirds } : {};
}

/** Поднимает три основные карточки. Остальные сохраняют относительный порядок,
 * ширину и видимость; слоты временно отключённых модулей остаются на месте. */
export function overviewLayout(layout: HomeLayout, editable = layout.order): HomeLayout {
  const classic = (block: HomeBlock) => !PULSE_ONLY.includes(block);
  const top = OVERVIEW_TOP.filter(block => editable.includes(block));
  const rest = editable.filter(block => !top.includes(block));
  const order = reorderSlots(layout.order, editable, [...top, ...rest]).filter(classic);
  const hidden = layout.hidden.filter(block => classic(block) && !top.includes(block));
  const half = [...top.filter(block => block !== "recent"), ...(layout.half ?? []).filter(block => classic(block) && !top.includes(block))];
  return { composition: "overview", order, hidden, half, ...keepThirds(layout.thirds, order.filter(b => !top.includes(b))) };
}

const PULSE_PAIR: HomeBlock[] = ["free", "accounts"];
const PULSE_TRIO: HomeBlock[] = ["days", "recent", "actions"];
const PULSE_TOP: HomeBlock[] = [...PULSE_PAIR, ...PULSE_TRIO, "tiles"];

function inPulseRow(block: HomeBlock) {
  return PULSE_PAIR.includes(block) || PULSE_TRIO.includes(block);
}

/** После перемещения или изменения ширины карточки сетка этого ряда
 * подчиняется обычным правилам. Второй ряд остаётся независимым. */
export function pulseRows(layout: HomeLayout, grid: (HomeBlock | "overspend")[]) {
  const automatic = (row: HomeBlock[], start: number) => layout.composition === "pulse"
    && row.every((block, index) => grid[start + index] === block && !layout.manualWidths?.includes(block) && !layout.thirds?.[block]);
  const pair = automatic(PULSE_PAIR, 0) && PULSE_PAIR.every(block => layout.half?.includes(block));
  const trio = automatic(PULSE_TRIO, 2) && PULSE_TRIO.every(block => !layout.half?.includes(block));
  const fitted = (block: HomeBlock) => (pair && PULSE_PAIR.includes(block)) || (trio && PULSE_TRIO.includes(block));
  return { pair, trio, fitted };
}

/** У нового макета две самостоятельные карточки. В старой раскладке их нет
 * даже в каталоге, пока владелец не применит новый вариант. */
export function pulseLayout(layout: HomeLayout, editable = layout.order): HomeLayout {
  const additions = PULSE_ONLY.filter(block => !layout.order.includes(block));
  const slots = [...editable, ...additions];
  const top = PULSE_TOP.filter(block => slots.includes(block));
  const order = reorderSlots([...layout.order, ...additions], slots,
    [...top, ...slots.filter(block => !top.includes(block))]);
  const hidden = order.filter(block => !top.includes(block) && layout.hidden.includes(block));
  const half = order.filter(block => top.includes(block)
    ? PULSE_PAIR.includes(block) : layout.half?.includes(block));
  return { composition: "pulse", order, hidden, ...(half.length && { half }),
    ...keepThirds(layout.thirds, order.filter(b => !top.includes(b))) };
}

export const DEFAULT_LAYOUT = pulseLayout(LEGACY_LAYOUT);

/** Место для активных предупреждений в видимой раскладке. Карточка «Проверьте»
 * может уже стоять выше сводки, а в основной раскладке сводка скрыта. */
export function withOverspendSlot(blocks: HomeBlock[], composition?: HomeLayout["composition"]): (HomeBlock | "overspend")[] {
  const checks = blocks.indexOf("checks");
  if (checks < 0) return blocks;
  const summary = blocks.indexOf("summary");
  const tiles = blocks.indexOf("tiles");
  const index = composition ? checks : Math.min(checks, summary >= 0 ? summary + 1 : Math.max(tiles, 0));
  return [...blocks.slice(0, index), "overspend", ...blocks.slice(index)];
}

/** Разбор настройки: пусто — карточки по умолчанию; неизвестные карточки отбрасываются,
 * новые (из обновлений) встают после той карточки, за которой идут по умолчанию.
 * В раскладке до 0.21 новые карточки видны (как было), в новой — скрыты. */
export function parseLayout(raw: string | undefined | null): HomeLayout {
  if (!raw) return LEGACY_LAYOUT;
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return LEGACY_LAYOUT;
  }
  if (!value || typeof value !== "object") return LEGACY_LAYOUT;
  const saved = value as Record<string, unknown>;
  if (saved.v === 3 && saved.preset === "overview" && !("order" in saved)) return DEFAULT_LAYOUT;
  if (!Array.isArray(saved.order)) return LEGACY_LAYOUT;
  const composition = saved.v === 3 && (saved.composition === "overview" || saved.composition === "pulse")
    ? saved.composition : undefined;
  const supported = composition === "pulse" ? ALL : CLASSIC;
  const legacy = saved.v !== 3;
  const known = (list: unknown): HomeBlock[] => {
    const blocks = new Set<HomeBlock>();
    if (Array.isArray(list)) {
      for (const id of list) {
        if (legacy && id === "main") {
          blocks.add("accounts");
          blocks.add("recent");
        } else if (supported.includes(id)) {
          blocks.add(id);
        }
      }
    }
    return [...blocks];
  };
  const order = known(saved.order);
  const hidden = known(saved.hidden);
  const { thirds } = keepThirds(legacy ? null : saved.thirds, supported);
  const half = known(saved.half).filter(block => !thirds?.[block]);
  const manualWidths = composition === "pulse" ? known(saved.manualWidths).filter(inPulseRow) : [];
  for (const block of supported) {
    if (composition === "pulse" && thirds?.[block] && inPulseRow(block) && !manualWidths.includes(block)) manualWidths.push(block);
  }
  for (const b of supported) {
    if (order.includes(b)) continue;
    if ((saved.v === 2 || saved.v === 3) && !DEFAULT_SHOWN.includes(b) && !hidden.includes(b)) hidden.push(b);
    const prev = supported.slice(0, supported.indexOf(b)).reverse().find((p) => order.includes(p));
    order.splice(prev ? order.indexOf(prev) + 1 : 0, 0, b);
  }
  const grouped = !composition && (legacy || saved.groupedMain === true) && mainTogether(order)
    && !thirds?.accounts && !thirds?.recent && half.includes("accounts") === half.includes("recent");
  return {
    order, hidden, ...(composition && { composition }), ...(grouped && { groupedMain: true }),
    ...(half.length && { half }), ...(thirds && { thirds }), ...(manualWidths.length && { manualWidths }),
  };
}

function mainTogether(order: HomeBlock[]) {
  const index = order.indexOf("accounts");
  return index >= 0 && order[index + 1] === "recent";
}

function independentMain(layout: HomeLayout): HomeLayout {
  if (!layout.groupedMain) return layout;
  const { groupedMain: _, ...rest } = layout;
  return rest;
}

function reorderSlots(order: HomeBlock[], visible: HomeBlock[], sorted: HomeBlock[]) {
  const slots = new Set(visible);
  let index = 0;
  return order.map((block) => slots.has(block) ? sorted[index++] : block);
}

/** Переставляем только карточки включённых модулей. Остальные сохраняют свои места. */
function replaceVisible(l: HomeLayout, block: HomeBlock, visible: HomeBlock[], ordered: HomeBlock[]): HomeLayout {
  if (visible.every((b, i) => b === ordered[i])) return l;
  const childMoved = block === "accounts" || block === "recent";
  const insertedBetween = visible.includes("accounts") && visible.includes("recent") && !mainTogether(ordered);
  if (l.groupedMain && mainTogether(l.order) && !childMoved && !insertedBetween) {
    // В прежней раскладке пара занимала один слот. При переносе другой карточки
    // мимо пары выключенный модуль должен остаться именно в своём слоте.
    const groupedSlots = (blocks: HomeBlock[]) => [...new Set(blocks.map((b) => b === "recent" ? "accounts" : b))];
    const sorted = reorderSlots(groupedSlots(l.order), groupedSlots(visible), groupedSlots(ordered));
    return { ...l, order: sorted.flatMap((b) => b === "accounts" ? ["accounts", "recent"] : [b]) };
  }
  return { ...independentMain(l), order: reorderSlots(l.order, visible, ordered) };
}

/** Передвинуть карточку на `delta` видимых позиций (−1 — выше). */
export function moveBlock(l: HomeLayout, block: HomeBlock, delta: number, visible = l.order): HomeLayout {
  const order = [...visible];
  const i = order.indexOf(block);
  if (i < 0) return l;
  const j = Math.max(0, Math.min(order.length - 1, i + delta));
  order.splice(i, 1);
  order.splice(j, 0, block);
  return replaceVisible(l, block, visible, order);
}

/** Поставить карточку перед другой (перетаскиванием). */
export function placeBefore(l: HomeLayout, block: HomeBlock, target: HomeBlock, visible = l.order): HomeLayout {
  if (block === target || !visible.includes(block) || !visible.includes(target)) return l;
  const order = visible.filter((b) => b !== block);
  order.splice(order.indexOf(target), 0, block);
  return replaceVisible(l, block, visible, order);
}

export function toggleBlock(l: HomeLayout, block: HomeBlock): HomeLayout {
  const hidden = l.hidden.includes(block) ? l.hidden.filter((b) => b !== block) : [...l.hidden, block];
  return { ...l, hidden };
}

/** Половина ширины ↔ вся строка. */
export function toggleHalf(l: HomeLayout, block: HomeBlock): HomeLayout {
  return setCardWidth(l, block, !l.half?.includes(block));
}

export function cardWidth(layout: HomeLayout, block: HomeBlock): CardWidth {
  const thirds = layout.thirds?.[block];
  return thirds ? (thirds === 1 ? "third" : "twoThirds") : layout.half?.includes(block) ? "half" : "full";
}

/** У макета «Пульс» явный выбор ширины имеет смысл даже при том же флаге half.
 * Например, график из тройки можно сразу развернуть на всю строку. */
export function setCardWidth(l: HomeLayout, block: HomeBlock, target: CardWidth | boolean): HomeLayout {
  if (!l.order.includes(block)) return l;
  const width = typeof target === "boolean" ? (target ? "half" : "full") : target;
  const useHalf = width === "half";
  const cur = l.half ?? [];
  const half = cur.includes(block) === useHalf ? cur : useHalf ? [...cur, block] : cur.filter(b => b !== block);
  const base = block === "accounts" || block === "recent" ? independentMain(l) : l;
  const { half: _, thirds, ...rest } = base;
  if (l.composition === "pulse" && inPulseRow(block) && !l.manualWidths?.includes(block)) {
    rest.manualWidths = [...(l.manualWidths ?? []), block];
  } else if (cardWidth(l, block) === width) return base;
  const fraction = width === "third" ? 1 : width === "twoThirds" ? 2 : undefined;
  return { ...rest, ...(half.length && { half }), ...keepThirds({ ...thirds, [block]: fraction }, l.order) };
}

/** Вернуть карточку к пропорциям макета, не стирая остальные ручные правки. */
export function restorePulseWidth(layout: HomeLayout, block: HomeBlock): HomeLayout {
  if (!layout.manualWidths?.includes(block)) return layout;
  const { half, manualWidths, thirds, ...rest } = layout;
  const manual = manualWidths.filter(item => item !== block);
  const widths = layout.order.filter(item => item === block ? PULSE_PAIR.includes(block) : half?.includes(item));
  return { ...rest, ...(widths.length && { half: widths }), ...(manual.length && { manualWidths: manual }),
    ...keepThirds(thirds, layout.order.filter(b => b !== block)) };
}

/** Сброс действующих карточек оставляет персональные настройки выключенных модулей. */
export function resetLayout(layout: HomeLayout, editable = layout.order): HomeLayout {
  if (!editable.length) return layout;
  const additions = PULSE_ONLY.filter(block => !layout.order.includes(block));
  const active = new Set([...editable, ...additions]);
  const defaults = DEFAULT_LAYOUT.order.filter((block) => active.has(block));
  const order = reorderSlots([...layout.order, ...additions], [...active], defaults);
  const hidden = order.filter((block) => (active.has(block) ? DEFAULT_LAYOUT.hidden : layout.hidden).includes(block));
  const half = order.filter((block) => (active.has(block) ? DEFAULT_LAYOUT.half : layout.half)?.includes(block));
  return { order, hidden, composition: "pulse", ...(half.length && { half }),
    ...keepThirds(layout.thirds, order.filter(b => !active.has(b))) };
}

/** Раскладка к сохранению: всегда в новом виде. */
export function toSetting(l: HomeLayout): string {
  return JSON.stringify({
    v: 3, order: l.order, hidden: l.hidden, ...(l.composition && { composition: l.composition }),
    ...(l.half?.length && { half: l.half }), ...(l.groupedMain && { groupedMain: true }),
    ...keepThirds(l.thirds, l.order),
    ...(l.manualWidths?.length && { manualWidths: l.manualWidths }),
  });
}
