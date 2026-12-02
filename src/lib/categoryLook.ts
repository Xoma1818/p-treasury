import type { LucideIcon } from "lucide-react";
import {
  Baby, Banknote, BookOpen, Briefcase, Bus, Car, Coffee, Coins, Dumbbell, Film, Fuel, Gamepad2, Gem, Gift, GraduationCap,
  HandCoins, HandHeart, HeartPulse, House, Landmark, Laptop, Music, Package, PaintRoller, Palette, PawPrint, Percent,
  PiggyBank, Pill, Plane, Receipt, Scissors, Shirt, ShoppingBag, ShoppingCart, Smartphone, Sparkles, Stethoscope,
  Tag, Ticket, TrendingUp, Truck, Utensils, Wallet, Wifi, Wrench, Zap,
} from "lucide-react";
import type { Category } from "./api";

const accountIcons = {
  "shopping-cart": { icon: ShoppingCart, label: "Покупки" },
  utensils: { icon: Utensils, label: "Еда" },
  coffee: { icon: Coffee, label: "Кафе" },
  car: { icon: Car, label: "Машина" },
  bus: { icon: Bus, label: "Транспорт" },
  fuel: { icon: Fuel, label: "Топливо" },
  house: { icon: House, label: "Дом" },
  zap: { icon: Zap, label: "Коммунальные" },
  smartphone: { icon: Smartphone, label: "Связь" },
  wifi: { icon: Wifi, label: "Интернет" },
  "heart-pulse": { icon: HeartPulse, label: "Здоровье" },
  pill: { icon: Pill, label: "Лекарства" },
  shirt: { icon: Shirt, label: "Одежда" },
  baby: { icon: Baby, label: "Дети" },
  "graduation-cap": { icon: GraduationCap, label: "Учёба" },
  "book-open": { icon: BookOpen, label: "Книги" },
  "gamepad-2": { icon: Gamepad2, label: "Игры" },
  film: { icon: Film, label: "Кино" },
  music: { icon: Music, label: "Музыка" },
  gift: { icon: Gift, label: "Подарки" },
  plane: { icon: Plane, label: "Путешествия" },
  dumbbell: { icon: Dumbbell, label: "Спорт" },
  "paw-print": { icon: PawPrint, label: "Питомцы" },
  wrench: { icon: Wrench, label: "Ремонт" },
  briefcase: { icon: Briefcase, label: "Работа" },
  wallet: { icon: Wallet, label: "Кошелёк" },
  coins: { icon: Coins, label: "Деньги" },
  "piggy-bank": { icon: PiggyBank, label: "Накопления" },
  percent: { icon: Percent, label: "Проценты" },
  receipt: { icon: Receipt, label: "Счета" },
  landmark: { icon: Landmark, label: "Банк, налоги" },
  sparkles: { icon: Sparkles, label: "Прочее" },
};

const icons = {
  ...accountIcons,
  scissors: { icon: Scissors, label: "Красота" },
  gem: { icon: Gem, label: "Украшения" },
  "shopping-bag": { icon: ShoppingBag, label: "Маркетплейсы" },
  package: { icon: Package, label: "Товары" },
  stethoscope: { icon: Stethoscope, label: "Врачи" },
  laptop: { icon: Laptop, label: "Техника" },
  "paint-roller": { icon: PaintRoller, label: "Дом и ремонт" },
  banknote: { icon: Banknote, label: "Наличные" },
  "hand-coins": { icon: HandCoins, label: "Выплаты" },
  "hand-heart": { icon: HandHeart, label: "Благотворительность" },
  "trending-up": { icon: TrendingUp, label: "Инвестиции" },
  palette: { icon: Palette, label: "Увлечения" },
  ticket: { icon: Ticket, label: "Билеты" },
  truck: { icon: Truck, label: "Доставка" },
  tag: { icon: Tag, label: "Метка" },
};

type IconName = keyof typeof icons;
type IconCatalog = Readonly<Record<string, { icon: LucideIcon; label: string }>>;
export const ACCOUNT_ICONS: IconCatalog = accountIcons;
export const CATEGORY_ICONS: IconCatalog = icons;
export const isCategoryIcon = (key: unknown): key is IconName => typeof key === "string" && Object.hasOwn(icons, key);
export const CATEGORY_NO_ICON = "none";

/** Те же имена, что в ядре (categories::COLORS). */
export const CATEGORY_COLORS = ["mint", "teal", "sky", "blue", "violet", "pink", "rose", "orange", "amber", "olive"] as const;
export type CategoryColor = (typeof CATEGORY_COLORS)[number];
export const COLOR_LABEL: Record<CategoryColor, string> = {
  mint: "Мятный",
  teal: "Бирюзовый",
  sky: "Голубой",
  blue: "Синий",
  violet: "Фиолетовый",
  pink: "Розовый",
  rose: "Красный",
  orange: "Оранжевый",
  amber: "Янтарный",
  olive: "Оливковый",
};

export const isColor = (c: string | null | undefined): c is CategoryColor => CATEGORY_COLORS.includes(c as CategoryColor);
export const colorVar = (c: CategoryColor) => `var(--cat-${c})`;

export interface Look {
  icon: string | null;
  color: CategoryColor | null;
  category?: true;
}

// Только совпадения целого названия: пользовательские категории с похожими словами
// сохраняют нейтральную метку. Включены нынешние и прежние названия набора Kazna.
const presets: [icon: IconName, color: CategoryColor, names: string[]][] = [
  ["shopping-cart", "olive", ["Питание", "Еда", "Продукты", "Продуктовые магазины", "Магазины", "Супермаркет", "Супермаркеты", "Рынок", "Рынки"]],
  ["utensils", "rose", ["Общепит", "Рестораны", "Ресторан", "Кафе и рестораны", "Обеды"]],
  ["coffee", "orange", ["Кафе", "Кофе", "Кофейни"]],
  ["truck", "orange", ["Доставка", "Доставка еды"]],
  ["bus", "amber", ["Транспорт", "Общественный", "Общественный транспорт", "Местный транспорт"]],
  ["car", "sky", ["Автоуслуги", "Содержание авто", "Обслуживание авто", "Автомобиль", "Такси"]],
  ["fuel", "sky", ["АЗС", "Топливо", "Заправка", "Заправки", "Бензин"]],
  ["house", "mint", ["Жильё", "Дом", "Аренда"]],
  ["zap", "olive", ["ЖКХ", "Коммунальные платежи", "Коммунальные услуги"]],
  ["wifi", "violet", ["Связь", "Интернет", "Интернет и связь"]],
  ["smartphone", "blue", ["Телефон", "Мобильная связь"]],
  ["paint-roller", "teal", ["Ремонт", "Мебель", "Ремонт и мебель"]],
  ["heart-pulse", "mint", ["Медицина", "Здоровье"]],
  ["pill", "mint", ["Лекарства", "Аптека", "Аптеки"]],
  ["stethoscope", "sky", ["Медицинские услуги", "Медуслуги", "Врачи"]],
  ["shirt", "violet", ["Одежда и обувь", "Одежда", "Обувь"]],
  ["scissors", "pink", ["Красота", "Салоны красоты", "Парикмахерские"]],
  ["gem", "violet", ["Ювелирные изделия и часы", "Украшения"]],
  ["baby", "violet", ["Дети", "Детские товары"]],
  ["graduation-cap", "blue", ["Образование", "Дополнительное образование", "Учёба", "Школа", "Кружки"]],
  ["gamepad-2", "pink", ["Досуг", "Развлечения", "Игры"]],
  ["film", "violet", ["Культура", "Кино", "Кино и театр"]],
  ["palette", "pink", ["Хобби", "Увлечения"]],
  ["receipt", "violet", ["Подписки", "Экосистема Яндекс"]],
  ["ticket", "pink", ["Лотереи", "Билеты"]],
  ["dumbbell", "blue", ["Спорт", "Спорттовары", "Тренировки"]],
  ["package", "violet", ["Различные товары", "Товары"]],
  ["shopping-bag", "violet", ["Маркетплейсы", "Покупки", "Онлайн-покупки"]],
  ["laptop", "violet", ["Гаджеты и техника", "Электроника", "Техника"]],
  ["wrench", "blue", ["Сервис", "Услуги"]],
  ["hand-heart", "teal", ["Благотворительность", "Пожертвования"]],
  ["gift", "rose", ["Подарки", "Полученные подарки"]],
  ["plane", "sky", ["Путешествия", "Отпуск"]],
  ["paw-print", "orange", ["Питомцы", "Животные"]],
  ["banknote", "teal", ["Наличные"]],
  ["landmark", "teal", ["Госуслуги", "Налоги", "Госпошлины"]],
  ["percent", "amber", ["Проценты по кредитам"]],
  ["briefcase", "blue", ["Заработная плата", "Зарплата"]],
  ["hand-coins", "teal", ["Дополнительный доход", "Подработка"]],
  ["gift", "amber", ["Кешбэк и бонусы", "Кэшбэк и бонусы", "Кешбэк", "Кэшбэк"]],
  ["piggy-bank", "mint", ["Проценты по вкладам", "Накопления"]],
  ["percent", "teal", ["Проценты по выданным займам", "Проценты по займам"]],
  ["trending-up", "teal", ["Финансы", "Инвестиции", "Дивиденды и купоны"]],
  ["wallet", "sky", ["Прочие расходы"]],
  ["coins", "mint", ["Прочие доходы"]],
];

const normalizeName = (name: string) => name.toLowerCase().replace(/ё/g, "е").replace(/[^\p{L}\p{N}]+/gu, " ").trim();
const byName = new Map(presets.flatMap(([icon, color, names]) =>
  names.map(name => [normalizeName(name), { icon, color }] as const)));

/** В редакторе значок можно найти и по привычному названию категории. */
export function categoryIconsMatching(query: string) {
  const term = normalizeName(query);
  const entries = Object.entries(CATEGORY_ICONS);
  if (!term) return entries;
  const byAlias = new Set<string>();
  for (const [name, look] of byName) {
    if (name.includes(term)) byAlias.add(look.icon);
  }
  return entries.filter(([key, item]) =>
    byAlias.has(key) || normalizeName(key).includes(term) || normalizeName(item.label).includes(term));
}

type CategoryAppearance = Pick<Category, "name" | "parentId" | "kind" | "icon" | "color">;
const savedIcon = (id: unknown) => id === CATEGORY_NO_ICON || isCategoryIcon(id) ? id : null;

/** Один и тот же результат для сохранённой категории и предпросмотра её черновика. */
export function resolveCategoryLook(category: CategoryAppearance, byId: ReadonlyMap<string, Category>): Look {
  const candidate = category.parentId ? byId.get(category.parentId) : undefined;
  const parent = candidate?.kind === category.kind ? candidate : undefined;
  const preset = byName.get(normalizeName(category.name)) ?? (parent && byName.get(normalizeName(parent.name)));
  const icon = savedIcon(category.icon) ?? savedIcon(parent?.icon) ?? preset?.icon ?? "tag";
  const color = isColor(category.color) ? category.color : isColor(parent?.color) ? parent.color : preset?.color ?? null;
  return { icon: icon === CATEGORY_NO_ICON ? null : icon, color, category: true };
}

export function lookOf(id: string | null | undefined, byId: ReadonlyMap<string, Category>): Look {
  const category = id ? byId.get(id) : undefined;
  return category ? resolveCategoryLook(category, byId) : { icon: null, color: null, category: true };
}
