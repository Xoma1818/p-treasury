//! Импорт операций из CSV по шаблону приложения (те же столбцы, что в
//! выгрузке операций): сначала предпросмотр с ошибками по строкам, затем
//! загрузка правильных строк одной транзакцией.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::invalid;
use crate::export::{write_csv, Sheet, TXN_HEADERS};
use crate::transactions::TxnInput;
use crate::{bank_import, import_log, money, Error, Result};

pub mod impact;
pub mod profiles;
mod repeat_choice;

#[derive(Debug, Clone, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BankImportDecision {
    Add,
    Skip,
    RememberSkip,
    Link { transaction_id: String },
}

pub type BankImportDecisions = BTreeMap<usize, BankImportDecision>;
/// Строка → счёт назначения, `UNPAIRED_OWN` → свой без второго счёта, "" → доход или расход.
pub type TransferOverrides = BTreeMap<usize, String>;
pub(crate) const UNPAIRED_OWN: &str = "@own";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OwnerSource {
    Manual,
    Rule,
    Ask,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeConflict {
    pub remembered: bool,
    pub can_remember: bool,
    #[serde(skip)]
    pub(crate) fingerprint: Option<String>,
    pub existing_stamp: String,
    pub existing_stamps: Vec<String>,
    /// Другие подписи банка при том же времени. Порядок соответствует existing_stamps.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub existing_payees: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub existing_deleted: Vec<bool>,
    pub incoming_stamp: String,
    pub payee: String,
    // Включены в контрольный отпечаток плана, но не нужны окну.
    #[serde(skip)]
    pub(crate) sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// Номер строки в файле (заголовок — строка 1).
    pub line: usize,
    pub date: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub account: String,
    pub account_id: Option<String>,
    pub amount: String,
    pub category: String,
    pub category_source: Option<&'static str>,
    pub payee: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_note: Option<String>,
    /// Что не так; `None` — строка будет загружена.
    pub error: Option<String>,
    /// Такая операция уже есть (выписка банка за пересекающийся период): пропускается.
    pub duplicate: bool,
    /// Строка свяжется с записанной вручную операцией: «19.10 · Продукты».
    pub linked_to: Option<String>,
    /// Возможных совпадений, которые попросят подтверждения.
    pub maybe: usize,
    /// Возможный повтор при уточнении времени или описания операции.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_conflict: Option<TimeConflict>,
    /// Строка уже загружена расходом или доходом, а это перевод своих денег:
    /// загрузка сделает ту запись переводом (заметки и теги остаются).
    pub to_transfer: bool,
    pub unpaired_own_transfer: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_source: Option<OwnerSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer_group: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rounding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rounding_currency: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountToRestore {
    #[serde(flatten)]
    pub account: bank_import::StatementAccount,
    /// Строки, которые добавляют или преобразуют движение на этом счёте.
    pub lines: Vec<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub rows: Vec<Row>,
    pub planned_accounts: Vec<bank_import::PlannedAccount>,
    pub accounts_to_restore: Vec<AccountToRestore>,
    /// Закрытый счёт назначения округления по строке. Нужен и при привязке покупки.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub rounding_targets: BTreeMap<usize, String>,
    pub account_issues: Vec<bank_import::AccountIssue>,
    pub needs_fallback_account: bool,
    /// Число доступных исходных сторон Т-Банка с явной отметкой аналитики.
    pub analytics_rows: usize,
    /// Записи-основания для точных и возможных совпадений, по номеру строки.
    pub matches: std::collections::BTreeMap<usize, Vec<import_log::Side>>,
    /// Связывает подтверждение банковского импорта с увиденными решениями.
    pub bank_plan_digest: Option<String>,
    pub valid: usize,
    pub errors: usize,
    /// Строки, которые уже загружены раньше: пропускаются.
    pub duplicates: usize,
    /// Строки, которые сами свяжутся с ручными записями.
    pub linked: usize,
    /// Строки с возможными совпадениями на подтверждение.
    pub doubtful: usize,
    /// Выписка банка («Сбер», «Т-Банк»); `None` — CSV по шаблону.
    pub bank: Option<String>,
    /// Счёт, на который пойдёт выписка банка (выбранный или запомненный).
    pub account_id: Option<String>,
    /// Строки с явным признаком перевода собственных денег в исходной выписке.
    pub self_transfers: usize,
    /// Поле прежнего API. Автоматический импорт не требует общего второго счёта.
    pub needs_transfer_choice: bool,
    /// Второй счёт, если его явно передал клиент прежнего API.
    pub self_account_id: Option<String>,
    /// Уже загруженные расходом или доходом строки, которые станут переводами.
    pub to_transfers: usize,
    /// Отдельные новые переводы на брокерский счёт, в том числе для ранее загруженных покупок.
    pub roundings: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum ImportedExclusion {
    Individual,
    Category,
}

pub(crate) struct Parsed {
    pub(crate) bank_legs: Vec<crate::bank_analytics::BankLeg>,
    pub(crate) transfer_sides: Vec<import_log::BankSide>,
    pub(crate) row: Row,
    pub(crate) input: Option<TxnInput>,
    pub(crate) spending_exclusion: Option<ImportedExclusion>,
    pub(crate) purchase_key: Option<String>,
    /// Текст получателя из выписки банка до правил или внутренний ключ строки CSV.
    pub(crate) raw_payee: Option<String>,
    /// Уже загруженная расходом или доходом запись, которую `input` (перевод)
    /// заменит: свежая выписка исправляет записанное, а не добавляет второе.
    /// Второе — вторая сторона того же перевода, загруженная раньше отдельно:
    /// она войдёт в перевод.
    pub(crate) convert: Option<(String, Option<String>)>,
    /// Счёт и запись (или группа чека), уже занятые точным повтором.
    pub(crate) repeat_source: Option<(String, String)>,
    pub(crate) rounding: Option<bank_import::roundings::Pending>,
}

fn reserved_sources(parsed: &[Parsed], refunds: &Refunds) -> import_log::ReservedSources {
    let mut reserved = import_log::ReservedSources::default();
    for (account, id) in parsed.iter().filter_map(|row| row.repeat_source.as_ref()) {
        reserved
            .occupied
            .entry(account.clone())
            .or_default()
            .insert(id.clone());
    }
    // Тот же порядок, что у inputs в предпросмотре и при записи. Учитываем
    // только стороны Т-Банка с тем же счётом, продавцом и категорией.
    let credits: Vec<_> = refunds
        .iter()
        .filter_map(|r| {
            let row = &parsed[r.index];
            Some((row.raw_payee.as_ref()?, row.bank_legs.first()?))
        })
        .collect();
    let plain = parsed.iter().enumerate().filter(|(i, p)| {
        p.input.is_some() && p.convert.is_none() && !refunds.iter().any(|r| r.index == *i)
    });
    for (index, (_, row)) in plain.enumerate() {
        if let Some(conflict) = &row.row.time_conflict {
            reserved
                .time_conflicts
                .insert(index, conflict.sources.len());
        }
        if row.row.owner_source == Some(OwnerSource::Ask) {
            reserved.review_owners.insert(index);
        } else if row.row.owner_source == Some(OwnerSource::Manual) {
            reserved.manual_owners.insert(index);
        }
        let Some(p) = row.bank_legs.first().filter(|p| p.signed_amount < 0) else {
            continue;
        };
        for (payee, c) in &credits {
            if row.raw_payee.as_ref() != Some(*payee)
                || p.account_id != c.account_id
                || p.category != c.category
                || p.date > c.date
                || c.signed_amount > -p.signed_amount
                || p.source_stamp
                    .as_ref()
                    .zip(c.source_stamp.as_ref())
                    .is_some_and(|(a, b)| a > b)
            {
                continue;
            }
            let (date, amount) = reserved
                .refunds
                .entry(index)
                .or_insert_with(|| (c.date.clone(), 0));
            if *date > c.date {
                date.clone_from(&c.date);
            }
            // Проверяем все частичные возвраты вместе. Если у продавца было
            // несколько покупок, от одной нельзя требовать больше её цены.
            *amount = amount.saturating_add(c.signed_amount).min(-p.signed_amount);
        }
    }
    reserved
}

/// Таблица Excel (`.xlsx`, `.xls`, `.ods`): лист, где в первой строке есть
/// «Дата», «Тип», «Счёт», «Сумма» (иначе первый лист). Даты — `ДД.ММ.ГГГГ`,
/// числа — с точкой, как их понимает разбор суммы.
fn is_book(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["xlsx", "xls", "xlsm", "ods"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

fn book_rows(bytes: &[u8]) -> Result<Vec<Vec<String>>> {
    use calamine::{open_workbook_auto_from_rs, Data, Reader};
    let mut book = open_workbook_auto_from_rs(std::io::Cursor::new(bytes))
        .map_err(|e| Error::Validation(format!("не удалось открыть Excel: {e}")))?;
    let cell = |d: &Data| match d {
        Data::DateTime(dt) => {
            let (y, mo, d, ..) = dt.to_ymd_hms_milli();
            format!("{d:02}.{mo:02}.{y}")
        }
        Data::DateTimeIso(s) => s.get(..10).unwrap_or(s).to_string(),
        // Сумма в ячейке — число: 1234.5, без хвостов двоичной дроби.
        Data::Float(f) => {
            let s = format!("{:.4}", f);
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        Data::Int(i) => i.to_string(),
        Data::Empty => String::new(),
        other => other.to_string(),
    };
    let mut first = None;
    for name in book.sheet_names() {
        let Ok(range) = book.worksheet_range(&name) else {
            continue;
        };
        let rows: Vec<Vec<String>> = range.rows().map(|r| r.iter().map(cell).collect()).collect();
        let head = rows
            .first()
            .map(|r| {
                r.iter()
                    .map(|h| h.trim().to_lowercase())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if ["дата", "тип", "счёт", "сумма"]
            .iter()
            .all(|h| head.iter().any(|c| c == h))
        {
            return Ok(rows);
        }
        first.get_or_insert(rows);
    }
    Ok(first.unwrap_or_default())
}

/// Строки файла по шаблону операций: CSV (`;` или `,`) или Excel.
pub(crate) fn read_table(path: &Path, bytes: &[u8]) -> Result<Vec<Vec<String>>> {
    if is_book(path) {
        return book_rows(bytes);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| {
        Error::Validation("файл не в кодировке UTF-8: сохраните его как «CSV UTF-8»".into())
    })?;
    let first = text.lines().next().unwrap_or("");
    let delimiter = if first.matches(';').count() >= first.matches(',').count() {
        b';'
    } else {
        b','
    };
    csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .has_headers(false)
        .from_reader(text.as_bytes())
        .records()
        .map(|r| {
            r.map(|r| r.iter().map(str::to_string).collect())
                .map_err(|e| Error::Validation(format!("не удалось прочитать CSV: {e}")))
        })
        .collect()
}

/// Дата `ДД.ММ.ГГГГ` или `ГГГГ-ММ-ДД` → `ГГГГ-ММ-ДД`.
pub fn parse_date(s: &str) -> Option<String> {
    let s = s.trim();
    // Год только четырьмя цифрами: «08.10.26» иначе стало бы 26-м годом нашей эры.
    let year_ok = s.rsplit('.').next().is_some_and(|y| y.len() == 4)
        || s.split('-').next().is_some_and(|y| y.len() == 4);
    if !year_ok {
        return None;
    }
    ["%d.%m.%Y", "%Y-%m-%d"]
        .iter()
        .find_map(|f| chrono::NaiveDate::parse_from_str(s, f).ok())
        .map(|d| d.to_string())
}

pub(crate) struct Lookup {
    currency_by_account: HashMap<String, String>,
    /// имя счёта в нижнем регистре → (id, знаки после запятой)
    accounts: HashMap<String, (String, u32)>,
    /// Счета долгов (имя в нижнем регистре → id, знаки): операции по ним вносят в
    /// «Долгах», из файла они только узнаются как уже записанные.
    debts: HashMap<String, (String, u32)>,
    /// (вид, «родитель → подкатегория» или имя) в нижнем регистре → id; `None` — имя неоднозначно
    categories: HashMap<(String, String), Option<String>>,
    /// Все категории (вид, id, имя) — для поиска похожей.
    names: Vec<(String, String, String)>,
}

/// Новые категории: (номер строки в разборе, категория).
pub(crate) type NewCategories = Vec<(usize, NewCategory)>;

/// Возвраты покупок из файла: (номер строки в разборе, дата для бюджета).
/// Дата для бюджета — дата покупки, если возврат учтён в её месяце, иначе `None`.
/// Такие строки пишутся не как доход, а как возврат найденной покупки.
pub(crate) type Refunds = Vec<RefundRow>;

#[derive(Debug)]
pub(crate) struct RefundRow {
    pub(crate) index: usize,
    /// Покупки из предыдущих загрузок проверяем после записи новой партии.
    pub(crate) deferred: bool,
    pub(crate) budget_date: Option<String>,
    /// None — исходный файл не содержит признака учёта расходов.
    pub(crate) excluded: Option<bool>,
    pub(crate) purchase_key: Option<String>,
}

/// Что разбор файла по шаблону добавил к строкам.
#[derive(Debug, Default)]
pub(crate) struct Extra {
    pub(crate) planned_accounts: Vec<bank_import::PlannedAccount>,
    pub(crate) accounts_to_restore: Vec<bank_import::StatementAccount>,
    pub(crate) account_issues: Vec<bank_import::AccountIssue>,
    pub(crate) needs_fallback_account: bool,
    pub(crate) categories: NewCategories,
    pub(crate) refunds: Refunds,
    /// Валидные по дате и счёту нулевые строки, не создающие движения денег.
    pub(crate) zero_movements: HashSet<usize>,
}

impl Extra {
    pub(crate) fn all_movements_valid(&self, parsed: &[Parsed]) -> bool {
        parsed
            .iter()
            .all(|p| p.row.error.is_none() || self.zero_movements.contains(&p.row.line))
    }
}

/// Категория из файла, которой нет в программе: её создаст загрузка.
#[derive(Debug, Clone)]
pub(crate) struct NewCategory {
    kind: String,
    /// Родитель из «Родитель → Имя»: id готовой категории или имя новой.
    parent: Option<Parent>,
    name: String,
}

impl NewCategory {
    /// Категория верхнего уровня (из выписки банка).
    pub(crate) fn top(kind: &str, name: &str) -> Self {
        NewCategory {
            kind: kind.to_string(),
            parent: None,
            name: name.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
enum Parent {
    Existing(String),
    New(String),
}

/// Основы слов длиной от 4 букв: «Продукты питания» → «проду», «питан».
fn stems(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4)
        .map(|w| w.chars().take(5).collect())
        .collect()
}

/// Похожая категория того же вида: больше всего общих основ слов
/// («Продукты питания» → «Питание», «Кафе и рестораны» → «Рестораны»).
pub(crate) fn similar(lk: &Lookup, kind: &str, name: &str) -> Option<(String, String)> {
    let want = stems(name);
    if want.is_empty() {
        return None;
    }
    lk.names
        .iter()
        .filter(|(k, _, _)| k == kind)
        .map(|(_, id, n)| (stems(n).iter().filter(|s| want.contains(s)).count(), id, n))
        .filter(|(score, _, _)| *score > 0)
        // При равенстве — первая по порядку категорий.
        .fold(None::<(usize, &String, &String)>, |best, cur| match best {
            Some(b) if b.0 >= cur.0 => Some(b),
            _ => Some(cur),
        })
        .map(|(_, id, n)| (id.clone(), n.clone()))
}

pub(crate) fn lookup(conn: &Connection) -> Result<Lookup> {
    let mut accounts = HashMap::new();
    let mut currency_by_account = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name, c.minor_units, a.currency_code FROM accounts a JOIN currencies c ON c.code = a.currency_code
         WHERE a.type <> 'debt'",
    )?;
    for r in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, u32>(2)?,
            r.get::<_, String>(3)?,
        ))
    })? {
        let (id, name, mu, currency) = r?;
        currency_by_account.insert(id.clone(), currency);
        accounts.insert(name.trim().to_lowercase(), (id, mu));
    }
    let mut debts = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name, c.minor_units FROM accounts a JOIN currencies c ON c.code = a.currency_code
         WHERE a.type = 'debt'",
    )?;
    for r in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, u32>(2)?,
        ))
    })? {
        let (id, name, mu) = r?;
        debts.entry(name.trim().to_lowercase()).or_insert((id, mu));
    }
    let mut categories: HashMap<(String, String), Option<String>> = HashMap::new();
    let mut names = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT c.id, c.kind, c.name, p.name FROM categories c LEFT JOIN categories p ON p.id = c.parent_id
         WHERE c.archived_at IS NULL
         ORDER BY COALESCE(p.sort_order, c.sort_order), c.parent_id IS NOT NULL, c.sort_order",
    )?;
    for r in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })? {
        let (id, kind, name, parent) = r?;
        names.push((kind.clone(), id.clone(), name.clone()));
        let short = name.to_lowercase();
        if let Some(p) = &parent {
            categories.insert(
                (kind.clone(), format!("{} → {}", p.to_lowercase(), short)),
                Some(id.clone()),
            );
            categories.insert(
                (kind.clone(), format!("{} / {}", p.to_lowercase(), short)),
                Some(id.clone()),
            );
        }
        // Одно имя у нескольких категорий (например, «Одежда» в «Дети» и отдельно) — нужен путь.
        categories
            .entry((kind, short))
            .and_modify(|v| *v = None)
            .or_insert(Some(id));
    }
    // Файлы, выгруженные до 0.28, называют категории по-старому («Продукты», «Жильё → ЖКХ»):
    // прежнее имя ведёт к категории с новым, если своей категории с прежним именем нет.
    for (kind, parent, old, new) in crate::categories::RENAMES {
        let target = categories
            .get(&(kind.to_string(), new.to_lowercase()))
            .cloned();
        if let Some(Some(id)) = target {
            categories
                .entry((kind.to_string(), old.to_lowercase()))
                .or_insert(Some(id.clone()));
            if let Some(p) = parent {
                for sep in [" → ", " / "] {
                    categories
                        .entry((
                            kind.to_string(),
                            format!("{}{sep}{}", p.to_lowercase(), old.to_lowercase()),
                        ))
                        .or_insert(Some(id.clone()));
                }
            }
        }
    }
    Ok(Lookup {
        currency_by_account,
        accounts,
        debts,
        categories,
        names,
    })
}

/// Создать недостающие категории и проставить их строкам (`(номер строки в
/// `parsed`, категория)`). Одинаковые имена создаются один раз.
pub(crate) fn create_categories(
    conn: &Connection,
    parsed: &mut [Parsed],
    new: &[(usize, NewCategory)],
) -> Result<()> {
    // «Аквариум» и «аквариум» — одна категория (первое написание).
    let key = |nc: &NewCategory| {
        let parent = match &nc.parent {
            None => String::new(),
            Some(Parent::Existing(id)) => id.clone(),
            Some(Parent::New(n)) => format!("new:{}", n.to_lowercase()),
        };
        (nc.kind.clone(), parent, nc.name.to_lowercase())
    };
    let mut made: HashMap<(String, String, String), String> = HashMap::new();
    let mut parents: HashMap<(String, String), String> = HashMap::new();
    for (i, nc) in new {
        let id = match made.get(&key(nc)) {
            Some(id) => id.clone(),
            None => {
                let parent_id = match &nc.parent {
                    None => None,
                    Some(Parent::Existing(id)) => Some(id.clone()),
                    Some(Parent::New(name)) => {
                        let key = (nc.kind.clone(), name.to_lowercase());
                        Some(match parents.get(&key) {
                            Some(id) => id.clone(),
                            None => {
                                let id = crate::categories::create(
                                    conn,
                                    &crate::categories::CategoryInput {
                                        name: name.clone(),
                                        kind: nc.kind.clone(),
                                        parent_id: None,
                                    },
                                )?;
                                parents.insert(key, id.clone());
                                id
                            }
                        })
                    }
                };
                let id = crate::categories::create(
                    conn,
                    &crate::categories::CategoryInput {
                        name: nc.name.clone(),
                        kind: nc.kind.clone(),
                        parent_id,
                    },
                )?;
                made.insert(key(nc), id.clone());
                id
            }
        };
        if let Some(input) = parsed.get_mut(*i).and_then(|p| p.input.as_mut()) {
            input.category_id = Some(id);
        }
    }
    Ok(())
}

/// Разбор без записи в базу: строки и категории, которые нужно создать.
pub(crate) fn parse_full(conn: &Connection, path: &Path) -> Result<(Vec<Parsed>, Extra)> {
    parse_table(conn, read_table(path, &fs::read(path)?)?)
}

pub(crate) fn parse_table(
    conn: &Connection,
    rows: Vec<Vec<String>>,
) -> Result<(Vec<Parsed>, Extra)> {
    let mut table = rows.into_iter();
    let headers: Vec<String> = table
        .next()
        .unwrap_or_default()
        .iter()
        .map(|h| h.trim().to_lowercase())
        .collect();
    let col = |name: &str| headers.iter().position(|h| h == &name.to_lowercase());
    let required = ["Дата", "Тип", "Счёт", "Сумма"];
    let missing: Vec<_> = required
        .iter()
        .filter(|h| col(h).is_none())
        .copied()
        .collect();
    if !missing.is_empty() {
        return invalid(format!(
            "в файле нет столбцов: {}. Возьмите шаблон: первая строка — {}",
            missing.join(", "),
            TXN_HEADERS.join(";")
        ));
    }
    let idx = |name: &str| col(name);
    let (c_date, c_type, c_acc, c_amount) = (idx("Дата"), idx("Тип"), idx("Счёт"), idx("Сумма"));
    let (c_cat, c_payee, c_note, c_to, c_to_amount) = (
        idx("Категория"),
        idx("Получатель"),
        idx("Комментарий"),
        idx("Счёт зачисления"),
        idx("Сумма зачисления"),
    );
    let c_budget = idx("Дата для бюджета");
    let c_excluded = idx(crate::export::SPENDING_EXCLUSION_HEADER);
    let c_purchase = idx(crate::export::PURCHASE_KEY_HEADER);
    let c_own = idx(crate::export::UNPAIRED_OWN_HEADER);
    let mut purchase_rows = HashMap::new();
    let excluded_categories: HashSet<String> = if c_excluded.is_some() {
        conn.prepare(
            "SELECT c.id FROM categories c LEFT JOIN categories p ON p.id = c.parent_id
             WHERE c.spending_excluded OR p.spending_excluded",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?
    } else {
        HashSet::new()
    };
    let mut excluded_purchases = HashSet::new();
    let lk = lookup(conn)?;
    let mut refunds: Refunds = Vec::new();
    // Ключ категории строки: id или «new:имя» для той, что создаст загрузка.
    let mut cat_keys: Vec<Option<String>> = Vec::new();
    let mut seen = HashMap::new();

    let mut out = Vec::new();
    let mut new_cats = Vec::new();
    for (i, rec) in table.enumerate() {
        let get = |c: Option<usize>| {
            c.and_then(|c| rec.get(c))
                .map_or("", |s| s.as_str())
                .trim()
                .to_string()
        };
        if rec.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        let mut row = Row {
            line: i + 2,
            date: get(c_date),
            kind: get(c_type),
            account: get(c_acc),
            account_id: None,
            amount: get(c_amount),
            category: get(c_cat),
            payee: get(c_payee),
            error: None,
            duplicate: false,
            to_transfer: false,
            unpaired_own_transfer: false,
            owner_source: None,
            transfer_group: None,
            rounding: None,
            rounding_currency: None,
            linked_to: None,
            category_source: None,
            source_note: None,
            maybe: 0,
            time_conflict: None,
        };
        let mut new_cat: Option<NewCategory> = None;
        let mut shown: Option<String> = None;
        // Возврат покупки: категория — расходная, как у покупки.
        let is_refund = row.kind.to_lowercase() == "возврат";
        let exclusion = get(c_excluded).to_lowercase();
        let purchase_key = Some(get(c_purchase)).filter(|s| !s.is_empty());
        let mut spending_exclusion = None;
        let mut budget_date: Option<String> = None;
        let checked = (|| -> std::result::Result<TxnInput, String> {
            let date = parse_date(&row.date)
                .ok_or_else(|| format!("дата «{}»: нужна ДД.ММ.ГГГГ", row.date))?;
            let kind = match row.kind.to_lowercase().as_str() {
                "расход" | "возврат" => "expense",
                "доход" => "income",
                "перевод" => "transfer",
                _ => {
                    return Err(format!(
                        "тип «{}»: нужен Расход, Доход, Перевод или Возврат",
                        row.kind
                    ))
                }
            };
            row.unpaired_own_transfer = match get(c_own).to_lowercase().as_str() {
                "" | "нет" => false,
                "да" if kind != "transfer" && !is_refund => true,
                _ => return Err("неверная отметка в столбце «Свой перевод»".into()),
            };
            spending_exclusion = match exclusion.as_str() {
                "" | "нет" => None,
                "да" if kind == "expense" && !is_refund => Some(ImportedExclusion::Individual),
                "по категории" if kind == "expense" && !is_refund => {
                    Some(ImportedExclusion::Category)
                }
                "по покупке" | "да (возврат без покупки)" if is_refund => {
                    None
                }
                _ => return Err("неверная отметка в столбце «Не учитывать в расходах»".into()),
            };
            if let Some(key) = &purchase_key {
                if kind != "expense"
                    || key.len() > 100
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err("неверный ключ покупки".into());
                }
            }
            if is_refund {
                if row.category.is_empty() {
                    return Err("у возврата нужна категория покупки".into());
                }
                let b = get(c_budget);
                if !b.is_empty() {
                    let b = parse_date(&b)
                        .ok_or_else(|| format!("дата для бюджета «{b}»: нужна ДД.ММ.ГГГГ"))?;
                    if b > date {
                        return Err("дата для бюджета позже возврата".into());
                    }
                    budget_date = Some(b).filter(|b| *b != date);
                }
            }
            let (account_id, mu) = lk
                .accounts
                .get(&row.account.to_lowercase())
                .or_else(|| {
                    (kind == "transfer")
                        .then(|| lk.debts.get(&row.account.to_lowercase()))
                        .flatten()
                })
                .cloned()
                .ok_or_else(|| format!("нет счёта «{}»", row.account))?;
            row.account_id = Some(account_id.clone());
            let amount = money::parse_amount(&row.amount, mu)
                .map_err(|_| format!("сумма «{}»", row.amount))?
                .abs();
            if amount == 0 {
                return Err("сумма равна нулю".into());
            }
            let mut input = TxnInput {
                kind: kind.into(),
                date,
                account_id,
                amount,
                category_id: None,
                to_account_id: None,
                to_amount: None,
                payee: Some(row.payee.clone()).filter(|p| !p.is_empty()),
                note: Some(get(c_note)).filter(|n| !n.is_empty()),
            };
            if kind == "transfer" {
                let to = get(c_to);
                let (to_id, to_mu) = lk
                    .accounts
                    .get(&to.to_lowercase())
                    .or_else(|| lk.debts.get(&to.to_lowercase()))
                    .cloned()
                    .ok_or_else(|| {
                        if to.is_empty() {
                            "для перевода нужен «Счёт зачисления»".to_string()
                        } else {
                            format!("нет счёта зачисления «{to}»")
                        }
                    })?;
                let to_amount = get(c_to_amount);
                if !to_amount.is_empty() {
                    input.to_amount = Some(
                        money::parse_amount(&to_amount, to_mu)
                            .map_err(|_| format!("сумма зачисления «{to_amount}»"))?
                            .abs(),
                    );
                }
                input.to_account_id = Some(to_id);
            } else {
                if row.category.is_empty() {
                    // Без категории выручают правила автокатегоризации по получателю.
                    let rule = crate::rules::find(conn, &row.payee, kind)
                        .map_err(|e| e.to_string())?
                        .ok_or("не указана категория (и нет правила для получателя)")?;
                    input.category_id = Some(rule.category_id);
                    if rule.payee.is_some() {
                        input.payee = rule.payee;
                    }
                    return Ok(input);
                }
                let key = (kind.to_string(), row.category.to_lowercase());
                input.category_id = match lk.categories.get(&key) {
                    Some(Some(id)) => Some(id.clone()),
                    Some(None) => {
                        return Err(format!(
                            "категория «{}» есть в нескольких местах: укажите «Родитель → {}»",
                            row.category, row.category
                        ))
                    }
                    // Нет такой категории: похожая, иначе новая (её создаст загрузка).
                    None => {
                        let (parent, name) = match row
                            .category
                            .split_once(" → ")
                            .or_else(|| row.category.split_once(" / "))
                        {
                            Some((p, n)) => (Some(p.trim()), n.trim()),
                            None => (None, row.category.as_str()),
                        };
                        let parent = parent.filter(|p| !p.is_empty());
                        let parent_id = parent.and_then(|p| {
                            lk.categories
                                .get(&(kind.to_string(), p.to_lowercase()))
                                .cloned()
                                .flatten()
                        });
                        if parent.is_none() {
                            if let Some((id, found)) = similar(&lk, kind, name) {
                                shown = Some(format!("{found} (в файле «{}»)", row.category));
                                input.category_id = Some(id);
                                return Ok(input);
                            }
                        }
                        new_cat = Some(NewCategory {
                            kind: kind.to_string(),
                            parent: parent.map(|p| match parent_id {
                                Some(id) => Parent::Existing(id),
                                None => Parent::New(p.to_string()),
                            }),
                            name: name.to_string(),
                        });
                        shown = Some(format!("{} (новая)", row.category));
                        None
                    }
                };
            }
            Ok(input)
        })();
        let input = match checked {
            Ok(mut i) => {
                let category_with_rule =
                    i.category_id
                        .as_ref()
                        .or_else(|| match new_cat.as_ref()?.parent.as_ref()? {
                            Parent::Existing(parent) => Some(parent),
                            Parent::New(_) => None,
                        });
                let category_rule_excludes =
                    category_with_rule.is_some_and(|id| excluded_categories.contains(id));
                if i.kind == "expense"
                    && !is_refund
                    && (spending_exclusion.is_some() || category_rule_excludes)
                {
                    excluded_purchases.insert(out.len());
                }
                cat_keys.push(i.category_id.clone().or_else(|| {
                    new_cat
                        .as_ref()
                        .map(|nc| format!("new:{}", nc.name.to_lowercase()))
                }));
                if let Some(nc) = new_cat.filter(|_| !(is_refund && purchase_key.is_some())) {
                    new_cats.push((out.len(), nc));
                }
                if is_refund {
                    i.kind = "income".into();
                    refunds.push(RefundRow {
                        index: out.len(),
                        deferred: false,
                        budget_date,
                        excluded: c_excluded.filter(|_| purchase_key.is_none()).map(|_| {
                            category_rule_excludes
                                || exclusion == "по покупке"
                                || exclusion == "да (возврат без покупки)"
                        }),
                        purchase_key: purchase_key.clone(),
                    });
                } else if let Some(key) = &purchase_key {
                    if purchase_rows.insert(key.clone(), out.len()).is_some() {
                        return invalid(format!("у двух покупок в файле одинаковый ключ: {key}"));
                    }
                }
                if let Some(s) = shown {
                    row.category = s;
                }
                Some(i)
            }
            Err(e) => {
                cat_keys.push(None);
                row.error = Some(e);
                None
            }
        };
        // Уже есть такая операция (файл загружают второй раз, например
        // выгрузку «Операций»): пропускается. Части разбитого чека — каждая сама по себе.
        if let Some(t) = &input {
            match (is_refund, purchase_key.as_deref()) {
                (true, Some(key)) => {
                    row.duplicate = repeated_keyed_refund(conn, t, key, &mut seen)?
                }
                (false, Some(key)) => {
                    row.duplicate = conn.query_row(
                        "SELECT EXISTS (SELECT 1 FROM transactions WHERE id = ?1)
                             OR EXISTS (SELECT 1 FROM import_keys WHERE source_purchase_key = ?1)",
                        [key],
                        |r| r.get(0),
                    )?;
                    if !row.duplicate {
                        let conflict: bool = conn.query_row(
                            "SELECT EXISTS (SELECT 1 FROM transactions t LEFT JOIN import_keys k ON k.transaction_id = t.id
                             WHERE t.type = 'expense' AND t.account_id = ?1 AND t.date = ?2 AND t.amount = ?3
                               AND coalesce(t.payee, '') = coalesce(?4, '') AND k.source_purchase_key IS NULL)",
                            params![t.account_id, t.date, t.amount, t.payee], |r| r.get(0))?;
                        if conflict {
                            row.error = Some("в бюджете уже есть похожая покупка без этого ключа. Сверьте её перед загрузкой".into());
                        }
                    }
                }
                _ => {
                    row.duplicate =
                        repeat(conn, t, &mut seen)? || repeat_as_debt(conn, &lk, t, &mut seen)?
                }
            }
        }
        let input = match input {
            _ if row.duplicate || row.error.is_some() => None,
            Some(_) if is_refund && exclusion == "да (возврат без покупки)" => {
                row.error = Some("у возврата удалена покупка: для переноса используйте «Все данные» в настройках".into());
                None
            }
            // Перевод с долгом (выдача, платёж) из своей же выгрузки узнаётся выше
            // как записанный; новый так не вносят — иначе разойдётся график долга.
            Some(i)
                if lk.debts.values().any(|(id, _)| {
                    *id == i.account_id || i.to_account_id.as_deref() == Some(id.as_str())
                }) =>
            {
                row.error =
                    Some("операция по долгу: выдачу и платежи вносите в разделе «Долги»".into());
                None
            }
            other => other,
        };
        out.push(Parsed {
            bank_legs: Vec::new(),
            transfer_sides: Vec::new(),
            row,
            input,
            spending_exclusion,
            purchase_key: purchase_key.filter(|_| !is_refund),
            raw_payee: None,
            convert: None,
            repeat_source: None,
            rounding: None,
        });
    }
    if out.is_empty() {
        return invalid("в файле нет строк с операциями");
    }
    // Возврат без покупки (ни в программе, ни выше в файле) не загружается:
    // иначе он стал бы обычным доходом.
    refunds.retain(|refund| {
        let i = refund.index;
        let budget = &refund.budget_date;
        let Some(input) = out[i].input.as_ref() else {
            return false;
        };
        let mut candidates = match &refund.purchase_key {
            Some(key) => purchase_rows.get(key).map_or(0..0, |&idx| idx..idx + 1),
            None => 0..i,
        };
        let in_file = candidates.any(|index| {
            out[index].input.as_ref().is_some_and(|q| {
                q.kind == "expense"
                    && refund.excluded.is_none_or(|excluded| excluded_purchases.contains(&index) == excluded)
                    && if refund.purchase_key.is_some() {
                        lk.currency_by_account.get(&q.account_id) == lk.currency_by_account.get(&input.account_id)
                    } else {
                        cat_keys[index].is_some() && cat_keys[index] == cat_keys[i] && q.payee == input.payee
                    }
                    && q.amount >= input.amount
                    && match budget.as_ref().filter(|_| refund.purchase_key.is_none()) {
                        Some(d) => q.date == *d,
                        None => q.date <= input.date,
                    }
            })
        });
        let found = in_file
            || purchase_for(conn, input, RefundSource::Template(refund))
                    .ok()
                    .flatten()
                    .is_some()
            // Уже загруженный возврат пропущен как повтор — покупка у него есть.
            || out[i].row.duplicate;
        if !found {
            let scope = match refund.excluded {
                Some(true) => "исключённой из расходов ",
                Some(false) => "учтённой в расходах ",
                None => "",
            };
            out[i].row.error = Some(format!(
                "возврат: нет {scope}покупки «{}» в категории «{}» с достаточной суммой — загрузите файл вместе с покупкой",
                input.payee.as_deref().unwrap_or("без получателя"),
                out[i].row.category
            ));
            out[i].input = None;
        }
        found
    });
    // Категории создаются только для строк, которые загрузятся.
    new_cats.retain(|(i, _)| out[*i].input.is_some());
    Ok((
        out,
        Extra {
            categories: new_cats,
            refunds,
            ..Default::default()
        },
    ))
}

/// Строка — повтор уже записанной операции (дата, счёт, тип, сумма, получатель;
/// у перевода и счёт зачисления). N-я одинаковая строка файла — повтор, только
/// если таких операций уже не меньше N: две одинаковые покупки за день остаются.
/// Обычный счёт и должник с одинаковым именем («Иван»): строка выгрузки могла быть
/// выдачей или платежом по долгу. Если такая операция по долгу уже записана — это повтор,
/// а не новый перевод на одноимённый счёт (иначе списание удвоится).
fn repeat_as_debt(
    conn: &Connection,
    lk: &Lookup,
    t: &TxnInput,
    seen: &mut HashMap<String, usize>,
) -> Result<bool> {
    if t.kind != "transfer" {
        return Ok(false);
    }
    let debt_for = |id: &str| -> Option<String> {
        let (name, _) = lk.accounts.iter().find(|(_, (a, _))| a == id)?;
        lk.debts.get(name).map(|(d, _)| d.clone())
    };
    let mut alt = t.clone();
    let mut changed = false;
    if let Some(d) = debt_for(&t.account_id) {
        alt.account_id = d;
        changed = true;
    } else if let Some(d) = t.to_account_id.as_deref().and_then(debt_for) {
        alt.to_account_id = Some(d);
        changed = true;
    }
    Ok(changed && repeat(conn, &alt, seen)?)
}

fn repeat(conn: &Connection, t: &TxnInput, seen: &mut HashMap<String, usize>) -> Result<bool> {
    let key = format!(
        "{}|{}|{}|{}|{}|{}",
        t.date,
        t.account_id,
        t.kind,
        t.amount,
        t.payee.as_deref().unwrap_or(""),
        t.to_account_id.as_deref().unwrap_or("")
    );
    let nth = seen.entry(key).or_insert(0);
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM transactions WHERE date = ?1 AND account_id = ?2 AND type = ?3
           AND abs(amount) = ?4 AND coalesce(payee, '') = coalesce(?5, '')
           AND coalesce(to_account_id, '') = coalesce(?6, '')",
        params![
            t.date,
            t.account_id,
            t.kind,
            t.amount,
            t.payee,
            t.to_account_id
        ],
        |r| r.get(0),
    )?;
    let repeat = n as usize > *nth;
    *nth += 1;
    Ok(repeat)
}

fn repeated_keyed_refund(
    conn: &Connection,
    t: &TxnInput,
    key: &str,
    seen: &mut HashMap<String, usize>,
) -> Result<bool> {
    let group = format!("refund|{key}|{}|{}|{}", t.date, t.account_id, t.amount);
    let matching: i64 = conn.query_row(
        "SELECT COUNT(*) FROM transactions r WHERE r.refund = 1 AND r.date = ?1 AND r.account_id = ?2
           AND r.amount = ?3 AND (r.refund_of = ?4 OR r.refund_of = (
               SELECT transaction_id FROM import_keys WHERE source_purchase_key = ?4))",
        params![t.date, t.account_id, t.amount, key], |r| r.get(0))?;
    let nth = seen.entry(group).or_default();
    *nth += 1;
    Ok(*nth <= matching as usize)
}

pub(crate) enum RefundSource<'a> {
    /// Автоматически связываем возвраты только в пределах одного счёта.
    Statement,
    /// Выгрузка Kazna может явно возвращать деньги на другой счёт.
    Template(&'a RefundRow),
}

/// Покупка, к которой относится возврат: обычный проведённый расход той же
/// категории и получателя, где осталось вернуть не меньше суммы возврата; в дату
/// для бюджета, если она есть, иначе последняя не позже возврата.
pub(crate) fn purchase_for(
    conn: &Connection,
    t: &TxnInput,
    source: RefundSource<'_>,
) -> Result<Option<String>> {
    let (budget, excluded, purchase_key, account) = match source {
        RefundSource::Statement => (None, None, None, Some(&t.account_id)),
        RefundSource::Template(refund) => (
            refund.budget_date.as_deref(),
            refund.excluded,
            refund.purchase_key.as_deref(),
            None,
        ),
    };
    let spending = if excluded.is_some() {
        "AND (p.spending_excluded OR EXISTS (
            SELECT 1 FROM categories c LEFT JOIN categories parent ON parent.id = c.parent_id
            WHERE c.id = p.category_id AND (c.spending_excluded OR parent.spending_excluded)
        )) = ?6"
    } else {
        "AND ?6 IS NULL"
    };
    let exact_purchase = if purchase_key.is_some() {
        "AND (p.id = ?7 OR p.id = (SELECT transaction_id FROM import_keys WHERE source_purchase_key = ?7))
         AND p.date <= ?3"
    } else {
        "AND p.category_id = ?1 AND coalesce(p.payee, '') = coalesce(?2, '')
         AND (CASE WHEN ?4 IS NULL THEN p.date <= ?3 ELSE p.date = ?4 END)
         AND ?7 IS NULL"
    };
    Ok(conn
        .query_row(
            &format!(
                "SELECT p.id FROM transactions p
             WHERE p.type = 'expense' AND p.refund = 0 AND p.status = 'cleared' AND NOT p.unpaired_own_transfer
               AND p.spread_months IS NULL AND p.debt_id IS NULL
               AND (?8 IS NULL OR (SELECT currency_code FROM accounts WHERE id = p.account_id) =
                                  (SELECT currency_code FROM accounts WHERE id = ?8))
               AND (?9 IS NULL OR p.account_id = ?9)
               AND p.amount - coalesce((SELECT sum(r.amount) FROM transactions r
                                        WHERE r.refund_of = p.id), 0) >= ?5
               {spending} {exact_purchase} ORDER BY p.date DESC, p.created_at DESC LIMIT 1"
            ),
            params![
                t.category_id,
                t.payee,
                t.date,
                budget,
                t.amount,
                excluded,
                purchase_key,
                purchase_key.map(|_| &t.account_id),
                account
            ],
            |r| r.get(0),
        )
        .optional()?)
}

/// Записать разобранные строки файла по шаблону или выписки банка (`bank`): операции — через историю
/// импорта, возвраты — возвратами своих покупок (они могли загрузиться этим же
/// файлом). Всё в транзакции вызывающего.
pub(crate) fn save_rows(
    conn: &Connection,
    origin: import_log::Origin,
    file_name: &str,
    bank: Option<&str>,
    parsed: Vec<Parsed>,
    refunds: &Refunds,
    skipped: usize,
) -> Result<import_log::Saved> {
    save_reviewed_rows(
        conn,
        origin,
        file_name,
        bank,
        parsed,
        refunds,
        skipped,
        &BTreeMap::new(),
    )
}

/// Для парного перевода обе строки указывают свои счета, хотя вторая
/// помечена как повтор. Получателя без собственной строки здесь нет.
fn statement_dates(
    conn: &Connection,
    parsed: &[Parsed],
    decisions: &BankImportDecisions,
) -> Result<Vec<import_log::StatementDate>> {
    let mut latest = BTreeMap::<&str, &str>::new();
    for row in parsed.iter().map(|p| &p.row) {
        if row.error.is_some() || matches!(decisions.get(&row.line), Some(BankImportDecision::Skip))
        {
            continue;
        }
        if let Some(id) = row.account_id.as_deref() {
            let date = latest.entry(id).or_default();
            *date = (*date).max(row.date.as_str());
        }
    }
    let mut dates = Vec::new();
    // У пропущенной пары второй счёт мог остаться только в плане.
    let mut exists = conn.prepare_cached("SELECT EXISTS (SELECT 1 FROM accounts WHERE id=?1)")?;
    for (id, date) in latest {
        if exists.query_row([id], |r| r.get::<_, bool>(0))? {
            dates.push(import_log::StatementDate {
                account_id: id.into(),
                date: date.into(),
            });
        }
    }
    Ok(dates)
}

// Номер строки помогает исправить данные в файле. Системные ошибки
// передаём без преобразования, чтобы расчёт распознал код SQLite.
fn row_error(line: usize, error: Error) -> Error {
    match error {
        Error::Validation(_) | Error::InvalidAmount(_) | Error::NotFound(_) => {
            Error::Validation(format!("строка {line}: {error}"))
        }
        _ => error,
    }
}

#[allow(clippy::too_many_arguments)]
fn save_reviewed_rows(
    conn: &Connection,
    origin: import_log::Origin,
    file_name: &str,
    bank: Option<&str>,
    parsed: Vec<Parsed>,
    refunds: &Refunds,
    skipped: usize,
    decisions: &BankImportDecisions,
) -> Result<import_log::Saved> {
    let statement_accounts = if bank.is_some() {
        statement_dates(conn, &parsed, decisions)?
    } else {
        Vec::new()
    };
    let reserved = reserved_sources(&parsed, refunds);
    let mut plain = (Vec::new(), Vec::new());
    let mut lines = Vec::new();
    let mut exclusions = Vec::new();
    let mut purchase_keys = Vec::new();
    let mut transfer_sides = Vec::new();
    let mut unpaired_own = Vec::new();
    let mut back = Vec::new();
    let mut converts = Vec::new();
    let mut matched_transfer_sides = Vec::new();
    let mut legs_by_line = BTreeMap::new();
    let mut owners_by_line = BTreeMap::new();
    let mut statement_ids = Vec::new();
    let mut roundings = BTreeMap::new();
    let mut possible_refunds = HashSet::new();
    for (i, mut p) in parsed.into_iter().enumerate() {
        if let Some(owner @ (OwnerSource::Manual | OwnerSource::Rule)) = p.row.owner_source {
            owners_by_line.insert(p.row.line, owner);
        }
        if p.row.transfer_group.is_none()
            && p.input.as_ref().is_some_and(|t| t.kind == "income")
            && p.bank_legs
                .iter()
                .any(|b| b.signed_amount > 0 && !b.category.is_empty())
        {
            possible_refunds.insert(p.row.line);
        }
        if p.rounding.is_some() || !p.bank_legs.is_empty() {
            if let Some(rounding) = p.rounding {
                roundings.insert(p.row.line, rounding);
            }
            legs_by_line.insert(p.row.line, p.bank_legs);
            if let Some((_, id)) = p.repeat_source {
                // Точное совпадение с уже записанным вручную переводом впервые
                // получает исходные описания строк на обеих известных сторонах.
                if p.row.kind == "Перевод" && !p.transfer_sides.is_empty() {
                    matched_transfer_sides.push((
                        p.row.line,
                        id.clone(),
                        std::mem::take(&mut p.transfer_sides),
                    ));
                }
                statement_ids.push((p.row.line, id));
            }
        }
        let Some(input) = p.input else { continue };
        if let Some(c) = p.convert {
            converts.push((p.row.line, c, input, p.transfer_sides));
            continue;
        }
        match refunds.iter().find(|r| r.index == i) {
            Some(refund) => back.push((p.row.line, input, refund, p.raw_payee)),
            None => {
                plain.0.push(input);
                plain.1.push(p.raw_payee);
                transfer_sides.push(p.transfer_sides);
                unpaired_own.push(p.row.unpaired_own_transfer);
                exclusions.push(p.spending_exclusion);
                purchase_keys.push(p.purchase_key);
                lines.push(p.row.line);
            }
        }
    }
    let mut saved = import_log::save_entries(
        conn,
        origin,
        file_name,
        bank,
        import_log::ImportEntries {
            inputs: &plain.0,
            raws: &plain.1,
            transfer_sides: &transfer_sides,
            unpaired_own: &unpaired_own,
            exclusions: &exclusions,
            purchase_keys: &purchase_keys,
            skipped,
            reserved: &reserved,
            review: Some(import_log::BankReview {
                lines: &lines,
                decisions,
            }),
        },
    )?;
    for (line, id, sides) in matched_transfer_sides {
        if let Some(leg) = legs_by_line.get(&line).and_then(|legs| legs.first()) {
            import_log::save_transfer_sides(
                conn,
                &saved.import_id,
                &id,
                &leg.date,
                leg.signed_amount.abs(),
                &sides,
            )?;
        }
    }
    statement_ids.append(&mut saved.statement_ids);
    let has_purchase_leg = legs_by_line.values().flatten().any(|b| b.signed_amount < 0);
    // Сохраняем исходные реквизиты покупок до поиска возвратов в этом же файле.
    for (line, id) in &statement_ids {
        for leg in legs_by_line.remove(line).into_iter().flatten() {
            crate::bank_analytics::save_leg(conn, id, &leg, &saved.import_id)?;
            saved.analytics_rows += usize::from(leg.in_analytics.is_some());
        }
        if let Some(source) = owners_by_line.get(line) {
            // Сторона, привязанная к ранее введённой операции, не новая.
            // Даже «Другой человек» требует отдельной отметки об ответе.
            conn.execute(
                "INSERT INTO transfer_decisions(transaction_id,account_id,by_rule)
                 SELECT id,account_id,?3 FROM transactions WHERE id=?1 AND import_id=?2",
                params![id, saved.import_id, *source == OwnerSource::Rule],
            )?;
        }
    }
    let refund_count = back.len();
    for (line, t, refund, raw) in back {
        let budget = refund.budget_date.as_deref();
        let id = if refund.deferred {
            // Не отдаём возможный возврат обычному подбору ручных доходов.
            crate::transactions::create(conn, &t)?
        } else {
            let of = if bank == Some(bank_import::Bank::Tbank.title()) {
                let leg = legs_by_line
                    .get(&line)
                    .and_then(|legs| legs.first())
                    .ok_or_else(|| {
                        Error::Validation(format!("строка {line}: нет данных возврата"))
                    })?;
                bank_import::late_refunds::Source {
                    account: &t.account_id,
                    payee: raw.as_deref().unwrap_or_default(),
                    amount: t.amount,
                    date: &t.date,
                    stamp: leg.source_stamp.as_deref(),
                    category: &leg.category,
                }
                .purchases(conn, "")?
                .into_iter()
                .next()
                .map(|p| p.id)
            } else if bank.is_some() {
                purchase_for(conn, &t, RefundSource::Statement)?
            } else {
                purchase_for(conn, &t, RefundSource::Template(refund))?
            }
            .ok_or_else(|| Error::Validation(format!("строка {line}: возврат без покупки")))?;
            crate::refunds::create(
                conn,
                &crate::refunds::RefundInput {
                    of,
                    date: t.date.clone(),
                    account_id: Some(t.account_id.clone()),
                    amount: t.amount,
                    in_purchase_month: budget.is_some(),
                    note: t.note.clone(),
                },
            )
            .map_err(|e| row_error(line, e))?
        };
        conn.execute(
            "UPDATE transactions SET import_id = ?2 WHERE id = ?1",
            params![id, saved.import_id],
        )?;
        if bank.is_some() {
            conn.execute(
                "INSERT INTO import_keys(transaction_id,account_id,kind,bank_date,bank_amount,bank_payee)
                 VALUES (?1,?2,'income',?3,?4,coalesce(?5,''))",
                params![id,t.account_id,t.date,t.amount,raw],
            )?;
        }
        statement_ids.push((line, id));
        saved.added += 1;
    }
    if refund_count > 0 {
        conn.execute(
            "UPDATE import_batches SET added = added + ?2 WHERE id = ?1",
            params![saved.import_id, refund_count as i64],
        )?;
    }
    // Свежая выписка: записанная расходом или доходом строка — перевод своих денег.
    for (line, (id, absorb), t, sides) in converts {
        let date = t.date.clone();
        let amount = t.amount;
        import_log::convert_to_transfer(conn, &saved.import_id, &id, t, absorb.as_deref())
            .map_err(|e| row_error(line, e))?;
        import_log::save_transfer_sides(conn, &saved.import_id, &id, &date, amount, &sides)?;
        statement_ids.push((line, id));
        saved.converted += 1;
    }
    let mut rounding_count = 0;
    for (line, id) in statement_ids {
        if let Some(rounding) = roundings.remove(&line) {
            bank_import::roundings::save(conn, rounding, &id, &saved.import_id)?;
            rounding_count += 1;
        }
        for leg in legs_by_line.remove(&line).into_iter().flatten() {
            crate::bank_analytics::save_leg(conn, &id, &leg, &saved.import_id)?;
            saved.analytics_rows += usize::from(leg.in_analytics.is_some());
        }
        if possible_refunds.contains(&line) {
            bank_import::late_refunds::remember(conn, &id)?;
        }
    }
    if bank == Some(bank_import::Bank::Tbank.title()) && (saved.added > 0 || has_purchase_leg) {
        saved.matched_refunds = bank_import::late_refunds::reconcile(conn, Some(&saved.import_id))?;
        if saved.suggested > 0 {
            saved.suggested = import_log::pending_count(conn, &saved.import_id)?;
        }
    }
    if rounding_count > 0 {
        conn.execute(
            "UPDATE import_batches SET added=added+?2 WHERE id=?1",
            params![saved.import_id, rounding_count as i64],
        )?;
        saved.added += rounding_count;
    }
    saved.statement_accounts = statement_accounts;
    Ok(saved)
}

/// Узнанная выписка банка и её операции.
type Statement = (bank_import::Bank, Vec<bank_import::Op>);

/// Строки, их новые категории (только CSV по шаблону) и выписка банка.
type Parsed3 = (Vec<Parsed>, Extra, Option<Statement>);

/// Выписка банка или CSV по шаблону. В базу ничего не пишет.
fn parse_any(
    conn: &Connection,
    path: &Path,
    account_id: Option<&str>,
    self_id: Option<&str>,
    overrides: &TransferOverrides,
    restore: bool,
) -> Result<Parsed3> {
    let bytes = if fs::metadata(path)?.len() <= bank_import::MAX_FILE {
        fs::read(path)?
    } else {
        Vec::new()
    };
    if let Some((bank, ops)) = if bytes.is_empty() {
        None
    } else {
        bank_import::read_bytes(path, &bytes)?
    } {
        if restore && bank != bank_import::Bank::Tbank {
            return invalid("восстановление счетов относится к выписке Т-Банка");
        }
        if ops.is_empty() {
            return invalid("в выписке нет проведённых операций");
        }
        let (mut parsed, extra) = bank_import::parse_with_transfers(
            conn, bank, &ops, account_id, self_id, overrides, restore,
        )?;
        repeat_choice::identify(conn, &mut parsed, &bytes)?;
        return Ok((parsed, extra, Some((bank, ops))));
    }
    if restore || !overrides.is_empty() {
        return invalid("выбор своих переводов относится к банковской выписке");
    }
    let is_csv = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if !is_csv && !is_book(path) {
        return invalid("файл не похож на выписку Сбера (PDF) или Т-Банка (CSV, Excel)");
    }
    let (parsed, extra) = parse_full(conn, path)?;
    Ok((parsed, extra, None))
}

/// Предпросмотр: каждая строка с ошибкой или без. Для выписки банка
/// `account_id` — выбранный счёт (без него — запомненный).
pub fn preview(conn: &Connection, path: &Path, account_id: Option<&str>) -> Result<Preview> {
    preview_with(conn, path, account_id, None)
}

/// Предпросмотр с выбранным вторым счётом для переводов «Между своими
/// счетами» (`self_id`: `None` — авто, `Some("")` — одиночные записать как доход/расход).
pub fn preview_with(
    conn: &Connection,
    path: &Path,
    account_id: Option<&str>,
    self_id: Option<&str>,
) -> Result<Preview> {
    preview_with_transfers(conn, path, account_id, self_id, &BTreeMap::new())
}

pub fn preview_with_transfers(
    conn: &Connection,
    path: &Path,
    account_id: Option<&str>,
    self_id: Option<&str>,
    overrides: &TransferOverrides,
) -> Result<Preview> {
    preview_with_recovery(conn, path, account_id, self_id, overrides, false)
}

pub fn preview_with_recovery(
    conn: &Connection,
    path: &Path,
    account_id: Option<&str>,
    self_id: Option<&str>,
    overrides: &TransferOverrides,
    restore: bool,
) -> Result<Preview> {
    preview_parsed(
        conn,
        parse_any(conn, path, account_id, self_id, overrides, restore)?,
        account_id,
        self_id,
    )
}

fn preview_parsed(
    conn: &Connection,
    data: Parsed3,
    account_id: Option<&str>,
    self_id: Option<&str>,
) -> Result<Preview> {
    describe_plan(conn, &data, account_id, self_id)
}

fn describe_plan(
    conn: &Connection,
    (parsed, extra, bank): &Parsed3,
    account_id: Option<&str>,
    self_id: Option<&str>,
) -> Result<Preview> {
    let errors = parsed.iter().filter(|p| p.row.error.is_some()).count();
    let duplicates = parsed.iter().filter(|p| p.row.duplicate).count();
    // Возвраты пишутся возвратами своих покупок и с ручными записями не связываются.
    let is_refund = |i: usize| extra.refunds.iter().any(|r| r.index == i);
    let to_transfers = parsed.iter().filter(|p| p.convert.is_some()).count();
    let inputs: Vec<TxnInput> = parsed
        .iter()
        .enumerate()
        .filter(|(i, p)| !is_refund(*i) && p.convert.is_none())
        .filter_map(|(_, p)| p.input.clone())
        .collect();
    let reserved = reserved_sources(parsed, &extra.refunds);
    let unpaired_own: Vec<_> = parsed
        .iter()
        .enumerate()
        .filter(|(i, p)| p.input.is_some() && p.convert.is_none() && !is_refund(*i))
        .map(|(_, p)| p.row.unpaired_own_transfer)
        .collect();
    let mut marks =
        import_log::marks(conn, bank.is_some(), &inputs, &reserved, &unpaired_own)?.into_iter();
    let (mut linked, mut doubtful) = (0, 0);
    let mut matches = std::collections::BTreeMap::new();
    let mut rows: Vec<Row> = parsed.iter().map(|p| p.row.clone()).collect();
    for (i, _) in parsed
        .iter()
        .enumerate()
        .filter(|(i, p)| p.input.is_some() && p.convert.is_none() && !is_refund(*i))
    {
        let row = &mut rows[i];
        match marks.next() {
            Some(import_log::Mark::Link(what, record)) => {
                row.linked_to = Some(what);
                matches.insert(row.line, vec![*record]);
                linked += 1;
            }
            Some(import_log::Mark::Doubt(n, records)) => {
                row.maybe = n;
                matches.insert(row.line, records);
                doubtful += 1;
            }
            _ => {}
        }
    }
    let account_id = match bank {
        Some((b, _)) => account_id
            .map(str::to_string)
            .or_else(|| bank_import::remembered(conn).ok()?.get(b.key()).cloned()),
        None => None,
    };
    let (self_transfers, self_account_id) = match bank {
        Some(_) => (
            parsed
                .iter()
                .filter(|p| p.row.transfer_group.is_some_and(|group| group != "other"))
                .count(),
            self_id.filter(|id| !id.is_empty()).map(str::to_owned),
        ),
        None => (0, None),
    };
    let mut restore_lines: BTreeMap<_, Vec<usize>> = extra
        .accounts_to_restore
        .iter()
        .map(|a| (a.id.as_str(), Vec::new()))
        .collect();
    let mut rounding_targets = BTreeMap::new();
    if !restore_lines.is_empty() {
        for (p, row) in parsed.iter().zip(&rows) {
            if let Some(rounding) = &p.rounding {
                if let Some(lines) = restore_lines.get_mut(rounding.target.as_str()) {
                    lines.push(row.line);
                    rounding_targets.insert(row.line, rounding.target.clone());
                }
            }
            if let Some(t) = p.input.as_ref().filter(|_| row.linked_to.is_none()) {
                for id in std::iter::once(t.account_id.as_str()).chain(t.to_account_id.as_deref()) {
                    if let Some(lines) = restore_lines.get_mut(id) {
                        lines.push(row.line);
                    }
                }
            }
        }
    }
    let mut preview = Preview {
        planned_accounts: extra.planned_accounts.clone(),
        rounding_targets,
        accounts_to_restore: extra
            .accounts_to_restore
            .iter()
            .filter_map(|account| {
                let lines = restore_lines.remove(account.id.as_str())?;
                (!lines.is_empty()).then(|| AccountToRestore {
                    account: account.clone(),
                    lines,
                })
            })
            .collect(),
        account_issues: extra.account_issues.clone(),
        needs_fallback_account: extra.needs_fallback_account,
        analytics_rows: parsed
            .iter()
            .flat_map(|r| &r.bank_legs)
            .filter(|l| l.in_analytics.is_some())
            .count(),
        matches,
        bank_plan_digest: None,
        valid: parsed.iter().filter(|p| p.input.is_some()).count() - linked - to_transfers,
        to_transfers,
        roundings: parsed.iter().filter(|p| p.rounding.is_some()).count(),
        errors,
        duplicates,
        linked,
        doubtful,
        bank: bank.as_ref().map(|(b, _)| b.title().to_string()),
        account_id,
        self_transfers,
        needs_transfer_choice: false,
        self_account_id,
        rows,
    };
    if bank.is_some() {
        let destinations: Vec<_> = parsed
            .iter()
            .map(|p| {
                (
                    &p.convert,
                    &p.rounding,
                    p.row
                        .time_conflict
                        .as_ref()
                        .map(|c| (&c.sources, &c.fingerprint)),
                    p.input.as_ref().map(|t| {
                        (
                            &t.account_id,
                            &t.to_account_id,
                            &t.category_id,
                            t.amount,
                            t.to_amount,
                        )
                    }),
                )
            })
            .collect();
        let legs: Vec<_> = parsed.iter().map(|p| &p.bank_legs).collect();
        let bytes = serde_json::to_vec(&(&preview, destinations, legs))
            .map_err(|_| Error::Validation("не удалось проверить план импорта".into()))?;
        preview.bank_plan_digest = Some(format!("{:x}", Sha256::digest(bytes)));
    }
    Ok(preview)
}

/// Загрузить правильные строки одной транзакцией. Без `skip_errors` файл с
/// ошибками не загружается вовсе; уже загруженные раньше строки выписки
/// пропускаются, а строки, похожие на записанные вручную, связываются с ними
/// (см. [`import_log`]). Импорт попадает в историю. Выбранный для выписки счёт
/// запоминается.
pub fn import(
    conn: &mut Connection,
    path: &Path,
    skip_errors: bool,
    account_id: Option<&str>,
) -> Result<import_log::Saved> {
    import_with(conn, path, skip_errors, account_id, None)
}

/// Загрузка с выбранным вторым счётом для переводов себе (см. [`preview_with`]);
/// выбор запоминается для следующих выписок этого банка.
pub fn import_with(
    conn: &mut Connection,
    path: &Path,
    skip_errors: bool,
    account_id: Option<&str>,
    self_id: Option<&str>,
) -> Result<import_log::Saved> {
    import_with_review(conn, path, skip_errors, account_id, self_id, None)
}

pub fn import_with_review(
    conn: &mut Connection,
    path: &Path,
    skip_errors: bool,
    account_id: Option<&str>,
    self_id: Option<&str>,
    expected_plan: Option<&str>,
) -> Result<import_log::Saved> {
    import_with_decisions(
        conn,
        path,
        skip_errors,
        account_id,
        self_id,
        expected_plan,
        &BTreeMap::new(),
    )
}

pub fn import_with_decisions(
    conn: &mut Connection,
    path: &Path,
    skip_errors: bool,
    account_id: Option<&str>,
    self_id: Option<&str>,
    expected_plan: Option<&str>,
    decisions: &BankImportDecisions,
) -> Result<import_log::Saved> {
    import_reviewed(
        conn,
        path,
        skip_errors,
        account_id,
        self_id,
        BankReview {
            expected_plan,
            decisions,
            overrides: &BTreeMap::new(),
            restore_archived_accounts: false,
        },
    )
}

pub struct BankReview<'a> {
    pub restore_archived_accounts: bool,
    pub expected_plan: Option<&'a str>,
    pub decisions: &'a BankImportDecisions,
    pub overrides: &'a TransferOverrides,
}

pub fn import_reviewed(
    conn: &mut Connection,
    path: &Path,
    skip_errors: bool,
    account_id: Option<&str>,
    self_id: Option<&str>,
    review: BankReview<'_>,
) -> Result<import_log::Saved> {
    import_confirmed(conn, path, skip_errors, account_id, self_id, review, None)
}

pub fn import_confirmed(
    conn: &mut Connection,
    path: &Path,
    skip_errors: bool,
    account_id: Option<&str>,
    self_id: Option<&str>,
    review: BankReview<'_>,
    approval: Option<&str>,
) -> Result<import_log::Saved> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let data = reviewed_file(&tx, path, account_id, self_id, &review)?;
    let guard = crate::reconciliation::edits::ImportGuard::read(&tx)?;
    let choices = repeat_choice::resolve(&tx, &data.0, review.decisions)?;
    let result = apply_parsed(&tx, path, skip_errors, data, account_id, self_id, &choices)?;
    guard.check(&tx, review.expected_plan, approval)?;
    tx.commit()?;
    Ok(result)
}

/// Снимок для расчёта и запись используют одинаковый разбор файла и контроль плана.
fn reviewed_file(
    conn: &Connection,
    path: &Path,
    account_id: Option<&str>,
    self_id: Option<&str>,
    review: &BankReview<'_>,
) -> Result<Parsed3> {
    let BankReview {
        restore_archived_accounts,
        expected_plan,
        decisions,
        overrides,
    } = *review;
    let mut data = parse_any(
        conn,
        path,
        account_id,
        self_id,
        overrides,
        restore_archived_accounts,
    )?;
    if let Some(expected) = expected_plan {
        let review = describe_plan(conn, &data, account_id, self_id)?;
        if review.bank_plan_digest.as_deref() != Some(expected) {
            return invalid("совпадения или настройки импорта изменились. Проверьте выписку снова");
        }
        data.1.accounts_to_restore = review
            .accounts_to_restore
            .into_iter()
            .filter(|a| {
                a.lines.iter().any(|line| match decisions.get(line) {
                    Some(BankImportDecision::Skip | BankImportDecision::RememberSkip) => false,
                    Some(BankImportDecision::Link { .. }) => {
                        review.rounding_targets.get(line) == Some(&a.account.id)
                    }
                    _ => true,
                })
            })
            .map(|a| a.account)
            .collect();
    } else if restore_archived_accounts || !decisions.is_empty() || !overrides.is_empty() {
        return invalid("сначала проверьте выписку в предпросмотре");
    }
    Ok(data)
}

fn import_parsed(
    conn: &mut Connection,
    path: &Path,
    skip_errors: bool,
    data: Parsed3,
    account_id: Option<&str>,
    self_id: Option<&str>,
) -> Result<import_log::Saved> {
    let tx = conn.transaction()?;
    let result = apply_parsed(
        &tx,
        path,
        skip_errors,
        data,
        account_id,
        self_id,
        &BTreeMap::new(),
    )?;
    tx.commit()?;
    Ok(result)
}

fn apply_parsed(
    conn: &Connection,
    path: &Path,
    skip_errors: bool,
    (mut parsed, mut extra, bank): Parsed3,
    account_id: Option<&str>,
    self_id: Option<&str>,
    decisions: &BankImportDecisions,
) -> Result<import_log::Saved> {
    let errors = parsed.iter().filter(|p| p.row.error.is_some()).count();
    if errors > 0 && !skip_errors {
        return invalid(format!(
            "в файле строк с ошибками: {errors}; исправьте их или загрузите только правильные"
        ));
    }
    // Не меняем даже временно счета и категории, пока не решены все
    // расхождения времени и описания. Это важно и при загрузке «без строк с ошибками».
    if parsed.iter().any(|p| {
        p.row.time_conflict.is_some()
            && !matches!(
                decisions.get(&p.row.line),
                Some(BankImportDecision::Add | BankImportDecision::Skip)
            )
    }) {
        return invalid(crate::import_log::BANK_REVIEW_REQUIRED);
    }
    // Если после ручного ответа в выписке остались только повторы, не
    // создаём новую историю импорта и не переписываем исходное время.
    let skipped_conflicts = parsed
        .iter()
        .filter(|p| {
            p.row.time_conflict.is_some()
                && matches!(decisions.get(&p.row.line), Some(BankImportDecision::Skip))
        })
        .count();
    // Повтор актуальной аналитической выписки уже целиком учтён.
    // Обычные CSV сохраняют прежний журнал явных попыток загрузки.
    if bank
        .as_ref()
        .is_some_and(|(_, ops)| ops.iter().any(|op| op.in_analytics.is_some()))
        && parsed.iter().all(|p| {
            (p.input.is_none()
                && p.rounding.is_none()
                && p.bank_legs.is_empty()
                && (p.row.duplicate || p.row.error.is_some()))
                || (p.row.time_conflict.is_some()
                    && matches!(decisions.get(&p.row.line), Some(BankImportDecision::Skip)))
        })
        && decisions.len() == skipped_conflicts
    {
        return Ok(import_log::Saved {
            statement_accounts: statement_dates(conn, &parsed, decisions)?,
            ..Default::default()
        });
    }
    let saves_operation = |row: &Parsed| {
        !matches!(
            decisions.get(&row.row.line),
            Some(BankImportDecision::Skip | BankImportDecision::Link { .. })
        )
    };
    extra
        .categories
        .retain(|(i, _)| saves_operation(&parsed[*i]));
    if !decisions.is_empty() {
        let mut used: HashSet<&str> = parsed
            .iter()
            .filter(|p| saves_operation(p))
            .filter_map(|p| p.input.as_ref())
            .flat_map(|t| std::iter::once(t.account_id.as_str()).chain(t.to_account_id.as_deref()))
            .collect();
        used.extend(
            parsed
                .iter()
                .filter(|p| !matches!(decisions.get(&p.row.line), Some(BankImportDecision::Skip)))
                .filter_map(|p| p.rounding.as_ref().map(|r| r.target.as_str())),
        );
        extra
            .planned_accounts
            .retain(|account| used.contains(account.id.as_str()));
    }
    let restored = extra.accounts_to_restore.len();
    for a in &extra.accounts_to_restore {
        crate::accounts::set_archived(conn, &a.id, false)?;
    }
    bank_import::create_accounts(conn, &extra.planned_accounts)?;
    create_categories(conn, &mut parsed, &extra.categories)?;
    if let Some((bank, ops)) = &bank {
        bank_import::remember(conn, *bank, ops, &parsed, account_id)?;
    }
    let skipped = parsed.iter().filter(|p| p.row.duplicate).count();
    let complete = extra.all_movements_valid(&parsed)
        && !decisions
            .values()
            .any(|d| matches!(d, BankImportDecision::Skip));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut saved = save_reviewed_rows(
        conn,
        import_log::Origin::Manual,
        &name,
        bank.as_ref().map(|(b, _)| b.title()),
        parsed,
        &extra.refunds,
        skipped,
        decisions,
    )?;
    if let (Some((bank, _)), Some(id)) = (&bank, self_id) {
        bank_import::remember_self(conn, *bank, Some(id).filter(|id| !id.is_empty()))?;
    }
    saved.restored_accounts = restored;
    crate::reconciliation::record_import(conn, &saved, &extra.planned_accounts, complete)?;
    Ok(saved)
}

/// Шаблон CSV: заголовок и две строки-примера.
pub fn write_template(path: &Path) -> Result<()> {
    use crate::export::Cell::{Date, Empty, Money, Text};
    let mut sheet = Sheet {
        name: "Шаблон".into(),
        headers: TXN_HEADERS.iter().map(|h| h.to_string()).collect(),
        rows: Vec::new(),
    };
    let t = |s: &str| Text(s.into());
    sheet.rows.push(vec![
        Date("2026-10-05".into()),
        t("Расход"),
        t("Карта"),
        t("Питание"),
        t("Пятёрочка"),
        Empty,
        Money(-234_050, 2),
        t("RUB"),
        Empty,
        Empty,
        Empty,
    ]);
    sheet.rows.push(vec![
        Date("2026-10-10".into()),
        t("Доход"),
        t("Карта"),
        t("Заработная плата"),
        Empty,
        Empty,
        Money(8_500_000, 2),
        t("RUB"),
        Empty,
        Empty,
        Empty,
    ]);
    sheet.rows.push(vec![
        Date("2026-10-11".into()),
        t("Перевод"),
        t("Карта"),
        Empty,
        Empty,
        t("в копилку"),
        Money(1_000_000, 2),
        t("RUB"),
        Empty,
        t("Наличные"),
        Empty,
    ]);
    write_csv(path, &sheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, tests::input};
    use crate::categories;
    use crate::export::{transactions_sheet, write_one};
    use crate::storage::Storage;
    use crate::transactions::Filter;

    fn setup() -> Storage {
        seed_import_accounts(Storage::open_in_memory().unwrap())
    }

    fn seed_import_accounts(db: Storage) -> Storage {
        categories::seed_defaults(db.conn()).unwrap();
        accounts::create(db.conn(), &input("Карта", "debit", "RUB", 0)).unwrap();
        accounts::create(db.conn(), &input("Наличные", "cash", "RUB", 0)).unwrap();
        db
    }

    fn file(dir: &tempfile::TempDir, name: &str, text: &str) -> std::path::PathBuf {
        let p = dir.path().join(name);
        fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn spending_exclusion_moves_with_exported_expenses_and_refunds() {
        let dir = tempfile::tempdir().unwrap();
        let src = file(
            &dir,
            "Исходные.csv",
            "Дата;Тип;Счёт;Сумма;Категория;Получатель;Не учитывать в расходах\n\
             01.10.2026;Расход;Карта;100;Питание;Маркет;Да\n\
             02.10.2026;Возврат;Карта;25;Питание;Маркет;По покупке\n\
             03.10.2026;Расход;Карта;6;Общепит;Кафе;\n",
        );
        let mut first = setup();
        assert_eq!(
            import(first.conn_mut(), &src, false, None).unwrap().added,
            3
        );
        let sheet = transactions_sheet(first.conn(), &Filter::default()).unwrap();
        assert_eq!(sheet.headers[12], crate::export::SPENDING_EXCLUSION_HEADER);
        for ext in ["csv", "xlsx"] {
            let out = dir.path().join(format!("Операции.{ext}"));
            write_one(&out, &sheet).unwrap();
            let mut fresh = setup();
            assert_eq!(
                import(fresh.conn_mut(), &out, false, None).unwrap().added,
                3
            );
            assert_eq!(
                import(fresh.conn_mut(), &out, false, None).unwrap().added,
                0
            );
            let c = fresh.conn();
            let totals = crate::transactions::sum_filter(c, &Filter::default()).unwrap();
            assert_eq!((totals.count, totals.expense, totals.income), (3, 600, 0));
            let card = accounts::list(c, false)
                .unwrap()
                .into_iter()
                .find(|a| a.name == "Карта")
                .unwrap();
            assert_eq!(accounts::balance(c, &card.id, None).unwrap(), -8_100);
        }
    }

    #[test]
    fn marked_refunds_match_the_right_purchase_in_both_directions() {
        let dir = tempfile::tempdir().unwrap();
        for refund_is_excluded in [false, true] {
            let mut source = setup();
            let (first_flag, second_flag, refund_flag) = if refund_is_excluded {
                ("Да", "", "По покупке")
            } else {
                ("", "Да", "")
            };
            let source_file = file(
                &dir,
                "Покупки.csv",
                &format!(
                    "Дата;Тип;Счёт;Сумма;Категория;Получатель;Не учитывать в расходах\n\
                 01.10.2026;Расход;Карта;100;Питание;Маркет;{first_flag}\n\
                 02.10.2026;Расход;Карта;200;Питание;Маркет;{second_flag}\n\
                 03.10.2026;Возврат;Карта;25;Питание;Маркет;{refund_flag}\n"
                ),
            );
            assert_eq!(
                import(source.conn_mut(), &source_file, false, None)
                    .unwrap()
                    .added,
                3
            );
            let sheet = transactions_sheet(source.conn(), &Filter::default()).unwrap();
            let expected_expense = if refund_is_excluded { 20_000 } else { 7_500 };
            for ext in ["csv", "xlsx"] {
                let out = dir.path().join(format!("С возвратом.{ext}"));
                write_one(&out, &sheet).unwrap();
                let mut dest = setup();
                assert_eq!(preview(dest.conn(), &out, None).unwrap().errors, 0);
                assert_eq!(import(dest.conn_mut(), &out, false, None).unwrap().added, 3);
                assert_eq!(import(dest.conn_mut(), &out, false, None).unwrap().added, 0);
                let total =
                    crate::transactions::sum_filter(dest.conn(), &Filter::default()).unwrap();
                assert_eq!((total.count, total.expense), (3, expected_expense));
                let purchase_date: String = dest.conn().query_row(
                    "SELECT p.date FROM transactions r JOIN transactions p ON p.id = r.refund_of",
                    [], |r| r.get(0)
                ).unwrap();
                assert_eq!(purchase_date, "2026-10-01");
            }
            let mismatched = file(
                &dir,
                "Другая покупка.csv",
                &format!(
                    "Дата;Тип;Счёт;Сумма;Категория;Получатель;Не учитывать в расходах\n\
                 02.10.2026;Расход;Карта;200;Питание;Маркет;{second_flag}\n\
                 03.10.2026;Возврат;Карта;25;Питание;Маркет;{refund_flag}\n"
                ),
            );
            let mut dest = setup();
            assert_eq!(preview(dest.conn(), &mismatched, None).unwrap().errors, 1);
            assert!(import(dest.conn_mut(), &mismatched, false, None).is_err());
            assert_eq!(
                crate::transactions::sum_filter(dest.conn(), &Filter::default())
                    .unwrap()
                    .count,
                0
            );
        }
    }

    #[test]
    fn exact_refund_key_survives_sorting_matching_rules_and_later_toggles() {
        let dir = tempfile::tempdir().unwrap();
        for excluded_at_source in [false, true] {
            let mark = if excluded_at_source { "Да" } else { "" };
            let refund = if excluded_at_source {
                "По покупке"
            } else {
                ""
            };
            let file_path = file(
                &dir,
                "Связи.csv",
                &format!(
                "Дата;Тип;Счёт;Сумма;Категория;Получатель;Не учитывать в расходах;Ключ покупки\n\
                 01.10.2026;Расход;Карта;100;Питание;Маркет;{mark};first\n\
                 02.10.2026;Расход;Карта;200;Питание;Маркет;{mark};second\n\
                 03.10.2026;Возврат;Карта;25;Питание;Маркет;{refund};first\n\
                 04.10.2026;Расход;Карта;40;Такси;Поездка;Да;\n"
            ),
            );
            let mut source = setup();
            assert_eq!(
                import(source.conn_mut(), &file_path, false, None)
                    .unwrap()
                    .added,
                4
            );
            let mut sheet = transactions_sheet(source.conn(), &Filter::default()).unwrap();
            sheet.rows.reverse();
            for ext in ["csv", "xlsx"] {
                let path = dir.path().join(format!("Связи после сортировки.{ext}"));
                write_one(&path, &sheet).unwrap();
                let mut dest = setup();
                let c = dest.conn();
                let category = categories::list(c, false)
                    .unwrap()
                    .into_iter()
                    .find(|c| c.kind == "expense" && c.name == "Питание")
                    .unwrap()
                    .id;
                categories::set_spending_excluded(c, &category, !excluded_at_source).unwrap();
                assert_eq!(preview(c, &path, None).unwrap().errors, 0);
                assert_eq!(
                    import(dest.conn_mut(), &path, false, None).unwrap().added,
                    4
                );
                assert_eq!(
                    import(dest.conn_mut(), &path, false, None).unwrap().added,
                    0
                );
                let c = dest.conn();
                let (buy, date): (String, String) = c.query_row(
                    "SELECT p.id, p.date FROM transactions r JOIN transactions p ON p.id = r.refund_of",
                    [], |r| Ok((r.get(0)?, r.get(1)?))
                ).unwrap();
                assert_eq!(date, "2026-10-01");
                categories::set_spending_excluded(c, &category, false).unwrap();
                crate::transactions::set_spending_excluded(c, &buy, !excluded_at_source).unwrap();
                let s = crate::transactions::sum_filter(c, &Filter::default()).unwrap();
                assert_eq!(
                    (s.count, s.expense),
                    (4, if excluded_at_source { 7_500 } else { 20_000 })
                );
                c.execute(
                    "UPDATE transactions SET amount = 15000, date = '2026-09-29', payee = 'Другой получатель',
                         category_id = (SELECT id FROM categories WHERE name = 'Такси' LIMIT 1) WHERE id = ?1",
                    [&buy],
                )
                .unwrap();
                let mut extended = sheet.clone();
                let mut next = sheet.rows[0].clone(); // поездка 4 октября, после сортировки первая
                next[0] = crate::export::Cell::Date("2026-10-05".into());
                extended.rows.push(next);
                let mut later_refund = sheet.rows[1].clone();
                later_refund[0] = crate::export::Cell::Date("2026-10-06".into());
                later_refund[6] = crate::export::Cell::Money(1_000, 2);
                extended.rows.push(later_refund);
                write_one(&path, &extended).unwrap();
                assert_eq!(preview(dest.conn(), &path, None).unwrap().duplicates, 4);
                assert_eq!(
                    import(dest.conn_mut(), &path, false, None).unwrap().added,
                    2
                );
                let edited = crate::transactions::get(dest.conn(), &buy).unwrap();
                let mapped: (String, String, String) = dest.conn().query_row(
                    "SELECT refund_of, payee, category_id FROM transactions WHERE refund = 1 AND amount = 1000",
                    [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                ).unwrap();
                assert_eq!(
                    mapped,
                    (
                        buy.clone(),
                        "Другой получатель".into(),
                        edited.category_id.clone().unwrap()
                    )
                );
                assert_eq!(
                    (edited.amount, edited.date.as_str()),
                    (15_000, "2026-09-29")
                );
            }
        }
    }

    #[test]
    fn repeated_purchase_keys_and_ambiguous_manual_candidates_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let header =
            "Дата;Тип;Счёт;Сумма;Категория;Получатель;Не учитывать в расходах;Ключ покупки\n";
        let buy = "01.10.2026;Расход;Карта;100;Питание;Маркет;Да;first\n";
        let path = file(&dir, "Дубли ключа.csv", &format!("{header}{buy}{buy}"));
        let mut db = setup();
        assert!(import(db.conn_mut(), &path, true, None).is_err());
        assert!(crate::transactions::list_all(db.conn(), &Filter::default())
            .unwrap()
            .is_empty());
        let unkeyed = file(
            &dir,
            "Без ключа.csv",
            &format!("{header}{}", buy.replace(";first", ";")),
        );
        assert_eq!(
            import(db.conn_mut(), &unkeyed, false, None).unwrap().added,
            1
        );
        let keyed = file(&dir, "С ключом.csv", &format!("{header}{buy}"));
        let p = preview(db.conn(), &keyed, None).unwrap();
        assert_eq!(p.errors, 1);
        assert!(p.rows[0]
            .error
            .as_ref()
            .unwrap()
            .contains("без этого ключа"));
    }

    #[test]
    fn journal_import_preserves_category_rules_and_identifies_orphan_refunds() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(
            &dir,
            "Правило.csv",
            "Дата;Тип;Счёт;Сумма;Категория;Получатель;Не учитывать в расходах\n\
             01.10.2026;Расход;Карта;100;Питание;Маркет;По категории\n\
             02.10.2026;Возврат;Карта;25;Питание;Маркет;Да (возврат без покупки)\n",
        );
        for category_excluded in [false, true] {
            let mut db = setup();
            let category = categories::list(db.conn(), false)
                .unwrap()
                .into_iter()
                .find(|c| c.kind == "expense" && c.name == "Питание")
                .unwrap()
                .id;
            categories::set_spending_excluded(db.conn(), &category, category_excluded).unwrap();
            let preview = preview(db.conn(), &path, None).unwrap();
            assert_eq!((preview.valid, preview.errors), (1, 1));
            assert!(preview.rows[1]
                .error
                .as_ref()
                .unwrap()
                .contains("Все данные"));
            assert_eq!(import(db.conn_mut(), &path, true, None).unwrap().added, 1);
            let journal = crate::transactions::list_all(db.conn(), &Filter::default()).unwrap();
            assert_eq!(journal.len(), 1);
            assert!(journal[0].spending_excluded_effective);
            assert_eq!(journal[0].spending_excluded, !category_excluded);
            let sheet = transactions_sheet(db.conn(), &Filter::default()).unwrap();
            let label = if category_excluded {
                "По категории"
            } else {
                "Да"
            };
            assert_eq!(
                sheet.rows[0].last(),
                Some(&crate::export::Cell::Text(label.into()))
            );
        }
    }

    /// «Переезд из таблицы»: 3 строки с ошибками в дате видны в предпросмотре;
    /// после исправления файл загружается.
    #[test]
    fn moving_from_a_spreadsheet_with_three_bad_dates() {
        let mut db = setup();
        let dir = tempfile::tempdir().unwrap();
        let text = "\u{feff}Дата;Тип;Счёт;Категория;Получатель;Комментарий;Сумма;Счёт зачисления\n\
            05.10.2026;Расход;Карта;Продукты;Пятёрочка;;-2340,50\n\
            31.09.2026;Расход;Карта;ЖКХ;;;6230\n\
            06.10.2026;Доход;карта;Зарплата;;;85 000\n\
            2026/10/07;Расход;Наличные;Кафе и рестораны;;;450\n\
            08.10.26;Расход;Карта;Такси;;;350\n\
            09.10.2026;Перевод;Карта;;;в копилку;1000;Наличные\n";
        let bad = file(&dir, "bad.csv", text);
        let p = preview(db.conn(), &bad, None).unwrap();
        assert_eq!((p.valid, p.errors), (3, 3));
        let lines: Vec<_> = p
            .rows
            .iter()
            .filter(|r| r.error.is_some())
            .map(|r| r.line)
            .collect();
        assert_eq!(lines, [3, 5, 6]);
        assert!(p.rows[1]
            .error
            .as_deref()
            .unwrap()
            .contains("дата «31.09.2026»"));
        assert!(
            import(db.conn_mut(), &bad, false, None).is_err(),
            "с ошибками без согласия не грузим"
        );

        let fixed = file(
            &dir,
            "fixed.csv",
            &text
                .replace("31.09.2026", "30.09.2026")
                .replace("2026/10/07", "07.10.2026")
                .replace("08.10.26", "08.10.2026"),
        );
        let p = preview(db.conn(), &fixed, None).unwrap();
        assert_eq!(p.errors, 0, "{:?}", p.rows);
        assert_eq!(import(db.conn_mut(), &fixed, false, None).unwrap().added, 6);
        let card: String = db
            .conn()
            .query_row(
                "SELECT id FROM accounts WHERE name = 'Карта'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // 85 000 − 2 340,50 − 6 230 − 350 − 1 000
        assert_eq!(
            accounts::balance(db.conn(), &card, None).unwrap(),
            7_507_950
        );
    }

    /// Пустая категория берётся из правила по получателю.
    #[test]
    fn empty_category_comes_from_rule() {
        let mut db = setup();
        let food: String = db
            .conn()
            .query_row(
                "SELECT id FROM categories WHERE name = 'Питание'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        crate::rules::create(
            db.conn(),
            &crate::rules::RuleInput {
                pattern: "пятерочка".into(),
                category_id: food,
                payee: Some("Пятёрочка".into()),
            },
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let f = file(
            &dir,
            "r.csv",
            "Дата;Тип;Счёт;Категория;Получатель;Сумма\n\
             05.10.2026;Расход;Карта;;PYATEROCHKA / ПЯТЁРОЧКА 1234;500\n\
             05.10.2026;Расход;Карта;;Неизвестно;100\n",
        );
        let p = preview(db.conn(), &f, None).unwrap();
        assert_eq!((p.valid, p.errors), (1, 1));
        assert!(p.rows[1].error.as_deref().unwrap().contains("нет правила"));
        assert_eq!(import(db.conn_mut(), &f, true, None).unwrap().added, 1);
        let (cat, payee): (String, String) = db
            .conn()
            .query_row(
                "SELECT c.name, t.payee FROM transactions t JOIN categories c ON c.id = t.category_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((cat.as_str(), payee.as_str()), ("Питание", "Пятёрочка"));
    }

    #[test]
    fn dates_need_four_digit_year() {
        assert_eq!(parse_date("08.10.2026").as_deref(), Some("2026-10-08"));
        assert_eq!(parse_date(" 2026-10-08 ").as_deref(), Some("2026-10-08"));
        assert_eq!(parse_date("08.10.26"), None);
        assert_eq!(parse_date("8.1.2026").as_deref(), Some("2026-01-08"));
        assert_eq!(parse_date("29.02.2027"), None);
    }

    #[test]
    fn skip_errors_loads_only_good_rows_in_one_transaction() {
        let mut db = setup();
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir, "a.csv", "Дата,Тип,Счёт,Категория,Сумма\n05.10.2026,Расход,Карта,Продукты,100\n05.10.2026,Расход,Сейф,Продукты,100\n");
        assert_eq!(import(db.conn_mut(), &f, true, None).unwrap().added, 1);
        let p = preview(db.conn(), &f, None).unwrap();
        assert_eq!(p.rows[1].error.as_deref(), Some("нет счёта «Сейф»"));
    }

    #[test]
    fn exported_operations_import_back_unchanged() {
        let mut db = setup();
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("template.csv");
        write_template(&tpl).unwrap();
        assert_eq!(import(db.conn_mut(), &tpl, false, None).unwrap().added, 3);
        let out = dir.path().join("export.csv");
        let sheet = transactions_sheet(db.conn(), &Filter::default()).unwrap();
        write_one(&out, &sheet).unwrap();
        // Новая база, загружаем выгрузку: операции те же.
        let mut db2 = setup();
        assert_eq!(import(db2.conn_mut(), &out, false, None).unwrap().added, 3);
        let again = transactions_sheet(db2.conn(), &Filter::default()).unwrap();
        assert_eq!(again.rows, sheet.rows);
        // То же из Excel: даты и суммы в ячейках — числа, а не текст.
        let book = dir.path().join("export.xlsx");
        crate::export::write_xlsx(&book, std::slice::from_ref(&sheet)).unwrap();
        let mut db3 = setup();
        let p = preview(db3.conn(), &book, None).unwrap();
        assert_eq!(p.errors, 0, "{:?}", p.rows);
        assert_eq!(import(db3.conn_mut(), &book, false, None).unwrap().added, 3);
        let again = transactions_sheet(db3.conn(), &Filter::default()).unwrap();
        assert_eq!(again.rows, sheet.rows);
    }

    /// Категории, которых нет в программе: похожая берётся сама, иначе
    /// загрузка создаёт новую (предпросмотр ничего не создаёт).
    /// Ревью OTTO 04.11: выгрузка с разбитым чеком и возвратами, загруженная
    /// повторно, ничего не удваивает, а в новую базу переносит возвраты возвратами.
    #[test]
    fn receipt_parts_and_refunds_survive_export_and_reimport() {
        let mut db = setup();
        let cat = |c: &Connection, name: &str| -> String {
            c.query_row(
                "SELECT id FROM categories WHERE kind = 'expense' AND name = ?1",
                [name],
                |r| r.get(0),
            )
            .unwrap()
        };
        let card: String = db
            .conn()
            .query_row(
                "SELECT id FROM accounts WHERE name = 'Карта'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let (food, home) = (cat(db.conn(), "Питание"), cat(db.conn(), "Одежда и обувь"));
        crate::receipts::create(
            db.conn_mut(),
            &crate::receipts::ReceiptInput {
                date: "2026-10-05".into(),
                account_id: card.clone(),
                payee: Some("Ашан".into()),
                note: None,
                total: 300_000,
                parts: vec![
                    crate::receipts::PartInput {
                        category_id: food.clone(),
                        amount: 200_000,
                        note: None,
                    },
                    crate::receipts::PartInput {
                        category_id: home.clone(),
                        amount: 100_000,
                        note: None,
                    },
                ],
                tags: vec![],
                event_id: None,
            },
        )
        .unwrap();
        let shoes = crate::transactions::create(
            db.conn(),
            &TxnInput {
                kind: "expense".into(),
                date: "2026-09-28".into(),
                account_id: card.clone(),
                amount: 500_000,
                category_id: Some(home.clone()),
                to_account_id: None,
                to_amount: None,
                payee: Some("Леруа".into()),
                note: None,
            },
        )
        .unwrap();
        let part: String = db
            .conn()
            .query_row(
                "SELECT id FROM transactions WHERE split_id IS NOT NULL AND category_id = ?1",
                [&food],
                |r| r.get(0),
            )
            .unwrap();
        let refund =
            |of: &str, date: &str, amount: i64, in_month: bool| crate::refunds::RefundInput {
                of: of.into(),
                date: date.into(),
                account_id: None,
                amount,
                in_purchase_month: in_month,
                note: None,
            };
        // Возврат части чека — в месяце возврата, возврат покупки — в месяце покупки.
        crate::refunds::create(db.conn(), &refund(&part, "2026-10-07", 50_000, false)).unwrap();
        crate::refunds::create(db.conn(), &refund(&shoes, "2026-10-02", 120_000, true)).unwrap();
        let state = |c: &Connection| -> (i64, Vec<(String, String, i64)>) {
            let balance: i64 = c
                .query_row(
                    "SELECT sum(CASE WHEN type = 'expense' THEN -amount ELSE amount END) FROM transactions",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let mut st = c
                .prepare("SELECT type, substr(date, 1, 7), sum(amount) FROM txn_by_month GROUP BY 1, 2 ORDER BY 1, 2")
                .unwrap();
            let months = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            (balance, months)
        };
        let before = state(db.conn());
        let sheet = transactions_sheet(db.conn(), &Filter::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("Операции.xlsx");
        crate::export::write_xlsx(&book, std::slice::from_ref(&sheet)).unwrap();

        // Тот же файл в ту же базу: всё — повторы, ничего не добавлено.
        let p = preview(db.conn(), &book, None).unwrap();
        assert_eq!((p.errors, p.duplicates), (0, 5), "{:?}", p.rows);
        assert_eq!(import(db.conn_mut(), &book, false, None).unwrap().added, 0);
        assert_eq!(state(db.conn()), before);

        // В новую базу: возвраты остаются возвратами своих покупок и своих месяцев.
        let opts = crate::storage::OpenOptions {
            backup_dir: dir.path().to_owned(),
            keep_backups: 1,
        };
        let imported = dir.path().join("импорт.db");
        let mut db2 = seed_import_accounts(Storage::open(&imported, &opts).unwrap());
        let p = preview(db2.conn(), &book, None).unwrap();
        assert_eq!(p.errors, 0, "{:?}", p.rows);
        assert_eq!(import(db2.conn_mut(), &book, false, None).unwrap().added, 5);
        assert_eq!(import_log::history(db2.conn(), 1).unwrap()[0].added, 5);
        assert_eq!(state(db2.conn()), before);
        let linked: i64 = db2
            .conn()
            .query_row(
                "SELECT count(*) FROM transactions WHERE refund = 1 AND refund_of IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linked, 2);
        // Состояние версии 30: три обычные строки уже учтены, два возврата пропущены.
        // Используем только колонки прежнего формата. Современный импорт работает
        // на актуальной схеме, в том числе при открытии бюджета после обновления.
        drop(db2);
        let mut db2 = Storage::open_with(
            &dir.path().join("schema-30.db"),
            &opts,
            &crate::storage::MIGRATIONS[..30],
        )
        .unwrap();
        db2.conn()
            .execute("ATTACH DATABASE ?1 AS source", [imported.to_str().unwrap()])
            .unwrap();
        let tx = db2.conn_mut().transaction().unwrap();
        for table in [
            "categories",
            "accounts",
            "import_batches",
            "transactions",
            "import_keys",
        ] {
            let cols: String = tx
                .query_row(
                    "SELECT group_concat(name, ',') FROM pragma_table_info(?1,'main')",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            tx.execute(&format!("INSERT OR REPLACE INTO main.{table} ({cols}) SELECT {cols} FROM source.{table}"), []).unwrap();
        }
        tx.commit().unwrap();
        db2.conn().execute("DETACH DATABASE source", []).unwrap();
        db2.conn()
            .execute("UPDATE import_batches SET added = 3", [])
            .unwrap();
        let old_book = dir.path().join("Все данные 30.xlsx");
        crate::vault::write_all_data(db2.conn(), &old_book).unwrap();
        let mut restored = setup();
        crate::vault::import_all_data(restored.conn_mut(), &old_book).unwrap();
        assert_eq!(import_log::history(restored.conn(), 1).unwrap()[0].added, 5);
        assert_eq!(state(restored.conn()), before);
        crate::storage::migrate(db2.conn_mut(), crate::storage::MIGRATIONS).unwrap();
        crate::storage::migrate(db2.conn_mut(), crate::storage::MIGRATIONS).unwrap();
        assert_eq!(import_log::history(db2.conn(), 1).unwrap()[0].added, 5);
        assert_eq!(state(db2.conn()), before);
        let again = transactions_sheet(db2.conn(), &Filter::default()).unwrap();
        assert_eq!(again.rows, sheet.rows);

        // Возврат без покупки не превращается в доход: строка с ошибкой.
        let alone = dir.path().join("возврат.csv");
        std::fs::write(
            &alone,
            "Дата;Тип;Счёт;Категория;Получатель;Сумма\n07.10.2026;Возврат;Карта;Питание;Пятёрочка;500\n",
        )
        .unwrap();
        let p = preview(db2.conn(), &alone, None).unwrap();
        assert!(
            p.rows[0].error.as_deref().unwrap().contains("нет покупки"),
            "{:?}",
            p.rows
        );
    }

    #[test]
    fn missing_categories_go_to_similar_or_are_created() {
        let mut db = setup();
        let dir = tempfile::tempdir().unwrap();
        let count = |db: &Storage| -> i64 {
            db.conn()
                .query_row("SELECT count(*) FROM categories", [], |r| r.get(0))
                .unwrap()
        };
        let before = count(&db);
        let f = file(
            &dir,
            "new.csv",
            "Дата;Тип;Счёт;Категория;Сумма
             01.10.2026;Расход;Карта;Продукты питания;100
             02.10.2026;Расход;Карта;Аквариум;200
             03.10.2026;Расход;Карта;аквариум;300
             04.10.2026;Расход;Карта;Дети → Шахматы;400
             05.10.2026;Расход;Карта;Рыбалка → Снасти;500
             06.10.2026;Доход;Карта;Фриланс;600
",
        );
        let p = preview(db.conn(), &f, None).unwrap();
        assert_eq!((p.valid, p.errors), (6, 0));
        let shown: Vec<_> = p.rows.iter().map(|r| r.category.as_str()).collect();
        assert_eq!(
            shown,
            [
                "Питание (в файле «Продукты питания»)",
                "Аквариум (новая)",
                "аквариум (новая)",
                "Дети → Шахматы (новая)",
                "Рыбалка → Снасти (новая)",
                "Фриланс (новая)",
            ]
        );
        assert_eq!(count(&db), before, "предпросмотр ничего не создаёт");

        assert_eq!(import(db.conn_mut(), &f, false, None).unwrap().added, 6);
        // Аквариум (один раз на два написания), Шахматы, Рыбалка и Снасти, Фриланс.
        assert_eq!(count(&db), before + 5);
        let c = db.conn();
        let cat_of = |amount: i64| -> (String, Option<String>, String) {
            c.query_row(
                "SELECT c.name, p.name, c.kind FROM transactions t JOIN categories c ON c.id = t.category_id
                 LEFT JOIN categories p ON p.id = c.parent_id WHERE t.amount = ?1",
                [amount],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
        };
        assert_eq!(cat_of(10_000).0, "Питание");
        assert_eq!(cat_of(20_000), cat_of(30_000));
        assert_eq!(
            cat_of(40_000),
            ("Шахматы".into(), Some("Дети".into()), "expense".into())
        );
        assert_eq!(
            cat_of(50_000),
            ("Снасти".into(), Some("Рыбалка".into()), "expense".into())
        );
        assert_eq!(cat_of(60_000), ("Фриланс".into(), None, "income".into()));
        // Второй раз категории уже есть: ничего нового.
        let again = file(
            &dir,
            "again.csv",
            "Дата;Тип;Счёт;Категория;Сумма
07.10.2026;Расход;Карта;Аквариум;700
",
        );
        import(db.conn_mut(), &again, false, None).unwrap();
        assert_eq!(count(&db), before + 5);
    }

    #[test]
    fn header_problems_and_ambiguous_categories() {
        let db = setup();
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir, "h.csv", "Date;Type;Sum\n01.01.2026;x;1\n");
        let e = preview(db.conn(), &f, None).unwrap_err().to_string();
        assert!(e.contains("Дата, Тип, Счёт, Сумма"), "{e}");
        // «Одежда» есть и в «Дети», и отдельной категорией «Одежда и обувь» — имя «Одежда» однозначно только в «Дети».
        let f = file(&dir, "c.csv", "Дата;Тип;Счёт;Категория;Сумма\n01.10.2026;Расход;Карта;Дети → Одежда;1\n01.10.2026;Расход;Карта;Нет такой;1\n");
        let p = preview(db.conn(), &f, None).unwrap();
        assert_eq!(p.rows[0].error, None);
        assert_eq!(p.rows[1].error, None);
        assert_eq!(p.rows[1].category, "Нет такой (новая)");
        let f = file(&dir, "e.csv", "Дата;Тип;Счёт;Сумма\n");
        assert!(preview(db.conn(), &f, None).is_err());
        fs::write(dir.path().join("w.csv"), [0xC4u8, 0xE0, 0xF2, 0xE0]).unwrap();
        assert!(preview(db.conn(), &dir.path().join("w.csv"), None)
            .unwrap_err()
            .to_string()
            .contains("UTF-8"));
    }
}
