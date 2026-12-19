import type { SettingsJump } from "./store";

/** Г1: любая настройка в двух нажатиях — раздел Настроек и поле в нём. */
export const SETTINGS: { key: string; title: string; words: string; section: string; field?: string; dialog?: SettingsJump["dialog"] }[] = [
  { key: "base", title: "Основная валюта", words: "рубль валюта base", section: "general", field: "baseCurrency" },
  { key: "month", title: "Начало бюджетного месяца", words: "первый день месяца начало месяца зарплата", section: "general", field: "monthStartDay" },
  { key: "hints", title: "Подсказки «?»", words: "подсказки помощь", section: "general", field: "hints" },
  { key: "debtdays", title: "Напоминать о платеже по долгу", words: "долг займ напоминание", section: "general", field: "debtReminderDays" },
  { key: "subs", title: "Напоминать о регулярных платежах", words: "подписки напоминание", section: "general", field: "subsRemind" },
  { key: "txnopen", title: "Открывать операцию: панелью или окном", words: "панель окно операция", section: "general", field: "txnOpen" },
  { key: "date", title: "Формат даты", words: "дата формат", section: "general", field: "dateFormat" },
  { key: "scale", title: "Масштаб интерфейса", words: "размер шрифт крупнее", section: "general", field: "uiScale" },
  { key: "tray", title: "При закрытии окна", words: "трей закрытие свернуть", section: "general", field: "closeToTray" },
  { key: "hotkey", title: "Клавиша быстрого ввода", words: "горячая клавиша быстрый ввод", section: "general", field: "quickHotkey" },
  { key: "home", title: "Настроить Главную", words: "карточки главной главная блоки раскладка", section: "home" },
  { key: "menu", title: "Меню и кнопка «+»: порядок разделов", words: "меню разделы порядок скрыть переставить кнопка плюс расход доход перевод виды", section: "menu" },
  { key: "txnForm", title: "Форма операции: поля и значения по умолчанию", words: "форма операции поля комментарий теги счёт по умолчанию дата сегодня прошлой", section: "menu" },
  { key: "keys", title: "Клавиши: свои горячие сочетания", words: "клавиши горячие сочетания ctrl переназначить клавиатура", section: "keys" },
  { key: "modules", title: "Возможности: включить и выключить модули", words: "модули функции выключить инвестиции займы долги подписки привычки заметки поездки", section: "modules" },
  { key: "rates", title: "Курсы валют", words: "курс цб доллар евро", section: "rates" },
  { key: "summary", title: "Сводка в Excel", words: "выгрузить excel эксель отчёт", section: "data", dialog: "summary" },
  { key: "import", title: "Импорт выписки или CSV", words: "импорт загрузить выписка банк csv", section: "data", dialog: "import" },
  { key: "history", title: "История импорта", words: "импорт история загрузки", section: "data", dialog: "history" },
  { key: "vault", title: "Резервные копии", words: "копия бэкап backup сохранность восстановить данные и копии", section: "vault" },
  { key: "notify", title: "Уведомления", words: "напоминания сроки предупреждения", section: "notifications" },
  { key: "appearance", title: "Оформление и Главная", words: "интерфейс внешний вид", section: "appearance" },
  { key: "uiPalette", title: "Палитра оформления", words: "пульс залив мята цвет карточек петроль фарфор слива шампань кобальт мел", section: "appearance", field: "uiPalette" },
  { key: "uiMotion", title: "Уменьшить движение", words: "анимация анимации эффекты переходы", section: "appearance", field: "uiMotion" },
  { key: "uiTheme", title: "Тема оформления", words: "интерфейс светлая тёмная как в системе", section: "appearance", field: "uiTheme" },
  { key: "startup", title: "Экран при запуске", words: "стартовый где закончили", section: "controls", field: "fineStart" },
  { key: "week", title: "Начало недели", words: "неделя понедельник воскресенье календарь", section: "fine", field: "fineWeek" },
  { key: "kopecks", title: "Показывать копейки", words: "округлять до рублей точность", section: "fine", field: "fineKopecks" },
  { key: "fine", title: "Формат и правила", words: "тонкие настройки копейки неделя пороги", section: "fine" },
  { key: "updates", title: "Обновления", words: "обновить версия", section: "updates" },
  { key: "releaseNotes", title: "Что нового", words: "история версий изменения выпуска", section: "updates", field: "releaseNotes" },
  { key: "technical", title: "Технические сведения", words: "файл данных путь к базе версия данных копия перед обновлением", section: "technical" },
  { key: "about", title: "О программе", words: "установленная версия", section: "about" },
  { key: "density", title: "Плотность интерфейса", words: "интервалы отступы компактный комфортный просторный режим", section: "appearance", field: "uiDensity" },
  { key: "accent", title: "Цвет акцента", words: "палитра кнопки", section: "appearance", field: "uiAccent" },
  { key: "code", title: "Код валюты", words: "символ рубль рубли", section: "fine", field: "fineCode" },
  { key: "checks", title: "Период проверки операций", words: "дней необычные траты", section: "fine", field: "fineChecks" },
  { key: "unusual", title: "Порог необычных расходов", words: "проверка операции процент", section: "fine", field: "fineUnusual" },
  { key: "budgetAlerts", title: "Предупреждать о бюджете", words: "лимиты уведомления", section: "notifications", field: "budgetAlerts" },
  { key: "lead", title: "Сроки напоминаний", words: "платежи заранее дни", section: "notifications", field: "defaultLeadDays" },
  { key: "funds", title: "Проверка остатка до платежа", words: "напоминание нехватка денег", section: "notifications", field: "fundsDays" },
  { key: "autoRates", title: "Автоматические курсы валют", words: "ЦБ курс загрузка", section: "rates", field: "ratesAuto" },
  { key: "autoImport", title: "Автоматический импорт", words: "папка автоимпорт выписки", section: "data", field: "autoImport" },
  { key: "vaultOn", title: "Автоматические копии", words: "резерв сохранность", section: "vault", field: "vaultOn" },
  { key: "keep", title: "Сколько копий хранить", words: "резерв количество лимит", section: "vault", field: "autobackupKeep" },
  { key: "storage", title: "Место на диске", words: "размер базы файлы бюджет копии временные", section: "storage" },
];

const normalized = (s: string) => s.toLowerCase().replaceAll("ё", "е").trim();

export function findSettings(query: string) {
  const words = normalized(query).split(/\s+/).filter(Boolean);
  return words.length ? SETTINGS.filter(item => {
    const text = normalized(item.title + " " + item.words);
    return words.every(w => text.includes(w));
  }) : [];
}

// Сохраняются только ключи известных параметров. В истории нет значений и путей.
const HISTORY = "kazna.settingsHistory";
const listeners = new Set<() => void>();
export function recentSettings(): string[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(HISTORY) || "[]");
    if (Array.isArray(raw)) return [...new Set(raw.filter(k => SETTINGS.some(s => s.key === k)))].slice(0, 4);
  } catch { /* В окне без хранилища поиск продолжает работать. */ }
  return [];
}

export function rememberSetting(key: string) {
  if (!SETTINGS.some(s => s.key === key)) return;
  const recent = recentSettings();
  if (recent[0] === key) return;
  const next = [key, ...recent.filter(k => k !== key)].slice(0, 4);
  try { localStorage.setItem(HISTORY, JSON.stringify(next)); } catch { return; }
  listeners.forEach(notify => notify());
}

export function listenHistory(notify: () => void) {
  listeners.add(notify);
  return () => { listeners.delete(notify); };
}

const saved: Record<string, string> = {
  base_currency: "base", month_start_day: "month", date_format: "date", hints: "hints",
  debt_reminder_days_before: "debtdays", reminder_lead_days: "lead", reminder_funds_days: "funds",
  budget_alerts: "budgetAlerts", subs_remind: "subs", close_to_tray: "tray", quick_hotkey: "hotkey",
  rates_auto: "autoRates", unusual_percent: "unusual", checks_days: "checks",
  autobackup_keep: "keep", vault_on: "vaultOn", auto_import: "autoImport", auto_import_dir: "autoImport",
  modules_off: "modules", home_cards: "home",
};

export function rememberSavedSetting(key: string) {
  if (Object.hasOwn(saved, key)) rememberSetting(saved[key]);
}

const viewKeys: Record<string, string> = {
  "p-treasury-scale": "scale", "p-treasury-theme": "uiTheme", "kazna.txnOpen": "txnopen",
  "kazna.navLayout": "menu", "kazna.addMain": "menu", "kazna.txnForm": "txnForm", "kazna.keys": "keys",
};

export function rememberViewChange(key: string, before: string | undefined, after: string) {
  if (before === after) return;
  if (Object.hasOwn(viewKeys, key)) return rememberSetting(viewKeys[key]);
  if (key !== "kazna.fine" && key !== "kazna.look") return;
  try {
    const old = before ? JSON.parse(before) : key === "kazna.fine"
      ? { start: "home", week: "mon", kopecks: true, code: false }
      : { palette: "pulse", density: "normal", accent: "palette", reducedMotion: false };
    const next = JSON.parse(after);
    const fields: Record<string, string> = key === "kazna.fine"
      ? { start: "startup", week: "week", kopecks: "kopecks", code: "code" }
      : { palette: "uiPalette", density: "density", accent: "accent", reducedMotion: "uiMotion" };
    for (const [field, entry] of Object.entries(fields)) {
      // Уменьшение движения записываем только при включении, отсутствие поля означает «Как в системе».
      const changed = field === "reducedMotion"
        ? (next[field] === true) !== (old[field] === true)
        : next[field] !== undefined && next[field] !== old[field] && old[field] !== undefined;
      if (changed) rememberSetting(entry);
    }
  } catch { /* Повреждённые предпочтения не попадают в историю. */ }
}
