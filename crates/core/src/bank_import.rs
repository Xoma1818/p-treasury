//! Выписки российских банков как есть, без переделки в шаблон:
//! Т-Банк — CSV или Excel из личного кабинета, Сбер — PDF «Выписка по счёту»
//! из СберБанк Онлайн. Операции попадают на выбранный счёт (или на счёт, в
//! названии которого есть последние цифры карты), категория подбирается
//! правилами автокатегорий, затем по категории банка, иначе — «Прочие».

use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(test)]
use std::fs;
use std::path::Path;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};

use crate::csv_import::{purchase_for, Parsed, RefundSource, Row};
use crate::transactions::TxnInput;
use crate::{money, rules, settings, Error, Result};

mod discovery;
pub mod late_refunds;
mod overlap;
pub(crate) mod own;
pub(crate) mod roundings;
pub(crate) use discovery::create_accounts;
pub use discovery::{AccountIssue, PlannedAccount, StatementAccount};
/// Банк, чью выписку узнали по содержимому файла.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bank {
    Sber,
    Tbank,
}

impl Bank {
    pub fn key(self) -> &'static str {
        match self {
            Bank::Sber => "sber",
            Bank::Tbank => "tbank",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Bank::Sber => "Сбер",
            Bank::Tbank => "Т-Банк",
        }
    }
}

/// Операция из выписки до привязки к счёту и категории.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Op {
    /// Номер строки (CSV) или порядковый номер операции (PDF).
    pub line: usize,
    /// `ГГГГ-ММ-ДД`.
    pub date: String,
    pub source_stamp: Option<String>,
    /// Сумма без знака, как в выписке: «1 250,00».
    pub amount: String,
    pub income: bool,
    /// Валюта суммы, если выписка её называет.
    pub currency: Option<String>,
    pub category: String,
    pub payee: String,
    /// Последние 4 цифры карты.
    pub card: Option<String>,
    /// Имя счёта в банке («Premium»), если выписка его называет.
    pub account: Option<String>,
    /// Категорию задал сам человек в банке («Ваша категория»): она главнее
    /// догадок по получателю.
    pub own: bool,
    /// Исходная категория банка до переименования пользователем.
    pub bank_transfer: bool,
    /// Явное брокерское пополнение в исходной или личной категории выписки.
    broker_category: Option<&'static str>,
    /// Только явная отметка из выписки. Отсутствие не равно «Нет».
    pub in_analytics: Option<bool>,
    pub(crate) rounding: Option<String>,
    rounded_total: Option<String>,
}

/// Крупнее не разбираем: выписка за год — десятки килобайт, а в «Загрузках»
/// бывают большие PDF, которые не выписки.
pub(crate) const MAX_FILE: u64 = 8 * 1024 * 1024;

fn ext(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Узнать банк и прочитать операции. `Ok(None)` — файл не похож на выписку.
#[cfg(test)]
fn read(path: &Path) -> Result<Option<(Bank, Vec<Op>)>> {
    if fs::metadata(path)?.len() > MAX_FILE {
        return Ok(None);
    }
    read_bytes(path, &fs::read(path)?)
}

pub(crate) fn read_bytes(path: &Path, bytes: &[u8]) -> Result<Option<(Bank, Vec<Op>)>> {
    if bytes.len() as u64 > MAX_FILE {
        return Ok(None);
    }
    match ext(path).as_str() {
        "csv" => {
            let text = decode(bytes);
            Ok(tbank_header(text.lines().next().unwrap_or(""))
                .then(|| tbank_csv(&text))
                .transpose()?
                .map(|ops| (Bank::Tbank, ops)))
        }
        "xlsx" | "xls" => Ok(tbank_xlsx(bytes)?.map(|ops| (Bank::Tbank, ops))),
        "pdf" => {
            let lines = pdf_lines(bytes)?;
            Ok(sber_pdf(&lines).map(|ops| (Bank::Sber, ops)))
        }
        _ => Ok(None),
    }
}

/// UTF-8 (с BOM или без), иначе Windows-1251 — так отдаёт CSV Т-Банк.
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1251.decode(bytes).0.into_owned(),
    }
}

// ---------- Т-Банк ----------

/// Суммы и валюты в порядке предпочтения: сначала то, что списано со счёта.
/// Старая выписка — «Сумма платежа», новая «Operations …» — «Сумма в валюте счёта».
const TBANK_SUMS: &[(&str, &str)] = &[
    ("сумма в валюте счёта", "валюта счёта"),
    ("сумма в валюте счета", "валюта счета"),
    ("сумма платежа", "валюта платежа"),
    ("сумма операции", "валюта операции"),
];

fn tbank_header(line: &str) -> bool {
    let l = line.to_lowercase();
    l.contains("дата операции")
        && l.contains("описание")
        && TBANK_SUMS.iter().any(|(sum, _)| l.contains(sum))
}

/// «OK», «Ok» и «Ок» (кириллицей, как в выгрузке «Operations …»).
fn tbank_ok(status: &str) -> bool {
    let s: String = status
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'о' => 'o',
            'к' => 'k',
            c => c,
        })
        .collect();
    s == "ok"
}

/// Строки таблицы Т-Банка (первая — заголовок) → операции.
fn tbank_rows(rows: Vec<Vec<String>>, first_line: usize) -> Result<Vec<Op>> {
    let mut rows = rows.into_iter();
    let head: Vec<String> = rows
        .next()
        .unwrap_or_default()
        .iter()
        .map(|h| h.trim().to_lowercase())
        .collect();
    let col = |name: &str| head.iter().position(|h| h == name);
    let any = |names: &[&str]| names.iter().find_map(|n| col(n));
    let sum = TBANK_SUMS
        .iter()
        .find_map(|(sum, cur)| col(sum).map(|c| (c, col(cur))));
    let (Some(c_date), Some((c_sum, c_cur)), Some(c_desc)) =
        (col("дата операции"), sum, col("описание"))
    else {
        return Err(Error::Validation(
            "в выписке Т-Банка нет столбцов «Дата операции», «Сумма в валюте счёта» (или «Сумма платежа»), «Описание»".into(),
        ));
    };
    let (c_status, c_card) = (col("статус"), col("номер карты"));
    // Своя категория человека в банке главнее категории банка.
    let c_own = col("ваша категория");
    let c_cat = any(&[
        "категория",
        "категория по-умолчанию",
        "категория по умолчанию",
    ]);
    let c_account = any(&["имя счёта", "имя счета"]);
    let c_analytics = any(&["учёт в аналитике", "учет в аналитике"]);
    let c_rounding = any(&["округление", "округление на инвесткопилку"]);
    let c_rounded = col("сумма операции с округлением");
    let mut out = Vec::new();
    for (i, r) in rows.enumerate() {
        let get = |c: Option<usize>| {
            c.and_then(|c| r.get(c))
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        if r.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        // Отклонённые и ещё не проведённые операции денег не двигали.
        let status = get(c_status);
        if !status.is_empty() && !tbank_ok(&status) {
            continue;
        }
        let sum = get(Some(c_sum));
        let datetime = get(Some(c_date));
        let date = datetime.get(..10).and_then(crate::csv_import::parse_date);
        let source_stamp = date.as_ref().zip(datetime.get(10..)).and_then(|(d, rest)| {
            let clock = rest.trim_start_matches([' ', 'T']);
            ["%H:%M:%S%.f", "%H:%M"]
                .iter()
                .find_map(|f| chrono::NaiveTime::parse_from_str(clock, f).ok())
                .map(|clock| format!("{d}T{clock}"))
        });
        let digits: String = get(c_card).chars().filter(|c| c.is_ascii_digit()).collect();
        out.push(Op {
            line: first_line + i + 1,
            rounding: Some(get(c_rounding)).filter(|v| !v.is_empty()),
            rounded_total: Some(get(c_rounded)).filter(|v| !v.is_empty()),
            date: date.unwrap_or_default(),
            source_stamp,
            income: !sum.starts_with(['-', '−']),
            amount: sum.trim_start_matches(['-', '−', '+']).to_string(),
            currency: Some(get(c_cur).to_uppercase()).filter(|c| !c.is_empty()),
            own: !get(c_own).is_empty(),
            category: Some(get(c_own))
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| get(c_cat)),
            payee: get(Some(c_desc)),
            card: (digits.len() >= 4).then(|| digits[digits.len() - 4..].to_string()),
            account: Some(get(c_account)).filter(|a| !a.is_empty()),
            bank_transfer: transfer_category(&get(c_cat)),
            broker_category: broker_label(&get(c_own)).or_else(|| broker_label(&get(c_cat))),
            in_analytics: match get(c_analytics).to_lowercase().as_str() {
                "да" => Some(true),
                "нет" => Some(false),
                _ => None,
            },
        });
    }
    Ok(out)
}

fn tbank_csv(text: &str) -> Result<Vec<Op>> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(b';')
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let rows = rdr
        .records()
        .map(|r| r.map(|r| r.iter().map(str::to_string).collect()))
        .collect::<std::result::Result<Vec<Vec<String>>, _>>()
        .map_err(|e| Error::Validation(format!("не удалось прочитать выписку: {e}")))?;
    tbank_rows(rows, 1)
}

fn tbank_xlsx(bytes: &[u8]) -> Result<Option<Vec<Op>>> {
    use calamine::{open_workbook_auto_from_rs, Data, Reader};
    let Ok(mut book) = open_workbook_auto_from_rs(std::io::Cursor::new(bytes)) else {
        return Ok(None);
    };
    let Some(Ok(range)) = book.worksheet_range_at(0) else {
        return Ok(None);
    };
    let cell = |d: &Data| match d {
        Data::DateTime(dt) => {
            let (y, mo, d, h, mi, s, _) = dt.to_ymd_hms_milli();
            format!("{d:02}.{mo:02}.{y} {h:02}:{mi:02}:{s:02}")
        }
        Data::Float(f) => format!("{f:.2}").replace('.', ","),
        Data::Int(i) => i.to_string(),
        Data::Empty => String::new(),
        other => other.to_string(),
    };
    let rows: Vec<Vec<String>> = range.rows().map(|r| r.iter().map(cell).collect()).collect();
    let Some(start) = rows.iter().position(|r| tbank_header(&r.join(";"))) else {
        return Ok(None);
    };
    tbank_rows(rows[start..].to_vec(), start + 1).map(Some)
}

// ---------- Сбер ----------

/// Строки текста PDF: буквы собираются по высоте в строки и сортируются слева
/// направо; большой промежуток между буквами — разрыв колонки (`\t`).
#[derive(Default)]
struct Lines {
    page: u32,
    flip: f64,
    glyphs: Vec<(u32, f64, f64, f64, f64, String)>,
}

impl pdf_extract::OutputDev for Lines {
    fn begin_page(
        &mut self,
        page_num: u32,
        media_box: &pdf_extract::MediaBox,
        _: Option<(f64, f64, f64, f64)>,
    ) -> std::result::Result<(), pdf_extract::OutputError> {
        self.page = page_num;
        self.flip = media_box.ury - media_box.lly;
        Ok(())
    }
    fn end_page(&mut self) -> std::result::Result<(), pdf_extract::OutputError> {
        Ok(())
    }
    fn output_character(
        &mut self,
        trm: &pdf_extract::Transform,
        width: f64,
        _spacing: f64,
        font_size: f64,
        ch: &str,
    ) -> std::result::Result<(), pdf_extract::OutputError> {
        let size = ((font_size * trm.m11).abs() * (font_size * trm.m22).abs()).sqrt();
        let (x, y) = (trm.m31, self.flip - trm.m32);
        self.glyphs
            .push((self.page, y, x, x + width * size, size, ch.to_string()));
        Ok(())
    }
    fn begin_word(&mut self) -> std::result::Result<(), pdf_extract::OutputError> {
        Ok(())
    }
    fn end_word(&mut self) -> std::result::Result<(), pdf_extract::OutputError> {
        Ok(())
    }
    fn end_line(&mut self) -> std::result::Result<(), pdf_extract::OutputError> {
        Ok(())
    }
}

/// Строка PDF: x начала и куски текста между большими промежутками.
#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub x: f64,
    pub parts: Vec<(f64, String)>,
}

impl Line {
    fn text(&self) -> String {
        self.parts
            .iter()
            .map(|p| p.1.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

pub(crate) fn pdf_lines(bytes: &[u8]) -> Result<Vec<Line>> {
    let bad = || Error::Validation("не удалось прочитать PDF".into());
    // Разбор чужих PDF может упасть на редком шрифте — это не повод ронять приложение.
    let glyphs = std::panic::catch_unwind(|| {
        let doc = pdf_extract::Document::load_mem(bytes).ok()?;
        let mut out = Lines::default();
        pdf_extract::output_doc(&doc, &mut out).ok()?;
        Some(out.glyphs)
    })
    .map_err(|_| bad())?
    .ok_or_else(bad)?;
    let mut glyphs = glyphs;
    glyphs.sort_by(|a, b| {
        (a.0, a.1)
            .partial_cmp(&(b.0, b.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut lines = Vec::new();
    let mut i = 0;
    while i < glyphs.len() {
        let (page, y, ..) = glyphs[i];
        let tol = glyphs[i].4.max(4.0) * 0.4;
        let mut j = i;
        while j < glyphs.len() && glyphs[j].0 == page && (glyphs[j].1 - y).abs() <= tol {
            j += 1;
        }
        let mut row: Vec<_> = glyphs[i..j].to_vec();
        row.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
        let mut parts: Vec<(f64, String)> = Vec::new();
        let mut end = f64::MIN;
        for (_, _, x, x_end, size, ch) in row {
            let gap = x - end;
            match parts.last_mut() {
                Some(last) if gap < size * 1.2 => {
                    if gap > size * 0.15 && !last.1.ends_with(' ') && ch != " " {
                        last.1.push(' ');
                    }
                    last.1.push_str(&ch);
                }
                _ if ch.trim().is_empty() => continue,
                _ => parts.push((x, ch)),
            }
            end = x_end;
        }
        for p in &mut parts {
            p.1 = p.1.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        parts.retain(|p| !p.1.is_empty());
        if let Some(first) = parts.first() {
            lines.push(Line { x: first.0, parts });
        }
        i = j;
    }
    Ok(lines)
}

const AMOUNT: &str = r"[+\-−]?\d{1,3}(?:[ \u{a0}]\d{3})*,\d{2}";

/// Выписка СберБанк Онлайн по карте или счёту. Операция — две строки:
/// «дата время | категория | сумма | остаток» и «дата обработки код | описание»;
/// длинное описание продолжается следующими строками в той же колонке.
pub(crate) fn sber_pdf(lines: &[Line]) -> Option<Vec<Op>> {
    let all: String = lines.iter().map(|l| l.text() + "\n").collect();
    let lower = all.to_lowercase();
    if !(lower.contains("сбер") || lower.contains("дата операции (мск)"))
        || !lower.contains("выписка")
    {
        return None;
    }
    // По карте доход идёт с «+», расход без знака; по платёжному счёту
    // наоборот: расход с «−», доход без знака, а описание и категория
    // меняются местами.
    let account_mode = lower.contains("платёжному счёту") || lower.contains("платежному счету");
    let card = Regex::new(r"(?:••|\*{2,4}|•{2,4})\s?(\d{4})")
        .expect("regex")
        .captures(&all)
        .map(|c| c[1].to_string());
    let first = Regex::new(&format!(
        r"^(\d{{2}}\.\d{{2}}\.\d{{4}}) (\d{{2}}:\d{{2}}) (.+?) ({AMOUNT}) ({AMOUNT})$"
    ))
    .expect("regex");
    let second = Regex::new(r"^(\d{2}\.\d{2}\.\d{4})(?: (\d{4,8}))?(?: (.*))?$").expect("regex");
    let noise = |t: &str| {
        let l = t.to_lowercase();
        [
            "дата операции",
            "дата обработки",
            "продолжение",
            "страница",
            "¹",
            "описание операции",
        ]
        .iter()
        .any(|n| l.starts_with(n))
            || l.contains("в валюте счёта")
    };

    let mut ops: Vec<Op> = Vec::new();
    // Колонка описания у текущей операции: продолжения строк ищем только в ней.
    let mut desc_x: Option<f64> = None;
    for line in lines {
        let text = line.text();
        if let Some(c) = first.captures(&text) {
            let sum = &c[4];
            let income = if account_mode {
                !sum.starts_with(['-', '−'])
            } else {
                sum.starts_with('+')
            };
            ops.push(Op {
                line: ops.len() + 1,
                rounding: None,
                rounded_total: None,
                date: crate::csv_import::parse_date(&c[1]).unwrap_or_default(),
                source_stamp: None,
                amount: sum.strip_prefix(['+', '-', '−']).unwrap_or(sum).to_owned(),
                income,
                currency: None,
                category: c[3].to_string(),
                payee: String::new(),
                card: card.clone(),
                account: None,
                own: false,
                bank_transfer: transfer_category(&c[3]),
                broker_category: None,
                in_analytics: None,
            });
            desc_x = None;
            continue;
        }
        let Some(op) = ops.last_mut() else { continue };
        if desc_x.is_none() && op.payee.is_empty() {
            if let Some(c) = second.captures(&text) {
                let rest = c.get(3).map(|m| m.as_str().to_string()).unwrap_or_default();
                op.payee = rest;
                desc_x = line.parts.get(1).map(|p| p.0).or(Some(line.x));
                continue;
            }
        }
        match desc_x {
            Some(x) if (line.x - x).abs() < 3.0 && !noise(&text) && !op.payee.is_empty() => {
                op.payee.push(' ');
                op.payee.push_str(&text);
            }
            _ => desc_x = None,
        }
    }
    for op in &mut ops {
        if account_mode {
            std::mem::swap(&mut op.payee, &mut op.category);
        }
        if op.payee.is_empty() {
            op.payee = op.category.clone();
        }
    }
    (!ops.is_empty()).then_some(ops)
}

// ---------- Привязка к счетам и категориям ----------

/// Слова в категории или описании банка → категории приложения (по порядку).
const ALIASES: &[(&str, &[&str], &[&str])] = &[
    (
        "expense",
        &["супермаркет", "продукт"],
        &["Магазины", "Питание"],
    ),
    (
        "expense",
        &["ресторан", "кафе", "фастфуд", "фаст-фуд", "кофейн"],
        &["Общепит"],
    ),
    ("expense", &["такси"], &["Такси", "Транспорт"]),
    (
        "expense",
        &["азс", "топливо", "бензин"],
        &["Топливо", "Транспорт"],
    ),
    (
        "expense",
        &["транспорт", "метро", "ж/д", "автобус"],
        &["Общественный", "Транспорт"],
    ),
    ("expense", &["аптек"], &["Лекарства", "Медицина"]),
    (
        "expense",
        &["медицин", "здоров", "клиник"],
        &["Медуслуги", "Медицина"],
    ),
    ("expense", &["одежд", "обув"], &["Одежда и обувь"]),
    (
        "expense",
        &["связь", "мобильн", "интернет", "телеком"],
        &["Связь", "Жильё"],
    ),
    (
        "expense",
        &["жкх", "коммунал"],
        &["Коммунальные платежи", "Жильё"],
    ),
    (
        "expense",
        &["цифров", "подписк", "музык"],
        &["Подписки", "Досуг"],
    ),
    (
        "expense",
        &["кино", "театр", "развлеч"],
        &["Культура", "Досуг"],
    ),
    (
        "expense",
        &["путешеств", "авиа", "отел", "турагент"],
        &["Путешествия"],
    ),
    ("expense", &["образован", "книг"], &["Образование"]),
    ("expense", &["цвет", "подар"], &["Подарки"]),
    ("expense", &[""], &["Прочие расходы"]),
    ("income", &["зарплат"], &["Заработная плата"]),
    (
        "income",
        &["кэшбэк", "кешбэк", "бонус"],
        &["Кешбэк и бонусы"],
    ),
    ("income", &["процент"], &["Проценты по вкладам"]),
    ("income", &[""], &["Прочие доходы"]),
];

#[derive(Clone)]
struct Account {
    id: String,
    name: String,
    lower: String,
    currency: String,
    minor: u32,
    investment: bool,
    broker: bool,
}

fn accounts(conn: &Connection, archived: bool) -> Result<Vec<Account>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name, a.currency_code, c.minor_units, a.type='investment',
                a.type='investment' AND coalesce(a.invest_kind,'broker')='broker' FROM accounts a
         JOIN currencies c ON c.code = a.currency_code
         WHERE a.type <> 'debt' AND (a.archived_at IS NOT NULL)=?1 ORDER BY a.sort_order, a.name, a.id",
    )?;
    let rows = stmt.query_map([archived], |r| {
        let name: String = r.get(1)?;
        Ok(Account {
            id: r.get(0)?,
            lower: name.to_lowercase(),
            name,
            currency: r.get(2)?,
            minor: r.get(3)?,
            investment: r.get(4)?,
            broker: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// Запомненные счета для выписок: `"sber"`, `"tbank"`, `"tbank:1140"` → id счёта.
pub fn remembered(conn: &Connection) -> Result<BTreeMap<String, String>> {
    Ok(settings::get(conn, "bank_accounts")?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}

/// Ключ запомненного второго счёта для переводов «Между своими счетами».
fn self_key(bank: Bank) -> String {
    format!("{}:self", bank.key())
}

/// Запомнить (или забыть, `None`) второй свой счёт для переводов
/// «Между своими счетами» в выписках банка.
pub(crate) fn remember_self(conn: &Connection, bank: Bank, account_id: Option<&str>) -> Result<()> {
    let mut map = remembered(conn)?;
    match account_id {
        Some(id) => map.insert(self_key(bank), id.into()),
        None => map.remove(&self_key(bank)),
    };
    settings::set(
        conn,
        "bank_accounts",
        &serde_json::to_string(&map).expect("json"),
    )
}

/// Старые версии откладывали такие файлы в папке автозагрузки.
pub(crate) const NEED_TRANSFER_CHOICE: &str =
    "выберите второй счёт для перевода своих денег или явно укажите, как записать его в «Импорте операций»";

/// Принадлежность устанавливают явные описания банка. Флаг его аналитики,
/// MCC и перевод по СБП сами по себе не указывают, кому принадлежит второй счёт.
fn broker_label(text: &str) -> Option<&'static str> {
    match text.trim().to_lowercase().replace('ё', "е").as_str() {
        "пополнение инвестиций"
        | "пополнения инвестиций"
        | "пополнение брокерского счета"
        | "пополнения брокерского счета"
        | "пополнение брокерских счетов"
        | "вывод с брокерского счета" => Some("broker"),
        "инвесткопилка"
        | "пополнение инвесткопилки"
        | "вывод с инвесткопилки"
        | "вывод из инвесткопилки" => Some("savings"),
        _ => None,
    }
}

fn broker_movement(group: Option<&str>) -> bool {
    matches!(group, Some("broker" | "savings"))
}

fn transfer_group(op: &Op) -> Option<&'static str> {
    if let Some(group) = broker_label(&op.payee).or(op.broker_category) {
        return Some(group);
    }
    match op.payee.trim().to_lowercase().replace('ё', "е").as_str() {
        "между своими счетами"
        | "перевод между своими счетами"
        | "перевод между своими картами"
        | "перевод самому себе" => Some("own"),
        "перевод между счетами" if op.bank_transfer => Some("own"),
        name if own::external(name, op.income).is_some() => Some("externalOwn"),
        _ if op.bank_transfer || transfer_category(&op.category) => Some("other"),
        _ => None,
    }
}

fn transfer_category(category: &str) -> bool {
    let name = category.to_lowercase();
    name.contains("перевод") || name.contains("пополн")
}

/// У 0.47 есть только день операции. Новые выписки позволяют различить
/// одинаковые оплаты в разное время, даже при выгрузке части дня.
#[derive(Default)]
struct StatementTimes {
    stamps: HashMap<String, HashMap<String, String>>,
    /// У ручного перевода исходного описания банка до первого сопоставления нет.
    transfer_payees: HashMap<String, HashMap<String, HashSet<String>>>,
}

fn source_payee_sql() -> String {
    original_payee_sql("bank_payee")
}

/// Исходное описание строки для сравнений в SQLite. Старый ключ без имени
/// или неизвестный служебный формат не доказывает совпадение либо различие.
pub(crate) fn original_payee_sql(column: &str) -> String {
    let csv = crate::csv_import::profiles::SOURCE_KEY_PREFIX;
    let link = crate::import_log::RAW_LINK_PREFIX;
    let csv_payload = format!("substr({column},length('{csv}')+1)");
    let separator = format!("instr({csv_payload},char(31))");
    format!(
        "nullif(CASE
        WHEN substr({column},1,length('{link}'))='{link}' THEN substr({column},length('{link}')+1)
        WHEN substr({column},1,length('{csv}'))='{csv}' THEN
            CASE WHEN {separator}>0 THEN substr({csv_payload},{separator}+1) END
        WHEN substr({column},1,1)<>char(31) THEN {column} END,'')"
    )
}

impl StatementTimes {
    fn load(conn: &Connection, ops: &[Op]) -> Result<Self> {
        let mut index = Self::default();
        if ops.iter().any(|op| op.source_stamp.is_some()) {
            let mut stmt = conn.prepare(
                "SELECT b.account_id,coalesce(t.split_id,t.id),b.source_stamp
                 FROM bank_legs b JOIN transactions t ON t.id=b.transaction_id WHERE b.source_stamp IS NOT NULL
                 UNION ALL SELECT account_id,id,source_stamp FROM import_deleted WHERE source_stamp IS NOT NULL")?;
            for one in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
                let (account, source, stamp) = one?;
                index
                    .stamps
                    .entry(account)
                    .or_default()
                    .insert(source, stamp);
            }
        }
        let mut names = conn.prepare(&format!(
            "SELECT transaction_id,account_id,{} FROM (
             SELECT k.transaction_id,k.account_id,k.bank_payee FROM import_keys k
             JOIN transactions t ON t.id=k.transaction_id AND t.type='transfer'
             WHERE k.kind IN ('income','expense')
             UNION ALL SELECT id,account_id,bank_payee FROM import_deleted
               WHERE kind='transfer' AND bank_payee<>''
             UNION ALL SELECT l.transaction_id,l.account_id,l.bank_payee FROM import_links l
             JOIN transactions t ON t.id=l.transaction_id AND t.type='transfer')",
            source_payee_sql()
        ))?;
        for row in names.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?))
        })? {
            let (id, account, Some(raw)) = row? else {
                continue;
            };
            index
                .transfer_payees
                .entry(id)
                .or_default()
                .entry(account)
                .or_default()
                .insert(raw);
        }
        Ok(index)
    }

    fn matches_transfer_payee(&self, id: &str, account: &str, raw: &str) -> Option<bool> {
        Some(self.transfer_payees.get(id)?.get(account)?.contains(raw))
    }

    fn rank(&self, account: &str, id: &str, stamp: Option<&str>) -> Option<u8> {
        match stamp.zip(self.stamps.get(account).and_then(|ids| ids.get(id))) {
            Some((wanted, known)) => (wanted == known).then_some(0),
            None => Some(1),
        }
    }
}

/// Перевод — повтор уже записанного: перевод той же суммы в ту же дату между
/// теми же двумя счетами в том же направлении или эта строка банка, записанная
/// раньше обычной операцией. N-я такая строка файла — повтор, только если
/// таких записей не меньше N.
fn transfer_repeat(
    conn: &Connection,
    t: &TxnInput,
    plain: &TxnInput,
    raw: &str,
    known: &StatementTimes,
    stamps: &[(&str, Option<&str>, &str)],
    seen: &mut HashSet<RepeatSource>,
) -> Result<Option<RepeatSource>> {
    let to = t.to_account_id.as_deref().unwrap_or("");
    // Для зачисления из другой выписки to_parsed уже определил исходящий счёт.
    let rank = |id: &str| {
        stamps.iter().try_fold(0, |rank, (account, stamp, payee)| {
            if known.matches_transfer_payee(id, account, payee) == Some(false) {
                return None;
            }
            known.rank(account, id, *stamp).map(|side| rank + side)
        })
    };
    // Записанные переводы между этими счетами и удалённые вами загруженные переводы.
    let mut stmt = conn.prepare_cached(
        "SELECT id, 0 AS deleted, import_id IS NOT NULL AS imported
         FROM transactions WHERE type = 'transfer' AND date = ?1
           AND amount = ?4 AND account_id = ?2 AND to_account_id = ?3
           AND NOT EXISTS(SELECT 1 FROM tbank_roundings r WHERE r.transfer_id=transactions.id)
         UNION ALL
         SELECT id, 1, 1 FROM import_deleted WHERE kind = 'transfer' AND bank_date = ?1
           AND bank_amount = ?4 AND account_id = ?2 AND to_account_id = ?3
         ORDER BY deleted, imported, id",
    )?;
    let exact = stmt
        .query_map(params![t.date, t.account_id, to, t.amount], |r| {
            Ok(RepeatSource {
                id: r.get(0)?,
                deleted: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let choose = |v: Vec<RepeatSource>| {
        v.into_iter()
            .filter(|s| !seen.contains(s))
            .filter_map(|s| rank(&s.id).map(|r| (r, s)))
            .min_by_key(|(r, _)| *r)
            .map(|(_, s)| s)
    };
    let exact = choose(exact);
    let repeat = match exact {
        Some(source) => Some(source),
        None => {
            let counterpart = if plain.account_id == t.account_id {
                to
            } else {
                &t.account_id
            };
            let mut possible = Vec::new();
            for found in existing_sources(conn, plain, Some(raw), None)? {
                if found.source.deleted {
                    let previous: Option<String> = conn.query_row(
                        "SELECT to_account_id FROM import_deleted WHERE id = ?1",
                        [&found.source.id],
                        |r| r.get(0),
                    )?;
                    if previous.is_some_and(|id| id != counterpart) {
                        continue;
                    }
                } else {
                    let different: bool = conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM transactions WHERE id=?1 AND type='transfer'
                           AND (account_id<>?2 OR to_account_id<>?3))",
                        params![found.source.id, t.account_id, to],
                        |r| r.get(0),
                    )?;
                    if different {
                        continue;
                    }
                }
                possible.push(found.source);
            }
            choose(possible)
        }
    };
    if let Some(source) = &repeat {
        seen.insert(source.clone());
    }
    Ok(repeat)
}

/// Строка банка уже записана обычным расходом или доходом (до выбора второго
/// счёта или до 0.35, когда переводы своих денег так и записывались): эту
/// запись свежая выписка сделает переводом. Части чеков, возвраты, покупки с
/// возвратами и платежи по долгам не трогаем: такая строка просто пропускается. `taken` — записи, уже выбранные этим файлом.
fn plain_to_convert(
    conn: &Connection,
    plain: &TxnInput,
    raw: &str,
    taken: &HashSet<String>,
    times: &StatementTimes,
    stamp: Option<&str>,
) -> Result<Option<String>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT t.id FROM import_keys k JOIN transactions t ON t.id = k.transaction_id
         WHERE k.account_id = ?1 AND k.kind = ?2 AND k.bank_date = ?3 AND k.bank_amount = ?4
           AND {} = ?5 AND t.type = k.kind AND t.account_id = k.account_id
           AND t.split_id IS NULL AND t.refund = 0 AND t.debt_id IS NULL
           AND NOT EXISTS (SELECT 1 FROM transactions r WHERE r.refund_of = t.id)
         ORDER BY t.created_at, t.id",
        source_payee_sql()
    ))?;
    let ids = stmt
        .query_map(
            params![plain.account_id, plain.kind, plain.date, plain.amount, raw],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids
        .into_iter()
        .filter(|id| !taken.contains(id))
        .filter_map(|id| times.rank(&plain.account_id, &id, stamp).map(|r| (r, id)))
        .min_by_key(|(r, _)| *r)
        .map(|(_, id)| id))
}

/// Строка банка уже записана (не выбранной этим файлом) записью, которую
/// переводом сделать нельзя: часть чека, возврат, покупка с возвратом, платёж
/// по долгу или уже перевод. Тогда вторую сторону тоже не трогаем, иначе одна
/// сумма легла бы на счёт дважды.
fn plain_blocked(
    conn: &Connection,
    plain: &TxnInput,
    raw: &str,
    taken: &HashSet<String>,
    times: &StatementTimes,
    stamp: Option<&str>,
) -> Result<bool> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT k.transaction_id FROM import_keys k
         WHERE k.account_id = ?1 AND k.kind = ?2 AND k.bank_date = ?3 AND k.bank_amount = ?4
           AND {} = ?5",
        source_payee_sql()
    ))?;
    let ids = stmt
        .query_map(
            params![plain.account_id, plain.kind, plain.date, plain.amount, raw],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids
        .iter()
        .any(|id| !taken.contains(id) && times.rank(&plain.account_id, id, stamp).is_some()))
}

/// Запасной счёт относится ко всему файлу, карта — к фактическому счёту её строк.
pub(crate) fn remember(
    conn: &Connection,
    bank: Bank,
    ops: &[Op],
    rows: &[Parsed],
    account_id: Option<&str>,
) -> Result<()> {
    let mut map = remembered(conn)?;
    if let Some(id) = account_id {
        map.insert(bank.key().into(), id.into());
    }
    let existing: HashSet<String> = conn
        .prepare("SELECT id FROM accounts")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut card_accounts = HashMap::<&str, HashSet<&str>>::new();
    for (op, parsed) in ops.iter().zip(rows) {
        if parsed
            .row
            .account_id
            .as_ref()
            .is_none_or(|id| !existing.contains(id))
        {
            continue;
        }
        if let (Some(key), Some(id), None) = (
            discovery::source_key(bank, op),
            &parsed.row.account_id,
            &parsed.row.error,
        ) {
            map.insert(key, id.clone());
        }
        if let (Some(card), Some(id), None) = (&op.card, &parsed.row.account_id, &parsed.row.error)
        {
            card_accounts.entry(card).or_default().insert(id);
        }
    }
    for (card, ids) in card_accounts {
        let key = format!("{}:{card}", bank.key());
        if ids.len() == 1 {
            map.insert(key, ids.into_iter().next().unwrap().into());
        } else {
            map.remove(&key);
        }
    }
    settings::set(
        conn,
        "bank_accounts",
        &serde_json::to_string(&map).expect("json"),
    )
}

/// Куда отнести операцию выписки.
enum Cat {
    /// Готовая категория: id и получатель из правила.
    Found(String, Option<String>, &'static str),
    /// Категории банка нет в программе и похожей тоже: её создаст загрузка.
    New(String),
}

/// Категории банка «ни о чём»: по ним новую категорию не заводим.
const VAGUE: &[&str] = &["другое", "остальное", "прочее", "разное", "без категории"];

fn category(
    conn: &Connection,
    cats: &HashMap<(String, String), (String, String)>,
    lk: &crate::csv_import::Lookup,
    kind: &str,
    op: &Op,
) -> Result<Option<Cat>> {
    if let Some(rule) = rules::find(conn, &op.payee, kind)? {
        return Ok(Some(Cat::Found(rule.category_id, rule.payee, "По правилу")));
    }
    let hay = if op.own {
        op.category.to_lowercase()
    } else {
        format!("{} {}", op.category, op.payee).to_lowercase()
    };
    // Каждое имя ищем и по-новому, и по-старому (базы до 0.28 не переименованы).
    let legacy = |n: &str| {
        crate::categories::RENAMES
            .iter()
            .find(|r| r.0 == kind && r.3 == n)
            .map(|r| r.2)
    };
    let alias = |catch_all: bool| {
        ALIASES
            .iter()
            .filter(|(k, words, _)| *k == kind && (words == &[""]) == catch_all)
            .filter(|(_, words, _)| words.iter().any(|w| hay.contains(w)))
            .find_map(|(_, _, names)| {
                names.iter().find_map(|n| {
                    cats.get(&(kind.to_string(), n.to_lowercase())).or_else(|| {
                        legacy(n).and_then(|o| cats.get(&(kind.to_string(), o.to_lowercase())))
                    })
                })
            })
            .map(|(id, _)| {
                Cat::Found(
                    id.clone(),
                    None,
                    if catch_all {
                        "Категория по умолчанию"
                    } else {
                        "По описанию выписки"
                    },
                )
            })
    };
    if let Some(found) = alias(false) {
        return Ok(Some(found));
    }
    // Незнакомая категория банка — в похожую или новую, как при загрузке по шаблону.
    let bank = op.category.trim();
    if !bank.is_empty() && !VAGUE.contains(&bank.to_lowercase().as_str()) {
        if let Some((id, _)) = crate::csv_import::similar(lk, kind, bank) {
            return Ok(Some(Cat::Found(id, None, "Из выписки")));
        }
        if !bank.to_lowercase().starts_with("прочие") {
            return Ok(Some(Cat::New(bank.to_string())));
        }
    }
    Ok(alias(true))
}

/// Перевод между своими счетами или пополнение — не возврат покупки.
fn transfer_like(op: &Op) -> bool {
    transfer_group(op).is_some()
}

fn statement_days(date: &str) -> impl Iterator<Item = String> {
    crate::time::parse_date(date)
        .ok()
        .into_iter()
        .flat_map(|day| {
            (-crate::import_log::SAME_DAYS..=crate::import_log::SAME_DAYS).filter_map(
                move |offset| {
                    day.checked_add_signed(chrono::Duration::days(offset))
                        .map(|d| d.to_string())
                },
            )
        })
}

/// Операции выписки → строки предпросмотра, готовые операции и то, что
/// добавит загрузка: новые категории и возвраты покупок. `account_id` —
/// счёт, выбранный для этой выписки; без него — запомненный.
///
/// Возврат ищем на том же счёте по получателю и категории. Сумма не должна
/// превышать цену покупки, а зачисление не может предшествовать списанию.
pub(crate) fn to_parsed(
    conn: &Connection,
    bank: Bank,
    ops: &[Op],
    account_id: Option<&str>,
    self_id: Option<&str>,
) -> Result<(Vec<Parsed>, crate::csv_import::Extra)> {
    parse_with_transfers(
        conn,
        bank,
        ops,
        account_id,
        self_id,
        &BTreeMap::new(),
        false,
    )
}

/// Строки одной даты, суммы и валюты сопоставляются по возможным направлениям
/// между счетами. Тысячи одинаковых списаний и поступлений образуют две группы.
fn pair_bank_sides(
    ops: &[Op],
    accounts: &[Option<&Account>],
    groups: &[Option<&str>],
    amounts: &[Option<i64>],
    overrides: &crate::csv_import::TransferOverrides,
    own: impl Fn(usize) -> bool,
) -> (HashMap<usize, usize>, HashMap<usize, usize>) {
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    struct Leg<'a> {
        income: bool,
        account: &'a str,
        broker: bool,
        group: Option<&'a str>,
        counterpart: Option<&'a str>,
    }
    let mut buckets: BTreeMap<_, BTreeMap<_, Vec<usize>>> = BTreeMap::new();
    for (i, op) in ops
        .iter()
        .enumerate()
        .filter(|(i, op)| own(*i) && !op.date.is_empty())
    {
        let (Some(account), Some(amount)) = (accounts[i], amounts[i]) else {
            continue;
        };
        let leg = Leg {
            income: op.income,
            account: &account.id,
            broker: account.broker,
            // «Инвесткопилка» и «Пополнение инвестиций» могут быть разными
            // подписями двух сторон одного брокерского движения.
            group: if broker_movement(groups[i]) {
                Some("broker")
            } else {
                groups[i]
            },
            counterpart: overrides.get(&op.line).map(String::as_str),
        };
        buckets
            .entry((&op.date, amount, &account.currency))
            .or_default()
            .entry(leg)
            .or_default()
            .push(i);
    }
    let mut pair = HashMap::new();
    let mut second = HashMap::new();
    for mut classes in buckets.into_values() {
        for rows in classes.values_mut() {
            rows.sort_by_key(|&i| &ops[i].source_stamp);
        }
        let (debits, credits): (Vec<_>, Vec<_>) =
            classes.into_iter().partition(|(leg, _)| !leg.income);
        let mut options = vec![Vec::new(); debits.len()];
        let mut claims = vec![Vec::new(); credits.len()];
        for (i, (from, _)) in debits.iter().enumerate() {
            for (j, (to, _)) in credits.iter().enumerate() {
                if from.account != to.account
                    && (!broker_movement(from.group)
                        || !broker_movement(to.group)
                        || from.broker != to.broker
                        || from.counterpart.is_some()
                        || to.counterpart.is_some())
                    && (from.group == to.group
                        || ((from.broker != to.broker)
                            && ((from.group == Some("own") && broker_movement(to.group))
                                || (to.group == Some("own") && broker_movement(from.group))))
                        || from.counterpart.is_some()
                        || to.counterpart.is_some())
                    && from.counterpart.is_none_or(|id| id == to.account)
                    && to.counterpart.is_none_or(|id| id == from.account)
                {
                    options[i].push(j);
                    claims[j].push(i);
                }
            }
        }
        let out_counts: Vec<_> = debits.iter().map(|(_, rows)| rows.len()).collect();
        let in_counts: Vec<_> = credits.iter().map(|(_, rows)| rows.len()).collect();
        let mut left = out_counts.clone();
        let mut right = in_counts.clone();
        let mut directions = Vec::new();
        // В полном сопоставлении строка с единственным возможным счётом
        // вынуждена занять этот счёт. После вычитания количества может
        // открыться следующий однозначный счёт с любой стороны.
        fn forced(
            left: &[usize],
            right: &[usize],
            options: &[Vec<usize>],
        ) -> Option<(usize, usize, usize)> {
            for (i, &count) in left.iter().enumerate().filter(|(_, n)| **n > 0) {
                let mut available = options[i].iter().copied().filter(|&j| right[j] > 0);
                if let Some(j) = available.next() {
                    if available.next().is_none() && count <= right[j] {
                        return Some((i, j, count));
                    }
                }
            }
            None
        }
        while let Some((i, j, count)) = forced(&left, &right, &options)
            .or_else(|| forced(&right, &left, &claims).map(|(j, i, n)| (i, j, n)))
        {
            directions.push((i, j, count));
            left[i] -= count;
            right[j] -= count;
        }
        if left.iter().chain(&right).any(|&n| n > 0) {
            // Неполные выписки и циклы: выводы, опиравшиеся на полноту,
            // недействительны. Оставляем только взаимно однозначные группы.
            directions.clear();
            for (i, targets) in options.iter().enumerate() {
                if let [j] = targets.as_slice() {
                    if claims[*j].len() == 1 {
                        directions.push((i, *j, out_counts[i].min(in_counts[*j])));
                    }
                }
            }
        }
        let mut used_out = vec![0; debits.len()];
        let mut used_in = vec![0; credits.len()];
        for (i, j, count) in directions {
            for (&out, &inc) in debits[i].1[used_out[i]..]
                .iter()
                .zip(&credits[j].1[used_in[j]..])
                .take(count)
            {
                pair.insert(out, inc);
                second.insert(inc, out);
            }
            used_out[i] += count;
            used_in[j] += count;
        }
    }
    // При соседних банковских датах связываем лишь взаимно однозначные
    // строки между подтверждённым брокером и картой.
    let mut broker_rows: HashMap<_, Vec<usize>> = HashMap::new();
    let mut card_rows = Vec::new();
    for (i, op) in ops
        .iter()
        .enumerate()
        .filter(|(i, _)| own(*i) && !pair.contains_key(i) && !second.contains_key(i))
    {
        let Some((a, amount)) = accounts[i].zip(amounts[i]) else {
            continue;
        };
        if a.broker && (broker_movement(groups[i]) || groups[i] == Some("own")) {
            broker_rows
                .entry((a.currency.as_str(), amount, op.income, op.date.as_str()))
                .or_default()
                .push(i);
        } else if !a.investment && (broker_movement(groups[i]) || groups[i] == Some("own")) {
            card_rows.push((i, a, amount));
        }
    }
    let mut possible = Vec::new();
    let mut claims = HashMap::new();
    for (i, a, amount) in card_rows {
        let mut targets = Vec::new();
        for day in statement_days(&ops[i].date) {
            if let Some(rows) =
                broker_rows.get(&(a.currency.as_str(), amount, !ops[i].income, day.as_str()))
            {
                for &j in rows {
                    // Две общие подписи «между своими счетами» в разные дни
                    // связываем лишь при явном выборе второго счёта.
                    if (broker_movement(groups[i])
                        || broker_movement(groups[j])
                        || overrides.contains_key(&ops[i].line)
                        || overrides.contains_key(&ops[j].line))
                        && overrides
                            .get(&ops[i].line)
                            .is_none_or(|id| id == &accounts[j].unwrap().id)
                        && overrides.get(&ops[j].line).is_none_or(|id| id == &a.id)
                    {
                        targets.push(j);
                        *claims.entry(j).or_insert(0) += 1;
                    }
                }
            }
        }
        if let [j] = targets.as_slice() {
            possible.push((i, *j));
        }
    }
    for (i, j) in possible {
        if claims[&j] == 1 {
            let (debit, credit) = if ops[i].income { (j, i) } else { (i, j) };
            pair.insert(debit, credit);
            second.insert(credit, debit);
        }
    }
    (pair, second)
}

/// В частичной выписке могут оказаться списание одного и зачисление другого
/// перевода той же суммы. Две уже подтверждённые стороны знают свои операции.
fn known_transfer_sides(
    conn: &Connection,
    ops: &[Op],
    accounts: &[Option<&Account>],
    amounts: &[Option<i64>],
    times: &StatementTimes,
    overrides: &crate::csv_import::TransferOverrides,
    own: impl Fn(usize) -> bool,
) -> Result<HashMap<usize, (String, String)>> {
    let mut by_stamp: HashMap<_, Vec<(String, String)>> = HashMap::new();
    if !ops
        .iter()
        .any(|o| o.source_stamp.is_some() || broker_movement(transfer_group(o)))
        && !accounts.iter().flatten().any(|a| a.broker)
    {
        return Ok(HashMap::new());
    }
    let mut stmt = conn.prepare(
        "SELECT b.account_id,b.source_stamp,b.signed_amount,t.id,
                CASE WHEN b.account_id=t.account_id THEN t.to_account_id ELSE t.account_id END,b.bank_date,
                src.type='investment' OR dest.type='investment' FROM bank_legs b
         JOIN transactions t ON t.id=b.transaction_id AND t.type='transfer'
         JOIN accounts src ON src.id=t.account_id JOIN accounts dest ON dest.id=t.to_account_id
         WHERE b.account_id IN (t.account_id,t.to_account_id) AND (src.type='investment' OR dest.type='investment'
            OR (b.source_stamp IS NOT NULL AND EXISTS (SELECT 1 FROM bank_legs other WHERE other.transaction_id=t.id
                AND other.account_id<>b.account_id))) ORDER BY t.id DESC",
    )?;
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get(2)?,
            (r.get(3)?, r.get(4)?),
            r.get::<_, String>(5)?,
            r.get::<_, bool>(6)?,
        ))
    })? {
        let (account, stamp, amount, side, date, invest) = row?;
        if let Some(stamp) = stamp {
            by_stamp
                .entry((account.clone(), stamp, amount))
                .or_default()
                .push(side.clone());
        }
        if invest {
            by_stamp
                .entry((account, date, amount))
                .or_default()
                .push(side);
        }
    }
    let mut found = HashMap::new();
    let mut unmatched = Vec::new();
    for (i, op) in ops.iter().enumerate().filter(|(i, _)| own(*i)) {
        let Some((account, amount)) = accounts[i].zip(amounts[i]) else {
            continue;
        };
        let key = (
            account.id.clone(),
            op.source_stamp.clone().unwrap_or_else(|| op.date.clone()),
            if op.income { amount } else { -amount },
        );
        let Some(sides) = by_stamp.get_mut(&key) else {
            continue;
        };
        if let Some(pos) = sides.iter().rposition(|(id, other)| {
            times.matches_transfer_payee(id, &account.id, &op.payee) == Some(true)
                && overrides.get(&op.line).is_none_or(|id| id == other)
        }) {
            found.insert(i, sides.swap_remove(pos));
        } else if op.source_stamp.is_some() && op.bank_transfer && !overrides.contains_key(&op.line)
        {
            unmatched.push((i, key));
        }
    }
    // В выписке с меньшим числом счетов банк меняет формулировку
    // перевода. Сначала отдаём приоритет точным совпадениям всего файла.
    if !unmatched.is_empty() {
        let included: HashSet<_> = accounts.iter().flatten().map(|a| a.id.as_str()).collect();
        let mut unique = HashMap::new();
        for (i, key) in unmatched {
            unique
                .entry(key)
                .and_modify(|v| *v = None)
                .or_insert(Some(i));
        }
        for (key, i) in unique {
            let Some(i) = i else { continue };
            let [(id, other)] = by_stamp[&key].as_slice() else {
                continue;
            };
            if included.contains(other.as_str())
                || !overlap::paired_alias(conn, id, &key.0, other, &ops[i], times)?
            {
                continue;
            }
            found.insert(i, (id.clone(), other.clone()));
        }
    }
    Ok(found)
}

/// В другой выписке могла быть только одна фактическая сторона пополнения.
/// Ищем уже распознанный свой перевод по брокеру, направлению и сумме в его валюте.
/// При нескольких возможных переводах просим выбрать вторую карту.
fn previous_broker_side(
    conn: &Connection,
    broker: &str,
    on_broker: bool,
    op: &Op,
    amount: i64,
    reserved: &HashSet<String>,
    counterpart: Option<&str>,
) -> Result<Option<(String, String)>> {
    let signed = if op.income { -amount } else { amount };
    let mut query = conn.prepare_cached(
        "SELECT t.id,b.account_id,b.source_stamp
         FROM transactions t JOIN bank_legs b ON b.transaction_id=t.id
         WHERE abs(julianday(b.bank_date)-julianday(?1))<=?5 AND b.signed_amount=?2 AND (
             (?3 AND t.type='transfer' AND b.account_id<>?4
                AND (CASE WHEN ?2<0 THEN t.to_account_id ELSE t.account_id END)=?4
                AND NOT EXISTS (SELECT 1 FROM bank_legs other WHERE other.transaction_id=t.id AND other.account_id=?4))
             OR (NOT ?3 AND t.unpaired_own_transfer AND t.account_id=?4 AND b.account_id=?4))",
    )?;
    let mut found = BTreeMap::new();
    for row in query.query_map(
        params![
            op.date,
            signed,
            on_broker,
            broker,
            crate::import_log::SAME_DAYS
        ],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        },
    )? {
        let (id, account, stamp) = row?;
        if !reserved.contains(&id) && counterpart.is_none_or(|wanted| wanted == account) {
            found.insert(id, (account, stamp));
        }
    }
    if found.len() > 1
        && op.source_stamp.is_some()
        && found.values().any(|(_, stamp)| *stamp == op.source_stamp)
    {
        found.retain(|_, (_, stamp)| *stamp == op.source_stamp);
    }
    if found.len() > 1 {
        return Err(Error::Validation("рядом с этой датой несколько брокерских переводов той же суммы. Сверьте уже загруженные стороны перевода в журнале".into()));
    }
    Ok(found
        .into_iter()
        .next()
        .map(|(id, (account, _))| (id, account)))
}

pub(crate) fn parse_with_transfers(
    conn: &Connection,
    bank: Bank,
    ops: &[Op],
    account_id: Option<&str>,
    self_id: Option<&str>,
    overrides: &crate::csv_import::TransferOverrides,
    restore: bool,
) -> Result<(Vec<Parsed>, crate::csv_import::Extra)> {
    let archived = if bank == Bank::Tbank {
        accounts(conn, true)?
    } else {
        Vec::new()
    };
    let mut accounts = accounts(conn, false)?;
    let saved = remembered(conn)?;
    let archive = discovery::Archive {
        accounts: &archived,
        restore,
    };
    let mut discovery =
        discovery::discover(conn, bank, ops, &mut accounts, &saved, account_id, &archive)?;
    let lk = crate::csv_import::lookup(conn)?;
    let mut cats: HashMap<(String, String), (String, String)> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, kind, name FROM categories WHERE archived_at IS NULL ORDER BY parent_id IS NOT NULL, sort_order",
    )?;
    for r in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, kind, name) = r?;
        cats.entry((kind, name.to_lowercase()))
            .or_insert((id, name));
    }
    let by_id = |id: &str| accounts.iter().find(|a| a.id == id);
    let chosen = account_id
        .and_then(by_id)
        .or_else(|| saved.get(bank.key()).and_then(|id| by_id(id)));
    // Явный счёт выписки надёжнее запомненной карты: раньше в мультисчётных
    // выписках все карты ошибочно запоминались на одном запасном счёте.
    let account_of = |op: &Op| {
        if let Some(key) = discovery::source_key(bank, op) {
            return discovery.targets.get(&key).and_then(|id| by_id(id));
        }
        op.account
            .as_ref()
            .and_then(|name| {
                let name = name.trim().to_lowercase();
                accounts.iter().find(|a| a.lower == name)
            })
            .or_else(|| {
                op.card
                    .as_ref()
                    .and_then(|card| accounts.iter().find(|a| a.lower.contains(card.as_str())))
            })
            .or_else(|| {
                op.card.as_ref().and_then(|card| {
                    saved
                        .get(&format!("{}:{card}", bank.key()))
                        .and_then(|id| by_id(id))
                })
            })
            .or(chosen)
    };
    let amount_of = |op: &Op, minor: u32| money::parse_amount(&op.amount, minor).map(i64::abs);

    // Обе стороны перевода себе в одной выписке (выгрузка со всех счетов):
    // списание с одного счёта и поступление той же суммы в тот же день на
    // другой — один перевод. `pair[i] = j`: строка `j` — его вторая сторона.
    let source_ids: Vec<_> = ops
        .iter()
        .map(|op| account_of(op).map(|a| a.id.clone()))
        .collect();
    // У округлённой покупки свой перевод только у добавочной суммы. Даже
    // если в банке покупатель назвал её категорию «Переводы», цену сохраняем.
    let groups: Vec<_> = ops
        .iter()
        .zip(&source_ids)
        .map(|(op, source)| {
            if source
                .as_deref()
                .and_then(by_id)
                .is_some_and(|a| roundings::has_amount(op, a.minor))
            {
                None
            } else {
                transfer_group(op)
            }
        })
        .collect();
    if bank == Bank::Tbank {
        let mut dates = BTreeMap::new();
        for (i, op) in ops.iter().enumerate().filter(|(_, o)| !o.date.is_empty()) {
            let Some(source) = source_ids[i].as_deref().and_then(by_id) else {
                continue;
            };
            if source.investment
                || !(broker_movement(groups[i]) || roundings::has_amount(op, source.minor))
                || op
                    .currency
                    .as_ref()
                    .is_some_and(|cur| cur != &source.currency)
            {
                continue;
            }
            let first = dates
                .entry(source.currency.clone())
                .or_insert(op.date.as_str());
            *first = (*first).min(op.date.as_str());
        }
        discovery::plan_brokers(conn, dates, &mut accounts, &mut discovery, &archive)?;
    }
    let by_id = |id: &str| accounts.iter().find(|a| a.id == id);
    let self_acc = self_id.and_then(by_id);
    let accs: Vec<_> = source_ids
        .iter()
        .map(|id| id.as_deref().and_then(by_id))
        .collect();
    // Для покупки строковое исключение выбирает только назначение округления.
    let (rounding_overrides, overrides): (crate::csv_import::TransferOverrides, _) = overrides
        .iter()
        .map(|(&line, id)| (line, id.clone()))
        .partition(|(line, _)| {
            ops.binary_search_by_key(line, |o| o.line).is_ok_and(|i| {
                accs[i]
                    .is_some_and(|a| groups[i].is_none() && roundings::has_amount(&ops[i], a.minor))
            })
        });
    let overrides: &crate::csv_import::TransferOverrides = &overrides;
    let mut remaining = overrides.len();
    for (i, op) in ops.iter().enumerate() {
        if let Some(id) = overrides.get(&op.line) {
            remaining -= 1;
            if groups[i].is_none() {
                return Err(Error::Validation(format!(
                    "строка {} не является переводом или пополнением",
                    op.line
                )));
            }
            if !id.is_empty()
                && id != crate::csv_import::UNPAIRED_OWN
                && !by_id(id)
                    .zip(accs[i])
                    .is_some_and(|(other, a)| other.id != a.id && other.currency == a.currency)
            {
                return Err(Error::Validation(format!(
                    "строка {}: выберите другой активный свой счёт в той же валюте",
                    op.line
                )));
            }
        }
    }
    if remaining != 0 {
        return Err(Error::Validation(
            "выбранной строки нет в этой выписке".into(),
        ));
    }
    let own = |i: usize| {
        overrides.get(&ops[i].line).map_or_else(
            || groups[i].is_some_and(|group| group != "other"),
            |id| !id.is_empty(),
        )
    };
    let amounts: Vec<Option<i64>> = ops
        .iter()
        .zip(&accs)
        .map(|(op, a)| {
            a.filter(|a| op.currency.as_ref().is_none_or(|c| *c == a.currency))
                .and_then(|a| amount_of(op, a.minor).ok())
                .filter(|amount| *amount > 0)
        })
        .collect();
    let times = StatementTimes::load(conn, ops)?;
    let known = known_transfer_sides(conn, ops, &accs, &amounts, &times, overrides, own)?;
    // При повторном импорте личный выбор «Доход / расход» у известной строки
    // остаётся в силе, в том числе если новая выписка содержит встречную сторону.
    let mut keep_separate = HashSet::new();
    let mut previous_one_side = HashSet::new();
    let source_payee = source_payee_sql();
    let mut saved_plain = conn.prepare_cached(&format!(
        "SELECT EXISTS(SELECT 1 FROM import_keys k JOIN transactions t ON t.id=k.transaction_id
         LEFT JOIN bank_legs b ON b.transaction_id=t.id AND b.account_id=k.account_id
         WHERE k.account_id=?1 AND k.kind=?2 AND k.bank_date=?3 AND k.bank_amount=?4 AND {source_payee}=?5
         AND t.type=k.kind AND NOT t.unpaired_own_transfer
         AND (?6 IS NULL OR b.source_stamp IS NULL OR b.source_stamp=?6))
         OR EXISTS(SELECT 1 FROM transactions t WHERE t.account_id=?1 AND t.type=?2
             AND t.import_id IS NULL AND (
                (t.date=?3 AND t.amount=?4 AND t.payee=?5)
                OR EXISTS (SELECT 1 FROM import_links l WHERE l.transaction_id=t.id AND l.account_id=?1
                    AND l.kind=?2 AND l.bank_date=?3 AND l.bank_amount=?4 AND {source_payee}=?5)
                OR EXISTS (SELECT 1 FROM bank_legs b WHERE b.transaction_id=t.id AND b.account_id=?1
                    AND b.bank_date=?3 AND b.signed_amount=CASE ?2 WHEN 'income' THEN ?4 ELSE -?4 END
                    AND b.source_stamp=?6)))",
    ))?;
    if self_id.is_none() {
        let mut saved_one = conn.prepare_cached(&format!(
            "SELECT EXISTS(SELECT 1 FROM transactions t JOIN bank_legs b ON b.transaction_id=t.id
             WHERE t.unpaired_own_transfer AND b.account_id=?1 AND b.bank_date=?2 AND b.signed_amount=?3
               AND (?4 IS NULL OR b.source_stamp IS NULL OR b.source_stamp=?4)
               AND (t.payee=?5 OR EXISTS(SELECT 1 FROM import_keys k WHERE k.transaction_id=t.id AND k.account_id=?1 AND {source_payee}=?5)
                    OR EXISTS(SELECT 1 FROM import_links l WHERE l.transaction_id=t.id AND l.account_id=?1 AND {source_payee}=?5)))"))?;
        for (i, op) in ops
            .iter()
            .enumerate()
            .filter(|(i, op)| own(*i) && !overrides.contains_key(&op.line))
        {
            let Some((a, amount)) = accs[i].zip(amounts[i]) else {
                continue;
            };
            let kind = if op.income { "income" } else { "expense" };
            if (broker_movement(groups[i]) || (a.broker && groups[i] == Some("own")))
                && saved_one.query_row(
                    params![
                        a.id,
                        op.date,
                        if op.income { amount } else { -amount },
                        op.source_stamp,
                        op.payee
                    ],
                    |r| r.get(0),
                )?
            {
                previous_one_side.insert(i);
            }
            if saved_plain.query_row(
                params![a.id, kind, op.date, amount, op.payee, op.source_stamp],
                |r| r.get(0),
            )? {
                keep_separate.insert(i);
            }
        }
    }
    let (mut pair, mut second) = pair_bank_sides(ops, &accs, &groups, &amounts, overrides, |i| {
        // Исходящая сторона в другой банк не может стать парой к приходу на
        // другую карту этой выписки. Выбор без второго счёта тоже односторонний.
        own(i)
            && groups[i] != Some("externalOwn")
            && overrides
                .get(&ops[i].line)
                .is_none_or(|id| id != crate::csv_import::UNPAIRED_OWN)
            && !known.contains_key(&i)
            && !keep_separate.contains(&i)
    });
    let mut prior_debits = HashMap::new();
    for (&i, (id, _)) in &known {
        if !ops[i].income {
            prior_debits.insert(id, i);
        }
    }

    // Не достраиваем встречную сторону, если в самом файле уже есть
    // фактическое движение другой стороны в той же валюте на ту же сумму,
    // но однозначно сопоставить строки не удалось.
    let unresolved_sides: HashSet<_> = ops
        .iter()
        .enumerate()
        .filter(|(i, _)| !pair.contains_key(i) && !second.contains_key(i) && !known.contains_key(i))
        .filter_map(|(i, op)| {
            let (a, amount) = accs[i].zip(amounts[i])?;
            (broker_movement(groups[i]) || groups[i] == Some("own")).then_some((
                a.id.as_str(),
                op.date.as_str(),
                amount,
                op.income,
            ))
        })
        .collect();
    let has_other_side = |op: &Op, other: &Account, amount: i64| {
        statement_days(&op.date).any(|day| {
            unresolved_sides.contains(&(other.id.as_str(), day.as_str(), amount, !op.income))
        })
    };
    for (&i, (id, _)) in &known {
        if let Some(&j) = prior_debits.get(id).filter(|_| ops[i].income) {
            pair.insert(j, i);
            second.insert(i, j);
        }
    }

    let mut out = Vec::new();
    let mut extra = crate::csv_import::Extra {
        needs_fallback_account: discovery.needs_fallback,
        planned_accounts: discovery.planned,
        accounts_to_restore: discovery.restore,
        ..Default::default()
    };
    let mut transfer_seen = HashSet::new();
    let mut previous_seen = HashMap::new();
    let mut previous = conn.prepare_cached(&format!(
        "WITH sides AS (
            SELECT transaction_id FROM import_links WHERE account_id=?1 AND kind=?2
             AND bank_date=?3 AND bank_amount=?4 AND {source_payee}=?5
            UNION SELECT transaction_id FROM import_keys WHERE account_id=?1 AND kind=?2
             AND bank_date=?3 AND bank_amount=?4 AND {source_payee}=?5
        ) SELECT CASE WHEN t.account_id=?1 THEN t.to_account_id ELSE t.account_id END
          FROM sides JOIN transactions t ON t.id=sides.transaction_id WHERE t.type='transfer'
          AND (?7 IS NULL OR NOT EXISTS (SELECT 1 FROM bank_legs b WHERE b.transaction_id=t.id
            AND b.account_id=?1 AND b.source_stamp<>?7))
          ORDER BY t.created_at,t.id LIMIT 1 OFFSET ?6",
    ))?;
    let mut transfer_sources = Vec::new();
    let mut converting: HashSet<String> = HashSet::new();
    let mut used_broker_sides = HashSet::new();
    let has_purchase = |i: usize, t: &TxnInput, parsed: Option<&[Parsed]>| -> Result<bool> {
        let op = &ops[i];
        let matches = |(j, p): &(usize, &Op)| {
            !p.income
                && p.payee == op.payee
                && p.category == op.category
                && p.card == op.card
                && p.account == op.account
                && p.currency == op.currency
                && source_ids[*j] == source_ids[i]
                && !p.date.is_empty()
                && p.date <= op.date
                && p.source_stamp
                    .as_ref()
                    .zip(op.source_stamp.as_ref())
                    .is_none_or(|(a, b)| a <= b)
                && amounts[*j].is_some_and(|a| a >= t.amount)
        };
        for (j, p) in ops.iter().enumerate().filter(matches) {
            let Some(rows) = parsed else { return Ok(true) };
            if rows[j].row.unpaired_own_transfer || rows[j].row.error.is_some() {
                continue;
            }
            if rows[j].input.as_ref().is_some_and(|q| q.kind == "expense") {
                return Ok(true);
            }
            // Точное совпадение с ручным расходом уже лишилось input, но
            // получит банковскую сторону при сохранении этой же выписки.
            if let Some((account, id)) = &rows[j].repeat_source {
                let eligible: bool = conn
                    .prepare_cached(
                        "SELECT EXISTS(SELECT 1 FROM transactions m
                     WHERE m.id=?1 AND m.account_id=?2 AND m.type='expense' AND m.status='cleared'
                       AND m.import_id IS NULL AND m.date=?3 AND m.payee=?4 AND m.amount=?5
                       AND m.debt_id IS NULL AND m.split_id IS NULL AND m.spread_months IS NULL
                       AND NOT m.unpaired_own_transfer AND NOT m.refund
                       AND m.amount-coalesce((SELECT sum(r.amount) FROM transactions r
                                              WHERE r.refund_of=m.id),0)>=?6)",
                    )?
                    .query_row(
                        params![id, account, p.date, p.payee, amounts[j], t.amount],
                        |r| r.get(0),
                    )?;
                if eligible {
                    return Ok(true);
                }
            }
        }
        Ok(bank != Bank::Tbank
            && t.category_id.is_some()
            && purchase_for(conn, t, RefundSource::Statement)?.is_some())
    };
    for (i, op) in ops.iter().enumerate() {
        let account = accs[i];
        let mut row = Row {
            line: op.line,
            date: op.date.clone(),
            kind: if op.income {
                "Доход"
            } else {
                "Расход"
            }
            .into(),
            account: account.map(|a| a.name.clone()).unwrap_or_default(),
            account_id: account.map(|a| a.id.clone()),
            amount: op.amount.clone(),
            category: String::new(),
            payee: op.payee.clone(),
            error: None,
            duplicate: false,
            linked_to: None,
            category_source: None,
            source_note: None,
            maybe: 0,
            time_conflict: None,
            to_transfer: false,
            unpaired_own_transfer: false,
            owner_source: None,
            transfer_group: groups[i],
            rounding: None,
            rounding_currency: None,
        };
        if let Some(&first) = second.get(&i) {
            row.kind = "Перевод".into();
            row.category = format!("вторая сторона строки {}", ops[first].line);
            row.duplicate = true;
            out.push(Parsed {
                bank_legs: Vec::new(),
                transfer_sides: Vec::new(),
                row,
                input: None,
                spending_exclusion: None,
                purchase_key: None,
                raw_payee: Some(op.payee.clone()),
                convert: None,
                repeat_source: None,
                rounding: None,
            });
            continue;
        }
        let mut new_cat: Option<String> = None;
        let mut convert: Option<(String, Option<String>)> = None;
        let mut refund = false;
        let mut deferred_refund = false;
        let mut transfer: Option<String> = None;
        let mut prior_broker_credit = None;
        let mut confirmed_move = None;
        let checked = (|| -> std::result::Result<TxnInput, String> {
            if op.date.is_empty() {
                return Err("не удалось прочитать дату".into());
            }
            let account = account.ok_or_else(|| {
                discovery::source_key(bank, op)
                    .and_then(|k| discovery.errors.get(&k).map(|issue| issue.message.clone()))
                    .unwrap_or_else(|| "выберите счёт для этой выписки".into())
            })?;
            if let Some(cur) = op.currency.as_deref().filter(|c| *c != account.currency) {
                return Err(format!(
                    "сумма в {cur}, а счёт «{}» в {}",
                    account.name, account.currency
                ));
            }
            let amount =
                amount_of(op, account.minor).map_err(|_| format!("сумма «{}»", op.amount))?;
            if amount == 0 {
                // Нулевую строку по-прежнему показываем в проверке. Для сверки
                // она безопасна, только если нет ни округления, ни списания.
                let zero = |raw: &str| {
                    matches!(
                        money::parse_amount(&raw.replace('−', "-"), account.minor),
                        Ok(0)
                    )
                };
                if bank == Bank::Tbank
                    && op.rounding.as_deref().is_none_or(zero)
                    && op.rounded_total.as_deref().is_none_or(zero)
                {
                    extra.zero_movements.insert(op.line);
                }
                return Err("сумма равна нулю".into());
            }
            let input = |kind: &str, cat: &Cat| TxnInput {
                kind: kind.into(),
                date: op.date.clone(),
                account_id: account.id.clone(),
                amount,
                category_id: match cat {
                    Cat::Found(id, ..) => Some(id.clone()),
                    Cat::New(_) => None,
                },
                to_account_id: None,
                to_amount: None,
                payee: match cat {
                    Cat::Found(_, Some(p), _) => Some(p.clone()),
                    _ => None,
                }
                .or_else(|| Some(op.payee.clone()).filter(|p| !p.is_empty())),
                note: None,
            };
            // Перевод себе: вторая сторона в этой же выписке или выбранный второй счёт.
            if own(i) {
                let remembered_side = if self_id.is_none()
                    && !pair.contains_key(&i)
                    && !overrides.contains_key(&op.line)
                {
                    let kind = if op.income { "income" } else { "expense" };
                    let nth = previous_seen
                        .entry((
                            &op.date,
                            &account.id,
                            op.income,
                            amount,
                            &op.payee,
                            &op.source_stamp,
                        ))
                        .or_insert(0_i64);
                    let id = previous
                        .query_row(
                            params![
                                account.id,
                                kind,
                                op.date,
                                amount,
                                op.payee,
                                *nth,
                                op.source_stamp
                            ],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()
                        .map_err(|e| e.to_string())?;
                    *nth += 1;
                    id
                } else {
                    None
                };
                let mut inferred = None;
                if bank == Bank::Tbank
                    && (broker_movement(groups[i]) || (account.broker && groups[i] == Some("own")))
                    && self_id.is_none()
                    && !pair.contains_key(&i)
                    && !known.contains_key(&i)
                    && !keep_separate.contains(&i)
                    && !previous_one_side.contains(&i)
                    && !overrides.contains_key(&op.line)
                    && remembered_side.is_none()
                {
                    if account.broker {
                        if let Some((id, from)) = previous_broker_side(
                            conn,
                            &account.id,
                            true,
                            op,
                            amount,
                            &used_broker_sides,
                            None,
                        )
                        .map_err(|e| e.to_string())?
                        {
                            inferred = by_id(&from);
                            used_broker_sides.insert(id.clone());
                            confirmed_move = Some(id);
                        }
                    } else if !account.investment {
                        if let Some(issue) = discovery.blocked_brokers.get(&account.currency) {
                            return Err(issue.message.clone());
                        }
                        let mut brokers = accounts
                            .iter()
                            .filter(|a| a.broker && a.currency == account.currency);
                        if let Some(broker) = brokers.next().filter(|_| brokers.next().is_none()) {
                            if !has_other_side(op, broker, amount) {
                                inferred = Some(broker);
                            }
                        }
                    }
                }
                let ends = match pair.get(&i) {
                    Some(&j) => accs[j].map(|to| (account, to)),
                    None => overrides
                        .get(&op.line)
                        .or_else(|| known.get(&i).map(|(_, other)| other))
                        .map(|id| by_id(id))
                        .unwrap_or_else(|| {
                            remembered_side
                                .as_deref()
                                .and_then(by_id)
                                .or(self_acc)
                                .or(inferred)
                        })
                        .filter(|s| s.id != account.id && s.currency == account.currency)
                        .map(|s| {
                            if op.income {
                                (s, account)
                            } else {
                                (account, s)
                            }
                        }),
                };
                if let Some((from, to)) = ends {
                    let other = if op.income { from } else { to };
                    let new_broker_side = bank == Bank::Tbank
                        && !pair.contains_key(&i)
                        && remembered_side.is_none()
                        && !known.contains_key(&i);
                    if new_broker_side
                        && account.broker
                        && !other.investment
                        && (broker_movement(groups[i]) || groups[i] == Some("own"))
                        && confirmed_move.is_none()
                    {
                        if let Some((id, _)) = previous_broker_side(
                            conn,
                            &account.id,
                            true,
                            op,
                            amount,
                            &used_broker_sides,
                            Some(&other.id),
                        )
                        .map_err(|e| e.to_string())?
                        {
                            used_broker_sides.insert(id.clone());
                            confirmed_move = Some(id);
                        }
                    } else if new_broker_side
                        && (broker_movement(groups[i]) || groups[i] == Some("own"))
                        && !account.investment
                        && other.broker
                    {
                        prior_broker_credit = previous_broker_side(
                            conn,
                            &other.id,
                            false,
                            op,
                            amount,
                            &converting,
                            None,
                        )
                        .map_err(|e| e.to_string())?
                        .map(|(id, _)| id);
                    }
                    if new_broker_side
                        && (account.broker || other.broker)
                        && (broker_movement(groups[i]) || groups[i] == Some("own"))
                        && confirmed_move.is_none()
                        && prior_broker_credit.is_none()
                        && has_other_side(op, other, amount)
                    {
                        return Err("в этой выписке несколько возможных сторон перевода. Оставьте фактические движения без второго счёта или уточните встречные строки".into());
                    }
                    transfer = Some(if op.income {
                        format!("из «{}»", from.name)
                    } else {
                        format!("на «{}»", to.name)
                    });
                    return Ok(TxnInput {
                        kind: "transfer".into(),
                        date: op.date.clone(),
                        account_id: from.id.clone(),
                        amount,
                        category_id: None,
                        to_account_id: Some(to.id.clone()),
                        to_amount: None,
                        payee: None,
                        note: None,
                    });
                }
                row.unpaired_own_transfer =
                    self_id != Some("") || overrides.get(&op.line).is_some_and(|id| !id.is_empty());
            }
            // Возврат покупки: та же категория банка и тот же получатель.
            if op.income && !transfer_like(op) && !op.category.trim().is_empty() {
                if let Some(cat) =
                    category(conn, &cats, &lk, "expense", op).map_err(|e| e.to_string())?
                {
                    let as_purchase = input("expense", &cat);
                    // При загрузке частями решение зависит от всех доступных
                    // покупок и подтверждается после сохранения строк выписки.
                    let previous = if bank == Bank::Tbank {
                        late_refunds::Source {
                            account: &as_purchase.account_id,
                            payee: &op.payee,
                            amount: as_purchase.amount,
                            date: &op.date,
                            stamp: op.source_stamp.as_deref(),
                            category: &op.category,
                        }
                        .purchases(conn, "")
                        .map_err(|e| e.to_string())?
                        .len()
                    } else {
                        0
                    };
                    if previous > 0 {
                        deferred_refund = true;
                        row.kind = if previous == 1 {
                            "Возврат"
                        } else {
                            "Уточнить возврат"
                        }
                        .into();
                    }
                    if previous == 0
                        && has_purchase(i, &as_purchase, None).map_err(|e| e.to_string())?
                    {
                        refund = true;
                        let mut t = as_purchase;
                        // Повтор возврата ищется среди поступлений: так он записан.
                        t.kind = "income".into();
                        if let Cat::New(name) = cat {
                            new_cat = Some(name);
                        }
                        return Ok(t);
                    }
                }
            }
            let kind = if op.income { "income" } else { "expense" };
            let cat = category(conn, &cats, &lk, kind, op)
                .map_err(|e| e.to_string())?
                .ok_or("нет подходящей категории: добавьте «Прочие расходы» или правило")?;
            let t = input(kind, &cat);
            row.category_source = match cat {
                Cat::New(name) => {
                    new_cat = Some(name);
                    Some("Из выписки")
                }
                Cat::Found(_, _, source) => Some(source),
            };
            Ok(t)
        })();
        let input = match checked {
            Ok(input) => {
                row.category = match &new_cat {
                    Some(name) => format!("{name} (новая)"),
                    None => cats
                        .values()
                        .find(|(id, _)| Some(id) == input.category_id.as_ref())
                        .map(|c| c.1.clone())
                        .unwrap_or_default(),
                };
                if refund {
                    row.kind = "Возврат".into();
                    row.category_source = Some("Из покупки");
                }
                if let Some(p) = &input.payee {
                    row.payee = p.clone();
                }
                let repeat = match &transfer {
                    Some(to) => {
                        row.kind = "Перевод".into();
                        row.category = to.clone();
                        // Та же строка банка, записанная раньше расходом или доходом.
                        let plain = TxnInput {
                            kind: if op.income { "income" } else { "expense" }.into(),
                            account_id: account.map(|a| a.id.clone()).unwrap_or_default(),
                            to_account_id: None,
                            payee: Some(op.payee.clone()),
                            ..input.clone()
                        };
                        let stamps: Vec<_> = std::iter::once(i)
                            .chain(pair.get(&i).copied())
                            .map(|side| {
                                (
                                    accs[side].expect("validated account").id.as_str(),
                                    ops[side].source_stamp.as_deref(),
                                    ops[side].payee.as_str(),
                                )
                            })
                            .collect();
                        let actual = confirmed_move
                            .take()
                            .or_else(|| known.get(&i).map(|(id, _)| id.clone()));
                        let repeat = if let Some(id) = actual {
                            let source = RepeatSource { id, deleted: false };
                            transfer_seen.insert(source.clone());
                            Some(source)
                        } else {
                            transfer_repeat(
                                conn,
                                &input,
                                &plain,
                                &op.payee,
                                &times,
                                &stamps,
                                &mut transfer_seen,
                            )?
                        };
                        // Вторая сторона из этой же выписки, записанная раньше
                        // отдельно доходом на другом своём счёте.
                        let mut blocked = false;
                        let other = match pair.get(&i) {
                            Some(&j) => match (accs[j], amounts[j]) {
                                (Some(to), Some(amount)) => {
                                    let side = TxnInput {
                                        kind: "income".into(),
                                        date: ops[j].date.clone(),
                                        account_id: to.id.clone(),
                                        amount,
                                        category_id: None,
                                        to_account_id: None,
                                        to_amount: None,
                                        payee: None,
                                        note: None,
                                    };
                                    let id = plain_to_convert(
                                        conn,
                                        &side,
                                        &ops[j].payee,
                                        &converting,
                                        &times,
                                        ops[j].source_stamp.as_deref(),
                                    )?;
                                    blocked = id.is_none()
                                        && plain_blocked(
                                            conn,
                                            &side,
                                            &ops[j].payee,
                                            &converting,
                                            &times,
                                            ops[j].source_stamp.as_deref(),
                                        )?;
                                    id
                                }
                                _ => None,
                            },
                            None if repeat.is_none() => prior_broker_credit.take(),
                            None => None,
                        };
                        let mine = plain_to_convert(
                            conn,
                            &plain,
                            &op.payee,
                            &converting,
                            &times,
                            op.source_stamp.as_deref(),
                        )?;
                        blocked = blocked
                            || (mine.is_none()
                                && plain_blocked(
                                    conn,
                                    &plain,
                                    &op.payee,
                                    &converting,
                                    &times,
                                    op.source_stamp.as_deref(),
                                )?);
                        convert = match mine {
                            // Одна из сторон записана так, что переводом её не
                            // сделать (например, покупка с возвратом): обе
                            // записи остаются как были.
                            _ if blocked => None,
                            Some(id) => Some((id, other)),
                            // Записана только вторая сторона: переводом станет она.
                            None => other.map(|id| (id, None)),
                        };
                        if let Some(source) = repeat.filter(|_| convert.is_none()) {
                            if !source.deleted {
                                transfer_sources.push((i, source.id.clone()));
                                if let Some(&j) = pair.get(&i) {
                                    transfer_sources.push((j, source.id));
                                }
                            }
                            true
                        } else {
                            false
                        }
                    }
                    None => false,
                };
                if repeat {
                    row.duplicate = true;
                    None
                } else {
                    Some(input)
                }
            }
            Err(e) => {
                row.error = Some(e);
                None
            }
        };
        if let Some((id, other)) = &convert {
            converting.insert(id.clone());
            converting.extend(other.clone());
            row.to_transfer = true;
        }
        if input.is_some() && convert.is_none() {
            let kind = if op.income && !refund {
                "income"
            } else {
                "expense"
            };
            if let Some(name) = new_cat {
                extra
                    .categories
                    .push((out.len(), crate::csv_import::NewCategory::top(kind, &name)));
            }
            if refund || deferred_refund {
                extra.refunds.push(crate::csv_import::RefundRow {
                    index: out.len(),
                    deferred: deferred_refund,
                    budget_date: None,
                    excluded: None,
                    purchase_key: None,
                });
            }
        }
        let mut transfer_sides = Vec::new();
        if transfer.is_some() && (input.is_some() || row.duplicate) {
            for side in std::iter::once(i).chain(pair.get(&i).copied()) {
                transfer_sides.push(crate::import_log::BankSide {
                    account_id: accs[side].expect("validated transfer account").id.clone(),
                    kind: if ops[side].income {
                        "income"
                    } else {
                        "expense"
                    },
                    payee: ops[side].payee.clone(),
                });
            }
        }
        out.push(Parsed {
            bank_legs: Vec::new(),
            transfer_sides,
            row,
            input,
            spending_exclusion: None,
            purchase_key: None,
            raw_payee: Some(op.payee.clone()),
            convert,
            repeat_source: None,
            rounding: None,
        });
    }
    for (i, id) in transfer_sources {
        if let Some(account) = accs[i] {
            out[i].repeat_source = Some((account.id.clone(), id));
        }
    }
    mark_repeats(conn, &mut out, &mut extra, bank, ops, &times)?;
    if bank == Bank::Tbank {
        roundings::plan(
            conn,
            ops,
            &accs,
            &accounts,
            &rounding_overrides,
            &discovery.blocked_brokers,
            &mut out,
        )?;
        // После проверки округлений покупка могла выбыть. В таком случае
        // исключаем и зависимый возврат, чтобы загрузить остальные строки.
        for refund in &extra.refunds {
            if refund.deferred {
                continue;
            }
            let i = refund.index;
            let Some(input) = &out[i].input else {
                continue;
            };
            if !has_purchase(i, input, Some(&out))? {
                out[i].row.error = Some(
                    "Для возврата нет подходящей покупки на этом счёте. Проверьте строки с ошибками."
                        .into(),
                );
                out[i].input = None;
            }
        }
        extra.categories.retain(|(i, _)| out[*i].input.is_some());
        extra.refunds.retain(|r| out[r.index].input.is_some());
        for (i, op) in ops.iter().enumerate() {
            if out[i].row.error.is_some() {
                continue;
            }
            let Some((account, amount)) = accs[i].zip(amounts[i]) else {
                continue;
            };
            let target = second.get(&i).copied().unwrap_or(i);
            if out[target].input.is_some() || out[target].repeat_source.is_some() {
                let leg = crate::bank_analytics::BankLeg {
                    source_stamp: op.source_stamp.clone(),
                    account_id: account.id.clone(),
                    date: op.date.clone(),
                    signed_amount: if op.income { amount } else { -amount },
                    category: op.category.clone(),
                    in_analytics: op.in_analytics,
                };
                if let Some((_, id)) = &out[target].repeat_source {
                    if !crate::bank_analytics::needs_update(conn, id, &leg)? {
                        continue;
                    }
                }
                out[target].bank_legs.push(leg);
            }
        }
    }
    if bank == Bank::Tbank {
        crate::bank_analytics::clarification::plan_import(conn, &mut out, overrides)?;
    }
    // Счёт без единственной сохраняемой операции в этой загрузке не нужен.
    let used_accounts: HashSet<&str> = out
        .iter()
        .filter_map(|p| p.input.as_ref())
        .flat_map(|t| std::iter::once(t.account_id.as_str()).chain(t.to_account_id.as_deref()))
        .chain(
            out.iter()
                .filter_map(|p| p.rounding.as_ref().map(|r| r.target.as_str())),
        )
        .collect();
    extra
        .planned_accounts
        .retain(|a| used_accounts.contains(a.id.as_str()));
    extra
        .accounts_to_restore
        .retain(|a| used_accounts.contains(a.id.as_str()));
    extra.account_issues = discovery.errors.into_values().collect();
    extra
        .account_issues
        .extend(discovery.blocked_brokers.into_values().filter(|issue| {
            out.iter()
                .any(|p| p.row.error.as_ref() == Some(&issue.message))
        }));
    // При повторной загрузке показываем выбор, уже сохранённый в журнале,
    // включая ручную смену типа после первого импорта.
    let mut stored = conn.prepare_cached(
        "SELECT t.type, a.name, a.id, b.name, c.name, t.unpaired_own_transfer FROM transactions t
         JOIN accounts a ON a.id=t.account_id LEFT JOIN accounts b ON b.id=t.to_account_id
         LEFT JOIN categories c ON c.id=t.category_id WHERE t.id=?1",
    )?;
    for parsed in &mut out {
        let Some((account, id)) = &parsed.repeat_source else {
            continue;
        };
        if parsed.row.transfer_group.is_none() {
            continue;
        }
        let saved = stored
            .query_row([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, bool>(5)?,
                ))
            })
            .optional()?;
        if let Some((kind, from, from_id, to, category, unpaired_own)) = saved {
            parsed.row.unpaired_own_transfer = unpaired_own;
            match kind.as_str() {
                "transfer" => {
                    parsed.row.kind = "Перевод".into();
                    parsed.row.category = if from_id == *account {
                        format!("на «{}»", to.unwrap_or_default())
                    } else {
                        format!("из «{from}»")
                    };
                }
                "income" | "expense" => {
                    parsed.row.kind = if kind == "income" {
                        "Доход"
                    } else {
                        "Расход"
                    }
                    .into();
                    parsed.row.category = category.unwrap_or_default();
                }
                _ => continue,
            }
            parsed.row.category_source = Some("Из сохранённой операции");
        }
    }
    Ok((out, extra))
}

/// Такая операция уже есть: та же дата, счёт, тип, сумма и получатель —
/// или эта строка выписки уже связана с записанной вручную операцией.
/// Разбитый чек считается одной операцией на сумму всех его частей: после
/// разбивки повторная выписка не добавит покупку второй раз.
#[cfg(test)]
pub(crate) fn exists(conn: &Connection, t: &TxnInput) -> Result<bool> {
    Ok(!existing_sources(conn, t, None, None)?.is_empty())
}

/// Один источник повтора — операция, группа чека или сохранённый ключ удаления.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RepeatSource {
    deleted: bool,
    id: String,
}

struct RepeatMatch {
    source: RepeatSource,
    exact: bool,
}

/// Уже записанные источники для строки выписки. Точный исходный получатель
/// выбирается раньше записи, которая совпала только с названием после правил.
fn existing_sources(
    conn: &Connection,
    t: &TxnInput,
    raw: Option<&str>,
    unpaired_own: Option<bool>,
) -> Result<Vec<RepeatMatch>> {
    // После ключа строки обычного CSV может храниться получатель из файла.
    // Сумма и дата без непустого совпадающего имени здесь недостаточны.
    let same_raw = format!(
        "({} = coalesce(nullif(?6, ''), nullif(?5, '')))",
        source_payee_sql()
    );
    let same_payee =
        format!("(bank_payee IN (coalesce(?5, ''), coalesce(?6, ?5, '')) OR {same_raw})");
    let sql = format!(
        "WITH links AS (
            SELECT l.transaction_id, t.split_id, CASE WHEN {same_raw} THEN 0 ELSE 1 END AS priority
            FROM import_links l
            JOIN transactions t ON t.id = l.transaction_id
            WHERE l.account_id = ?2 AND l.kind = ?3
              AND l.bank_date = ?1 AND l.bank_amount = ?4 AND {same_payee}),
         sources(deleted, id, priority) AS (
            SELECT 0, coalesce(split_id, transaction_id), priority FROM links
            UNION ALL
            SELECT 0, coalesce(t.split_id, k.transaction_id),
                   CASE WHEN {same_raw} THEN 0 ELSE 2 END
            FROM import_keys k JOIN transactions t ON t.id = k.transaction_id
            WHERE k.account_id = ?2 AND k.kind = ?3 AND k.bank_date = ?1
              AND k.bank_amount = ?4 AND {same_payee}
            UNION ALL
            SELECT 0, t.id, 0 FROM import_keys k JOIN transactions t ON t.id = k.transaction_id
            WHERE k.kind = 'transfer' AND t.type = 'transfer' AND k.bank_date = ?1
              AND k.bank_amount = ?4 AND k.bank_payee = nullif(?6, '')
              AND ((?3 = 'expense' AND t.account_id = ?2) OR (?3 = 'income' AND t.to_account_id = ?2))
              AND NOT EXISTS (SELECT 1 FROM import_links l WHERE l.transaction_id=t.id)
            UNION ALL
            SELECT 0, t.id, 2 FROM transactions t WHERE date = ?1 AND account_id = ?2
              AND type = ?3 AND abs(amount) = ?4 AND coalesce(payee, '') = coalesce(?5, '')
              AND (?7 IS NULL OR t.unpaired_own_transfer=?7)
              AND split_id IS NULL AND NOT EXISTS (
                  SELECT 1 FROM import_links l WHERE l.transaction_id = t.id AND l.account_id = ?2)
              AND NOT EXISTS (SELECT 1 FROM import_keys k WHERE k.transaction_id = t.id)
            UNION ALL
            SELECT 0, split_id, 2 FROM transactions t WHERE date = ?1
              AND account_id = ?2 AND type = ?3 AND coalesce(payee, '') = coalesce(?5, '')
              AND split_id IS NOT NULL AND NOT coalesce(?7,0)
            GROUP BY split_id HAVING sum(abs(amount)) = ?4
              AND sum(EXISTS (SELECT 1 FROM import_links l
                              WHERE l.transaction_id = t.id AND l.account_id = ?2)) = 0
              AND sum(EXISTS (SELECT 1 FROM import_keys k WHERE k.transaction_id = t.id)) = 0
            UNION ALL
            SELECT 1, d.id, CASE WHEN {same_raw} THEN 0 ELSE 2 END
            FROM import_deleted d WHERE d.account_id = ?2 AND d.kind = ?3
              AND d.bank_date = ?1 AND d.bank_amount = ?4 AND {same_payee})
         SELECT deleted, id, min(priority) = 0 FROM sources
         GROUP BY deleted, id ORDER BY min(priority), deleted, id"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map(
        params![
            t.date,
            t.account_id,
            t.kind,
            t.amount,
            t.payee,
            raw,
            unpaired_own
        ],
        |row| {
            Ok(RepeatMatch {
                source: RepeatSource {
                    deleted: row.get(0)?,
                    id: row.get(1)?,
                },
                exact: row.get(2)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Выбор по исходному получателю делается до совпадений после правил, даже
/// если точная строка в файле идёт позже. У каждой записи — одна строка выписки
/// на счёт; разные стороны уже записанного перевода могут относиться к разным счетам.
fn mark_repeats(
    conn: &Connection,
    parsed: &mut [Parsed],
    extra: &mut crate::csv_import::Extra,
    bank: Bank,
    ops: &[Op],
    times: &StatementTimes,
) -> Result<()> {
    let candidates = parsed
        .iter()
        .map(|row| match &row.input {
            Some(input) if input.kind != "transfer" => existing_sources(
                conn,
                input,
                row.raw_payee.as_deref(),
                Some(row.row.unpaired_own_transfer),
            ),
            _ => Ok(Vec::new()),
        })
        .collect::<Result<Vec<_>>>()?;
    let mut seen: HashMap<String, HashSet<RepeatSource>> = HashMap::new();
    for (account, id) in parsed.iter().filter_map(|row| row.repeat_source.as_ref()) {
        seen.entry(account.clone())
            .or_default()
            .insert(RepeatSource {
                id: id.clone(),
                deleted: false,
            });
    }
    for (stamp_rank, exact_only) in [(0, true), (0, false), (1, true), (1, false)] {
        if bank == Bank::Tbank && stamp_rank == 0 && !exact_only {
            // Сначала точное имя из файла, затем спорные описания. Иначе
            // правило переименования может скрыть вторую покупку.
            overlap::mark_changed_descriptions(conn, parsed, ops, times, &seen, &extra.refunds)?;
        }
        for ((row, matches), op) in parsed.iter_mut().zip(&candidates).zip(ops) {
            let Some(input) = &row.input else { continue };
            if matches.is_empty() || row.row.time_conflict.is_some() {
                continue;
            }
            let used = seen.entry(input.account_id.clone()).or_default();
            if let Some(found) = matches.iter().find(|found| {
                (!exact_only || found.exact)
                    && times.rank(
                        &input.account_id,
                        &found.source.id,
                        op.source_stamp.as_deref(),
                    ) == Some(stamp_rank)
                    && used.insert(found.source.clone())
            }) {
                row.repeat_source = (!found.source.deleted)
                    .then(|| (input.account_id.clone(), found.source.id.clone()));
                row.row.duplicate = true;
                row.input = None;
            }
        }
    }
    // Сначала распределены точные повторы *всей* выписки. Если две покупки
    // идут с интервалом в секунду и одна уже занята, вторую нельзя скрывать.
    if bank == Bank::Tbank {
        for ((row, matches), op) in parsed.iter_mut().zip(&candidates).zip(ops) {
            let Some(input) = row.input.as_ref() else {
                continue;
            };
            if row.row.time_conflict.is_some()
                || input.kind != "expense"
                || row.row.transfer_group.is_some()
            {
                continue;
            }
            row.row.time_conflict = shifted_purchase(
                conn,
                input,
                op,
                matches,
                &seen,
                times,
                row.row.unpaired_own_transfer,
            )?;
        }
    }
    extra.categories.retain(|(i, _)| parsed[*i].input.is_some());
    extra.refunds.retain(|r| parsed[r.index].input.is_some());
    Ok(())
}

/// У строки Т-Банка нет устойчивого номера. Даже при совпадении остальных
/// реквизитов сдвиг на секунду требует решения, а не исправления даты в базе.
fn shifted_purchase(
    conn: &Connection,
    input: &TxnInput,
    op: &Op,
    matches: &[RepeatMatch],
    seen: &HashMap<String, HashSet<RepeatSource>>,
    times: &StatementTimes,
    unpaired_own: bool,
) -> Result<Option<crate::csv_import::TimeConflict>> {
    use chrono::Timelike;
    let (Some(stamp), Some(stored)) = (&op.source_stamp, times.stamps.get(&input.account_id))
    else {
        return Ok(None);
    };
    let Some(incoming) = stamp.parse::<chrono::NaiveDateTime>().ok() else {
        return Ok(None);
    };
    // Соседний день участвует только в ручном выборе. Точные совпадения
    // самой выписки уже распределены, в том числе у строк ниже по списку.
    let adjacent = match incoming.num_seconds_from_midnight() {
        0 => incoming.date().pred_opt(),
        86_399 => incoming.date().succ_opt(),
        _ => None,
    };
    let neighbours = if let Some(date) = adjacent {
        let mut other = input.clone();
        other.date = date.to_string();
        existing_sources(conn, &other, Some(&op.payee), Some(unpaired_own))?
    } else {
        Vec::new()
    };
    let mut previous = Vec::new();
    for candidate in matches.iter().chain(&neighbours) {
        let source = &candidate.source;
        if !candidate.exact
            || source.deleted
            || seen
                .get(&input.account_id)
                .is_some_and(|used| used.contains(source))
        {
            continue;
        }
        let Some(old) = stored.get(&source.id) else {
            continue;
        };
        let Ok(at) = old.parse::<chrono::NaiveDateTime>() else {
            continue;
        };
        if (incoming - at).abs() != chrono::Duration::seconds(1) {
            continue;
        }
        let anchor = crate::bank_analytics::anchor_id(conn, &source.id)?;
        if conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM bank_legs WHERE transaction_id=?1
             AND account_id=?2 AND bank_date=?3 AND signed_amount=?4 AND category=?5
             AND in_analytics IS ?6 AND source_stamp=?7)",
            )?
            .query_row(
                params![
                    anchor,
                    input.account_id,
                    at.date().to_string(),
                    -input.amount,
                    op.category,
                    op.in_analytics,
                    old
                ],
                |r| r.get::<_, bool>(0),
            )?
        {
            previous.push((old.clone(), source.id.clone()));
        }
    }
    previous.sort_unstable();
    let Some((existing_stamp, _)) = previous.first().cloned() else {
        return Ok(None);
    };
    let (existing_stamps, sources) = previous.into_iter().unzip();
    Ok(Some(crate::csv_import::TimeConflict {
        existing_stamp,
        existing_stamps,
        existing_payees: Vec::new(),
        existing_deleted: Vec::new(),
        incoming_stamp: stamp.clone(),
        remembered: false,
        can_remember: false,
        fingerprint: None,
        payee: op.payee.clone(),
        sources,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, AccountInput};
    use crate::storage::Storage;

    fn testdata(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata")
            .join(name)
    }

    #[test]
    fn sber_signs_set_direction_without_changing_the_amount() {
        for (title, unsigned_income) in [("карте", false), ("платёжному счёту", true)]
        {
            let line = |text| Line {
                x: 0.0,
                parts: vec![(0.0, text)],
            };
            let mut lines = vec![line(format!("Сбер. Выписка по {title}"))];
            for sign in ["−", "-", "+", ""] {
                lines.push(line(format!("20.10.2026 10:30 Кафе {sign}42,50 100,00")));
                lines.push(line("20.10.2026 Кофейня".to_string()));
            }
            let ops = sber_pdf(&lines).unwrap();
            let actual: Vec<_> = ops
                .iter()
                .map(|op| (op.income, op.amount.as_str()))
                .collect();
            assert_eq!(
                actual,
                [
                    (false, "42,50"),
                    (false, "42,50"),
                    (true, "42,50"),
                    (unsigned_income, "42,50")
                ]
            );
        }
    }

    #[test]
    fn reads_sber_card_pdf() {
        let (bank, ops) = read(&testdata("sber-card.pdf")).unwrap().unwrap();
        assert_eq!(bank, Bank::Sber);
        let short: Vec<_> = ops
            .iter()
            .map(|o| {
                (
                    o.date.as_str(),
                    o.amount.as_str(),
                    o.income,
                    o.payee.as_str(),
                )
            })
            .collect();
        assert_eq!(
            short,
            [
                (
                    "2026-10-20",
                    "1 250,00",
                    false,
                    "PYATEROCHKA 1234 Moscow RUS"
                ),
                ("2026-10-18", "50 000,00", true, "Зарплата ООО Ромашка"),
                (
                    "2026-10-15",
                    "650,00",
                    false,
                    "МТС мобильная связь, оплата по номеру +7 916 ***-**-12"
                ),
                ("2026-10-05", "399,00", false, "YANDEX*PLUS Moscow RUS"),
                ("2026-10-03", "1 840,50", false, "KOFEMANIYA Moscow RUS"),
            ]
        );
        assert_eq!(ops[0].category, "Супермаркеты");
        assert_eq!(ops[0].card.as_deref(), Some("4321"));
    }

    #[test]
    fn native_statement_keeps_mapped_csv_identity_after_rename_and_deletion() {
        use crate::csv_import::{self, profiles};

        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let account = accounts::create(
            db.conn(),
            &accounts::tests::input("Сбер 4321", "debit", "RUB", 0),
        )
        .unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("выписка.csv");
        fs::write(
            &path,
            "Дата;Сумма;Получатель\n20.10.2026;-1250;PYATEROCHKA 1234 Moscow RUS\n15.10.2026;-650;\n",
        )
        .unwrap();
        let sample = profiles::inspect(&path, None, None).unwrap();
        let options = profiles::CsvImportOptions {
            mapping: profiles::CsvMapping {
                headers: sample.headers,
                delimiter: sample.delimiter,
                encoding: sample.encoding,
                date_format: profiles::DateFormat::Standard,
                date: 0,
                amount: profiles::AmountColumn::Signed { column: 1 },
                payee: Some(2),
                note: None,
                currency: None,
            },
            decisions: Default::default(),
        };
        let mapped = profiles::import(db.conn_mut(), &path, false, &account, &options).unwrap();
        assert_eq!(mapped.added, 2);
        let (id, category): (String, String) = db
            .conn()
            .query_row(
                "SELECT id, category_id FROM transactions WHERE account_id = ?1 AND date = '2026-10-20'",
                [&account],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        crate::transactions::update(
            db.conn(),
            &id,
            &TxnInput {
                kind: "expense".into(),
                date: "2026-10-20".into(),
                account_id: account.clone(),
                amount: 125_000,
                category_id: Some(category),
                to_account_id: None,
                to_amount: None,
                payee: Some("Продукты рядом с домом".into()),
                note: Some("Моя заметка".into()),
            },
        )
        .unwrap();
        let repeated = profiles::preview(db.conn(), &path, &account, &options.mapping).unwrap();
        assert_eq!(repeated.duplicates, 2);

        let bank = testdata("sber-card.pdf");
        let preview = csv_import::preview(db.conn(), &bank, Some(&account)).unwrap();
        let duplicates = |preview: &csv_import::Preview, date: &str| {
            preview
                .rows
                .iter()
                .find(|r| r.date == date)
                .unwrap()
                .duplicate
        };
        assert!(duplicates(&preview, "2026-10-20"));
        assert!(!duplicates(&preview, "2026-10-15"));

        crate::transactions::delete(db.conn(), &id).unwrap();
        let preview = csv_import::preview(db.conn(), &bank, Some(&account)).unwrap();
        assert!(duplicates(&preview, "2026-10-20"));
        assert!(!duplicates(&preview, "2026-10-15"));
        let native = csv_import::import(db.conn_mut(), &bank, false, Some(&account)).unwrap();
        assert_eq!(native.added, 4);
        let resurrected: i64 = db
            .conn()
            .query_row(
                "SELECT count(*) FROM transactions WHERE account_id = ?1 AND date = '2026-10-20'",
                [&account],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(resurrected, 0);
    }

    fn coffee_fixture() -> (Storage, String, String, [Op; 2]) {
        let db = Storage::open_in_memory().unwrap();
        let account = accounts::create(
            db.conn(),
            &accounts::tests::input("Карта", "debit", "RUB", 0),
        )
        .unwrap();
        let category = crate::categories::create(
            db.conn(),
            &crate::categories::CategoryInput {
                name: "Кофе".into(),
                kind: "expense".into(),
                parent_id: None,
            },
        )
        .unwrap();
        rules::create(
            db.conn(),
            &rules::RuleInput {
                pattern: "Coffee".into(),
                category_id: category.clone(),
                payee: Some("Coffee".into()),
            },
        )
        .unwrap();
        let ops = ["Coffee A", "Coffee B"].map(|payee| Op {
            rounding: None,
            rounded_total: None,
            line: if payee.ends_with('A') { 2 } else { 3 },
            date: "2026-10-20".into(),
            amount: "500".into(),
            source_stamp: None,
            income: false,
            currency: Some("RUB".into()),
            category: String::new(),
            payee: payee.into(),
            card: None,
            account: None,
            own: false,
            bank_transfer: false,
            broker_category: None,
            in_analytics: None,
        });
        (db, account, category, ops)
    }

    #[test]
    fn differing_bank_description_precedes_rename_rule_even_after_delete() {
        use crate::csv_import;
        let (mut db, account, _, _) = coffee_fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("банк.csv");
        let data="Имя счёта;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Описание;Учёт в аналитике\nКарта;20.10.2026 10:11:12;-500;RUB;Ок;Кофе;Coffee;Да\n";
        fs::write(&path, data).unwrap();
        csv_import::import(db.conn_mut(), &path, false, Some(&account)).unwrap();
        let id: String = db
            .conn()
            .query_row("SELECT id FROM transactions", [], |row| row.get(0))
            .unwrap();
        fs::write(&path, data.replace(";Coffee;", ";Coffee B;")).unwrap();
        for deleted in [false, true] {
            if deleted {
                crate::transactions::delete(db.conn(), &id).unwrap();
            }
            let p = csv_import::preview(db.conn(), &path, Some(&account)).unwrap();
            assert!(!p.rows[0].duplicate);
            let conflict = p.rows[0].time_conflict.as_ref().unwrap();
            assert_eq!(conflict.existing_deleted, [deleted]);
            assert_eq!(conflict.existing_payees, ["Coffee"]);
            assert_eq!(conflict.payee, "Coffee B");
            assert!(csv_import::import(db.conn_mut(), &path, false, Some(&account)).is_err());
        }
    }

    fn coffee_input(account: &str, category: &str) -> TxnInput {
        TxnInput {
            kind: "expense".into(),
            account_id: account.into(),
            amount: 50_000,
            date: "2026-10-20".into(),
            category_id: Some(category.into()),
            to_account_id: None,
            to_amount: None,
            payee: Some("Coffee".into()),
            note: None,
        }
    }

    fn save_coffee_rows(
        db: &mut Storage,
        parsed: Vec<Parsed>,
        extra: &crate::csv_import::Extra,
    ) -> crate::import_log::Saved {
        let skipped = parsed.iter().filter(|row| row.row.duplicate).count();
        let tx = db.conn_mut().transaction().unwrap();
        let saved = crate::csv_import::save_rows(
            &tx,
            crate::import_log::Origin::Manual,
            "кофе.csv",
            Some(Bank::Tbank.title()),
            parsed,
            &extra.refunds,
            skipped,
        )
        .unwrap();
        tx.commit().unwrap();
        saved
    }

    #[test]
    fn mapped_raw_payees_use_separate_sources_after_bank_normalization() {
        use crate::csv_import::profiles;

        let (mut db, account, _, ops) = coffee_fixture();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("coffee.csv");
        fs::write(
            &file,
            "Дата;Сумма;Получатель\n20.10.2026;-500;Coffee A\n20.10.2026;-500;Coffee B\n",
        )
        .unwrap();
        let sample = profiles::inspect(&file, None, None).unwrap();
        let options = profiles::CsvImportOptions {
            mapping: profiles::CsvMapping {
                headers: sample.headers,
                delimiter: sample.delimiter,
                encoding: sample.encoding,
                date_format: profiles::DateFormat::Standard,
                date: 0,
                amount: profiles::AmountColumn::Signed { column: 1 },
                payee: Some(2),
                note: None,
                currency: None,
            },
            decisions: Default::default(),
        };
        let saved = profiles::import(db.conn_mut(), &file, false, &account, &options).unwrap();
        assert_eq!(saved.added, 2);
        let (parsed, _) = to_parsed(db.conn(), Bank::Tbank, &ops, Some(&account), None).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed.iter().all(|p| p.row.payee == "Coffee"));
        assert!(parsed.iter().all(|p| p.row.duplicate && p.input.is_none()));
    }

    #[test]
    fn one_manual_source_is_used_once_for_different_raw_payees() {
        let (mut db, account, category, ops) = coffee_fixture();
        crate::transactions::create(db.conn(), &coffee_input(&account, &category)).unwrap();
        let (parsed, extra) =
            to_parsed(db.conn(), Bank::Tbank, &ops, Some(&account), None).unwrap();
        assert!(parsed[0].row.duplicate && parsed[0].input.is_none());
        assert!(!parsed[1].row.duplicate && parsed[1].input.is_some());
        let saved = save_coffee_rows(&mut db, parsed, &extra);
        assert_eq!((saved.added, saved.linked), (1, 0));
        assert_eq!(
            accounts::balance(db.conn(), &account, None).unwrap(),
            -100_000
        );
    }

    #[test]
    fn later_exact_raw_match_takes_priority_over_earlier_canonical_match() {
        let (db, account, category, mut ops) = coffee_fixture();
        crate::import_log::save_with_raw(
            db.conn(),
            crate::import_log::Origin::Manual,
            "первая.csv",
            Some(Bank::Tbank.title()),
            &[coffee_input(&account, &category)],
            &[Some("Coffee".into())],
            0,
        )
        .unwrap();
        ops[0].payee = "Coffee B".into();
        ops[1].payee = "Coffee".into();
        let (parsed, _) = to_parsed(db.conn(), Bank::Tbank, &ops, Some(&account), None).unwrap();
        assert!(!parsed[0].row.duplicate && parsed[0].input.is_some());
        assert!(parsed[1].row.duplicate && parsed[1].input.is_none());
    }

    #[test]
    fn auto_link_preserves_original_payee_in_a_reordered_statement() {
        let (mut db, account, category, mut ops) = coffee_fixture();
        let manual = TxnInput {
            date: "2026-10-19".into(),
            ..coffee_input(&account, &category)
        };
        let id = crate::transactions::create(db.conn(), &manual).unwrap();
        let (parsed, extra) =
            to_parsed(db.conn(), Bank::Tbank, &ops[..1], Some(&account), None).unwrap();
        let first = save_coffee_rows(&mut db, parsed, &extra);
        assert_eq!((first.added, first.linked), (0, 1));
        let key: String = db
            .conn()
            .query_row(
                "SELECT bank_payee FROM import_links WHERE transaction_id = ?1",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            key.strip_prefix(crate::import_log::RAW_LINK_PREFIX),
            Some("Coffee A")
        );
        assert_eq!(
            crate::transactions::get(db.conn(), &id).unwrap().date,
            "2026-10-19"
        );

        ops.swap(0, 1);
        ops[0].line = 2;
        ops[1].line = 3;
        let (parsed, extra) =
            to_parsed(db.conn(), Bank::Tbank, &ops, Some(&account), None).unwrap();
        assert!(!parsed[0].row.duplicate, "Coffee B ещё не записана");
        assert!(
            parsed[1].row.duplicate,
            "Coffee A уже связана с ручной записью"
        );
        let second = save_coffee_rows(&mut db, parsed, &extra);
        assert_eq!((second.added, second.linked), (1, 0));
        let (repeated, _) = to_parsed(db.conn(), Bank::Tbank, &ops, Some(&account), None).unwrap();
        assert!(repeated.iter().all(|row| row.row.duplicate));
        assert_eq!(
            accounts::balance(db.conn(), &account, None).unwrap(),
            -100_000
        );
    }

    #[test]
    fn a_deleted_linked_split_claims_only_one_bank_row() {
        let (mut db, account, category, mut ops) = coffee_fixture();
        let split = crate::receipts::create(
            db.conn_mut(),
            &crate::receipts::ReceiptInput {
                date: "2026-10-19".into(),
                account_id: account.clone(),
                total: 50_000,
                payee: Some("Кофе".into()),
                note: None,
                parts: vec![
                    crate::receipts::PartInput {
                        category_id: category.clone(),
                        amount: 30_000,
                        note: None,
                    },
                    crate::receipts::PartInput {
                        category_id: category,
                        amount: 20_000,
                        note: None,
                    },
                ],
                tags: Vec::new(),
                event_id: None,
            },
        )
        .unwrap();
        let (parsed, extra) =
            to_parsed(db.conn(), Bank::Tbank, &ops[..1], Some(&account), None).unwrap();
        assert_eq!(save_coffee_rows(&mut db, parsed, &extra).linked, 1);
        crate::receipts::delete(db.conn(), &split).unwrap();
        ops[1].payee = ops[0].payee.clone();
        let (parsed, _) = to_parsed(db.conn(), Bank::Tbank, &ops, Some(&account), None).unwrap();
        assert!(parsed[0].row.duplicate);
        assert!(parsed[1].input.is_some() && !parsed[1].row.duplicate);
    }

    #[test]
    fn reads_tbank_csv_in_cp1251_and_skips_failed() {
        let (bank, ops) = read(&testdata("tbank.csv")).unwrap().unwrap();
        assert_eq!(bank, Bank::Tbank);
        let short: Vec<_> = ops
            .iter()
            .map(|o| {
                (
                    o.date.as_str(),
                    o.amount.as_str(),
                    o.income,
                    o.payee.as_str(),
                    o.card.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            short,
            [
                ("2026-10-20", "1053,77", false, "Пятерочка", Some("1140")),
                ("2026-10-18", "1200,00", false, "Steam", Some("1140")),
                ("2026-10-15", "85000,00", true, "Зарплата", None),
                ("2026-10-10", "2500,00", false, "Яндекс Go", Some("8305")),
            ]
        );
    }

    #[test]
    fn foreign_files_are_not_statements() {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("price.csv");
        fs::write(&csv, "name;price\nчай;10\n").unwrap();
        assert!(read(&csv).unwrap().is_none());
        let pdf = dir.path().join("book.pdf");
        fs::write(&pdf, b"%PDF-1.4 broken").unwrap();
        assert!(read(&pdf).is_err() || read(&pdf).unwrap().is_none());
    }

    fn account(c: &Connection, name: &str) -> String {
        accounts::create(
            c,
            &AccountInput {
                name: name.into(),
                kind: "debit".into(),
                currency_code: "RUB".into(),
                opening_balance: 0,
                opening_date: "2026-01-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn maps_cards_categories_and_duplicates() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let main = account(c, "Т-Банк");
        let taxi_card = account(c, "Кредитка *8305");
        let (bank, ops) = read(&testdata("tbank.csv")).unwrap().unwrap();

        // Без выбранного счёта загрузится только операция по карте из названия счёта.
        let parsed = to_parsed(c, bank, &ops, None, None).unwrap().0;
        let errors: Vec<_> = parsed.iter().map(|p| p.row.error.as_deref()).collect();
        assert_eq!(
            errors,
            [
                Some("выберите счёт для этой выписки"),
                Some("выберите счёт для этой выписки"),
                Some("выберите счёт для этой выписки"),
                None
            ]
        );
        assert_eq!(parsed[3].input.as_ref().unwrap().account_id, taxi_card);
        assert_eq!(
            parsed[3].row.account_id.as_deref(),
            Some(taxi_card.as_str())
        );

        let parsed = to_parsed(c, bank, &ops, Some(&main), None).unwrap().0;
        let rows: Vec<_> = parsed
            .iter()
            .map(|p| {
                (
                    p.row.kind.as_str(),
                    p.row.category.as_str(),
                    p.row.account.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("Расход", "Магазины", "Т-Банк"),
                ("Расход", "Подписки", "Т-Банк"),
                ("Доход", "Заработная плата", "Т-Банк"),
                ("Расход", "Такси", "Кредитка *8305"),
            ]
        );
        assert_eq!(parsed[0].input.as_ref().unwrap().amount, 105_377);

        // Выбор запоминается: в следующий раз счёт подставится сам.
        remember(c, bank, &ops, &parsed, Some(&main)).unwrap();
        let again = to_parsed(c, bank, &ops, None, None).unwrap().0;
        assert!(again.iter().all(|p| p.row.error.is_none()));

        // Уже загруженные операции помечаются повтором.
        for p in &again {
            crate::transactions::create(c, p.input.as_ref().unwrap()).unwrap();
        }
        let third = to_parsed(c, bank, &ops, None, None).unwrap().0;
        assert!(third.iter().all(|p| p.row.duplicate && p.input.is_none()));
    }

    #[test]
    fn rules_win_over_bank_category() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let acc = account(c, "Карта Сбер");
        let cafe: String = c
            .query_row(
                "SELECT id FROM categories WHERE name = 'Обеды'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        rules::create(
            c,
            &rules::RuleInput {
                pattern: "pyaterochka".into(),
                category_id: cafe,
                payee: Some("Пятёрочка у работы".into()),
            },
        )
        .unwrap();
        let (bank, ops) = read(&testdata("sber-card.pdf")).unwrap().unwrap();
        let parsed = to_parsed(c, bank, &ops, Some(&acc), None).unwrap().0;
        let rows: Vec<_> = parsed
            .iter()
            .map(|p| (p.row.category.as_str(), p.row.payee.as_str()))
            .collect();
        assert_eq!(rows[0], ("Обеды", "Пятёрочка у работы"));
        assert_eq!(
            rows[1].0, "Заработная плата",
            "по описанию «Зарплата ООО Ромашка»"
        );
        assert_eq!(rows[2].0, "Связь");
        assert_eq!(rows[4].0, "Общепит");
    }

    /// Сочетание: выписка загружена, покупку разбили по категориям, ту же
    /// выписку загружают снова — разбитый чек узнаётся, второй раз не добавляется.
    #[test]
    fn reimport_after_split_receipt_is_a_duplicate() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let main = account(db.conn(), "Т-Банк");
        let (bank, ops) = read(&testdata("tbank.csv")).unwrap().unwrap();
        let first = to_parsed(db.conn(), bank, &ops, Some(&main), None)
            .unwrap()
            .0;
        let mut ids = Vec::new();
        for p in &first {
            if let Some(i) = &p.input {
                ids.push((
                    crate::transactions::create(db.conn(), i).unwrap(),
                    i.clone(),
                ));
            }
        }
        // Покупку в супермаркете (1 053,77) разбиваем на две категории.
        let (id, shop) = ids
            .iter()
            .find(|(_, i)| i.amount == 105_377)
            .unwrap()
            .clone();
        let cat = |name: &str| -> String {
            db.conn()
                .query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        let (food, home) = (cat("Магазины"), cat("Прочие расходы"));
        db.conn()
            .execute("DELETE FROM transactions WHERE id = ?1", [&id])
            .unwrap();
        crate::receipts::create(
            db.conn_mut(),
            &crate::receipts::ReceiptInput {
                date: shop.date.clone(),
                account_id: shop.account_id.clone(),
                payee: shop.payee.clone(),
                note: None,
                total: 105_377,
                parts: vec![
                    crate::receipts::PartInput {
                        category_id: food,
                        amount: 80_000,
                        note: None,
                    },
                    crate::receipts::PartInput {
                        category_id: home,
                        amount: 25_377,
                        note: None,
                    },
                ],
                tags: Vec::new(),
                event_id: None,
            },
        )
        .unwrap();
        let again = to_parsed(db.conn(), bank, &ops, Some(&main), None)
            .unwrap()
            .0;
        let fresh: Vec<_> = again
            .iter()
            .filter(|p| p.input.is_some())
            .map(|p| p.row.line)
            .collect();
        assert!(fresh.is_empty(), "повторно загрузились бы строки {fresh:?}");
        assert!(again
            .iter()
            .filter(|p| p.row.error.is_none())
            .all(|p| p.row.duplicate));
        // Часть чека на ту же сумму, что другая покупка, сама по себе не «повтор».
        let mut other = shop.clone();
        other.amount = 80_000;
        assert!(!exists(db.conn(), &other).unwrap());

        // Банк провёл покупку днём позже и связал строку с обеими частями.
        // Следующая выписка может принести вторую настоящую покупку того же дня.
        let booked_date = (chrono::NaiveDate::parse_from_str(&shop.date, "%Y-%m-%d").unwrap()
            + chrono::Days::new(1))
        .to_string();
        let booked = TxnInput {
            date: booked_date,
            ..shop
        };
        let saved = crate::import_log::save(
            db.conn(),
            crate::import_log::Origin::Manual,
            "такой-же-чек.csv",
            Some("Т-Банк"),
            std::slice::from_ref(&booked),
            0,
        )
        .unwrap();
        assert_eq!(saved.linked, 1);
        assert_eq!(
            existing_sources(db.conn(), &booked, None, None)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn bank_import_rejects_changed_database_plan_after_preview() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let main = account(db.conn(), "Т-Банк");
        let path = testdata("tbank.csv");
        let preview = crate::csv_import::preview(db.conn(), &path, Some(&main)).unwrap();
        let plan = preview.bank_plan_digest.unwrap();
        let (bank, ops) = read(&path).unwrap().unwrap();
        let parsed = to_parsed(db.conn(), bank, &ops, Some(&main), None)
            .unwrap()
            .0;
        let manual = parsed
            .iter()
            .filter_map(|row| row.input.as_ref())
            .find(|input| input.kind == "expense" && input.category_id.is_some())
            .unwrap();
        crate::transactions::create(db.conn(), manual).unwrap();
        let rejected = crate::csv_import::import_with_review(
            db.conn_mut(),
            &path,
            true,
            Some(&main),
            None,
            Some(&plan),
        )
        .unwrap_err();
        assert!(rejected.to_string().contains("изменились"));
        let batches: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM import_batches", [], |r| r.get(0))
            .unwrap();
        assert_eq!(batches, 0);
    }

    #[test]
    fn ambiguous_bank_row_waits_for_review_in_folder_and_manual_import() {
        use crate::csv_import::{self, BankImportDecision};

        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let main = account(db.conn(), "Т-Банк");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("выписка.csv");
        std::fs::copy(testdata("tbank.csv"), &file).unwrap();
        let (bank, ops) = read(&file).unwrap().unwrap();
        let (parsed, _) = to_parsed(db.conn(), bank, &ops, Some(&main), None).unwrap();
        remember(db.conn(), bank, &ops, &parsed, Some(&main)).unwrap();
        let mut purchase = parsed
            .into_iter()
            .filter_map(|row| row.input)
            .find(|input| input.amount == 120_000)
            .unwrap();
        purchase.category_id = Some(
            db.conn()
                .query_row(
                    "SELECT id FROM categories WHERE name = 'Досуг'",
                    [],
                    |row| row.get(0),
                )
                .unwrap(),
        );
        purchase.date = "2026-10-17".into();
        purchase.payee = Some("Игра".into());
        let existing = crate::transactions::create(db.conn(), &purchase).unwrap();
        purchase.date = "2026-10-19".into();
        purchase.payee = Some("Игра другу".into());
        crate::transactions::create(db.conn(), &purchase).unwrap();

        let scan = crate::auto_import::scan(db.conn_mut(), dir.path()).unwrap();
        assert_eq!(scan.added, 0);
        assert_eq!(scan.files.len(), 1);
        assert!(scan.files[0]
            .error
            .as_deref()
            .unwrap()
            .contains("совпадения"));
        assert!(file.is_file());
        assert!(crate::auto_import::scan(db.conn_mut(), dir.path())
            .unwrap()
            .files
            .is_empty());

        let preview = csv_import::preview(db.conn(), &file, Some(&main)).unwrap();
        let line = preview.rows.iter().find(|r| r.maybe == 2).unwrap().line;
        assert!(preview.matches[&line].iter().any(|s| s.id == existing));
        let revision = preview.bank_plan_digest.as_deref();
        let rejected = csv_import::import_with_review(
            db.conn_mut(),
            &file,
            false,
            Some(&main),
            None,
            revision,
        );
        assert!(rejected
            .unwrap_err()
            .to_string()
            .contains("выберите действие"));
        let batches: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM import_batches", [], |r| r.get(0))
            .unwrap();
        assert_eq!(batches, 0);

        let skipped = csv_import::import_with_decisions(
            db.conn_mut(),
            &file,
            false,
            Some(&main),
            None,
            revision,
            &[(line, BankImportDecision::Skip)].into(),
        )
        .unwrap();
        assert_eq!(
            (skipped.added, skipped.linked, skipped.suggested),
            (3, 0, 0)
        );
        let preview = csv_import::preview(db.conn(), &file, Some(&main)).unwrap();
        assert_eq!(
            preview.doubtful, 1,
            "пропуск не скрывает строку в следующей загрузке"
        );
        let linked = csv_import::import_with_decisions(
            db.conn_mut(),
            &file,
            false,
            Some(&main),
            None,
            preview.bank_plan_digest.as_deref(),
            &[(
                line,
                BankImportDecision::Link {
                    transaction_id: existing.clone(),
                },
            )]
            .into(),
        )
        .unwrap();
        assert_eq!((linked.added, linked.linked, linked.suggested), (0, 1, 0));
        let expenses: i64 = db
            .conn()
            .query_row(
                "SELECT count(*) FROM transactions WHERE amount = 120000",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(expenses, 2);
        let attached: String = db
            .conn()
            .query_row(
                "SELECT transaction_id FROM import_links WHERE import_id = ?1",
                [&linked.import_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(attached, existing);
        assert_eq!(
            csv_import::preview(db.conn(), &file, Some(&main))
                .unwrap()
                .duplicates,
            4
        );
    }
    /// Выгрузка Т-Банка «Operations …» (Excel, OTTO 04.11): столбцы «Сумма в
    /// валюте счёта» и «Категория по-умолчанию», статус «Ок» кириллицей. Данные
    /// обезличены: суммы и порядок строк как в настоящей выгрузке.
    #[test]
    fn reads_tbank_operations_xlsx() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let path = testdata("tbank-operations.xlsx");
        let (bank, ops) = read(&path).unwrap().unwrap();
        assert_eq!(bank, Bank::Tbank);
        // Строка со статусом «Отказ» денег не двигала.
        assert_eq!(ops.len(), 14);
        assert_eq!(ops[2].date, "2026-11-04");
        assert_eq!((ops[2].amount.as_str(), ops[2].income), ("4454,18", false));
        assert_eq!(ops[0].card.as_deref(), Some("2222"));
        assert_eq!(ops[0].account.as_deref(), Some("Premium"));
        // «Ваша категория» главнее категории банка.
        assert_eq!(ops[11].category, "Обеды");

        // Счёт с тем же именем, что в банке, находится сам.
        let premium = account(c, "Premium");
        let parsed = to_parsed(c, bank, &ops, None, None).unwrap().0;
        let rows: Vec<_> = parsed
            .iter()
            .map(|p| {
                (
                    p.row.kind.as_str(),
                    p.row.category.as_str(),
                    p.row.error.as_deref(),
                )
            })
            .collect();
        assert_eq!(rows[0], ("Доход", "Переводы (новая)", None));
        assert_eq!(rows[1], ("Расход", "Сервис (новая)", None));
        assert_eq!(rows[2], ("Расход", "Магазины", None));
        // Поступление от «Доставки еды» после такой же покупки — возврат.
        assert_eq!(rows[6], ("Возврат", "Общепит", None));
        assert_eq!(rows[7], ("Расход", "Общепит", None));
        // Пополнение и перевод себе — не возвраты.
        assert_eq!(rows[9], ("Доход", "Пополнения (новая)", None));
        assert_eq!(rows[11], ("Расход", "Обеды", None));
        assert!(parsed
            .iter()
            .all(|p| p.input.as_ref().is_some_and(|i| i.account_id == premium)));

        // Загрузка: возврат — возвратом покупки, новые категории созданы один раз.
        let mut db = db;
        let saved =
            crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some("")).unwrap();
        assert_eq!(saved.added, 14 + 5); // пять покупок с переводом округления
        let c = db.conn();
        let (refund_of, payee): (String, String) = c
            .query_row(
                "SELECT r.refund_of, p.payee FROM transactions r JOIN transactions p ON p.id = r.refund_of
                 WHERE r.refund = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(!refund_of.is_empty());
        assert_eq!(payee, "Доставка еды");
        let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            n("SELECT count(*) FROM categories WHERE name = 'Переводы' AND kind = 'expense'"),
            1
        );
        assert_eq!(
            n("SELECT count(*) FROM categories WHERE name = 'Сервис'"),
            1
        );
        // Баланс: сумма всех проведённых строк выписки.
        assert_eq!(
            n(&format!(
                "SELECT sum(CASE WHEN type = 'income' THEN amount ELSE -amount END)
                 FROM transactions WHERE account_id = '{premium}'"
            )),
            1_000_000 - 85_000 - 445_418 - 25_000 - 20_000 - 9_700 + 108_100 - 108_100 - 2_000_000
                + 2_030_691
                - 6_900
                - 20_000
                - 60_000
                - 4_000_000
                - 14_882
        );

        // Повторная загрузка того же файла ничего не удваивает.
        let preview = crate::csv_import::preview(c, &path, None).unwrap();
        assert_eq!((preview.valid, preview.duplicates), (0, 14));
        let again = crate::csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        assert_eq!(again.added, 0);
    }

    #[test]
    fn refund_matches_a_manual_purchase_after_bank_confirmation() {
        use crate::csv_import::{import, preview};
        for date in ["2026-10-31", "2026-11-01"] {
            for parts in [false, true] {
                let mut db = Storage::open_in_memory().unwrap();
                crate::categories::seed_defaults(db.conn()).unwrap();
                let id = account(db.conn(), "Карта");
                let category: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM categories WHERE kind='expense' LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                let mut manual = coffee_input(&id, &category);
                manual.date = date.to_string();
                let original = crate::transactions::create(db.conn(), &manual).unwrap();
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("выписка.csv");
                let header = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n";
                let purchase = "Карта;01.11.2026;-500;RUB;Продукты;Coffee;Да\n";
                let credit = "Карта;03.11.2026;100;RUB;Продукты;Coffee;Да\n";
                if parts {
                    fs::write(&path, format!("{header}{credit}")).unwrap();
                    import(db.conn_mut(), &path, false, None).unwrap();
                }
                fs::write(&path, format!("{header}{purchase}{credit}")).unwrap();
                let check = preview(db.conn(), &path, None).unwrap();
                assert_eq!(check.errors, 0, "{date}, parts={parts}");
                let saved = import(db.conn_mut(), &path, false, None).unwrap();
                let linked: String = db
                    .conn()
                    .query_row(
                        "SELECT refund_of FROM transactions WHERE type='income'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(linked, original);
                assert_eq!(
                    accounts::list(db.conn(), false).unwrap()[0].balance,
                    -40_000
                );
                let before = db.conn().total_changes();
                assert_eq!(import(db.conn_mut(), &path, false, None).unwrap().added, 0);
                assert_eq!(db.conn().total_changes(), before);
                crate::import_log::undo(db.conn(), &saved.import_id).unwrap();
                let sums = crate::transactions::sum_filter(db.conn(), &Default::default()).unwrap();
                assert_eq!(
                    (sums.expense, sums.income),
                    (50_000, if parts { 10_000 } else { 0 })
                );
            }
        }
    }

    #[test]
    fn expense_entered_after_a_refund_does_not_replace_its_purchase() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let id = account(db.conn(), "Карта");
        let category: String = db
            .conn()
            .query_row(
                "SELECT id FROM categories WHERE kind='expense' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let mut later = coffee_input(&id, &category);
        later.date = "2026-11-04".into();
        crate::transactions::create(db.conn(), &later).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("выписка.csv");
        fs::write(&path, "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n\
                          Карта;01.11.2026;-500;RUB;Продукты;Coffee;Да\n\
                          Карта;03.11.2026;100;RUB;Продукты;Coffee;Да\n").unwrap();
        let preview = crate::csv_import::preview(db.conn(), &path, None).unwrap();
        let saved = crate::csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        assert_eq!((preview.linked, saved.linked, saved.added), (0, 0, 2));
        let date: String = db
            .conn()
            .query_row(
                "SELECT p.date FROM transactions r JOIN transactions p ON r.refund_of=p.id",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(date, "2026-11-01");
        assert_eq!(
            accounts::list(db.conn(), false).unwrap()[0].balance,
            -90_000
        );
    }

    #[test]
    fn two_partial_refunds_require_enough_room_on_a_manual_purchase() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let id = account(db.conn(), "Карта");
        let category: String = db
            .conn()
            .query_row(
                "SELECT id FROM categories WHERE kind='expense' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let mut old = coffee_input(&id, &category);
        old.date = "2026-10-31".into();
        let of = crate::transactions::create(db.conn(), &old).unwrap();
        crate::refunds::create(
            db.conn(),
            &crate::refunds::RefundInput {
                of,
                date: old.date,
                account_id: None,
                amount: 30_000,
                in_purchase_month: false,
                note: None,
            },
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("выписка.csv");
        fs::write(&path, "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n\
                          Карта;01.11.2026;-500;RUB;Продукты;Coffee;Да\n\
                          Карта;02.11.2026;110;RUB;Продукты;Coffee;Да\n\
                          Карта;03.11.2026;100;RUB;Продукты;Coffee;Да\n").unwrap();
        let preview = crate::csv_import::preview(db.conn(), &path, None).unwrap();
        let saved = crate::csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        assert_eq!((preview.linked, saved.linked, saved.added), (0, 0, 3));
        assert_eq!(
            accounts::list(db.conn(), false).unwrap()[0].balance,
            -49_000
        );
        let before = db.conn().total_changes();
        assert_eq!(
            crate::csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            0
        );
        assert_eq!(db.conn().total_changes(), before);
    }

    #[test]
    fn statement_refund_matches_only_the_credited_account() {
        use crate::csv_import::{import, preview};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let a = account(db.conn(), "Карта А");
        let b = account(db.conn(), "Карта Б");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("выписка.csv");
        let header = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n";
        let purchases = "Карта А;01.11.2026;-500;RUB;Супермаркеты;Магазин;Да\n\
                         Карта Б;02.11.2026;-500;RUB;Супермаркеты;Магазин;Да\n";
        let refund = "Карта А;03.11.2026;100;RUB;Супермаркеты;Магазин;Да\n";
        fs::write(&path, format!("{header}{purchases}{refund}")).unwrap();
        assert_eq!(import(db.conn_mut(), &path, false, None).unwrap().added, 3);
        let expense = |id: &str| {
            let filter = crate::transactions::Filter {
                account_id: Some(id.into()),
                ..Default::default()
            };
            crate::bank_analytics::sums(db.conn(), &filter, true)
                .unwrap()
                .sums
                .expense
        };
        assert_eq!((expense(&a), expense(&b)), (40_000, 50_000));
        assert_eq!(preview(db.conn(), &path, None).unwrap().duplicates, 3);

        // В новой выписке остались только зачисления. Третья карта ничего не покупала.
        fs::write(
            &path,
            format!(
                "{header}Карта А;04.11.2026;50;RUB;Супермаркеты;Магазин;Да\n\
                 Карта В;04.11.2026;50;RUB;Супермаркеты;Магазин;Да\n"
            ),
        )
        .unwrap();
        let next = preview(db.conn(), &path, None).unwrap();
        assert_eq!(next.rows[0].kind, "Возврат");
        assert_eq!(next.rows[1].kind, "Доход");
    }

    #[test]
    fn bad_rounding_skips_dependent_refund_and_imports_valid_purchase() {
        use crate::csv_import::{import, preview};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("выписка.csv");
        fs::write(
            &path,
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Округление;Сумма операции с округлением;Учёт в аналитике\n\
             Карта;03.11.2026;100;RUB;Супермаркеты;Магазин;;;Да\n\
             Карта;02.11.2026;-500;RUB;Супермаркеты;Магазин;10;-525;Да\n\
             Карта;01.11.2026;-90;RUB;Транспорт;Автобус;;;Да\n",
        )
        .unwrap();
        let plan = preview(db.conn(), &path, None).unwrap();
        assert_eq!((plan.valid, plan.errors, plan.roundings), (1, 2, 0));
        assert!(plan.rows[0].error.as_ref().unwrap().contains("возврата"));
        assert!(plan.rows[1].error.as_ref().unwrap().contains("округление"));
        assert!(import(db.conn_mut(), &path, false, None).is_err());
        assert!(accounts::list(db.conn(), false).unwrap().is_empty());
        assert_eq!(import(db.conn_mut(), &path, true, None).unwrap().added, 1);
        let accounts = accounts::list(db.conn(), false).unwrap();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].balance, -9_000);
        assert_eq!(import(db.conn_mut(), &path, true, None).unwrap().added, 0);
    }

    /// Та же выгрузка через «Импорт из папки»: читается, а повтор не удваивается.
    #[test]
    fn folder_reads_tbank_operations_xlsx() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(
            testdata("tbank-operations.xlsx"),
            dir.path()
                .join("Operations Sun Nov 01 2026-Wed Nov 04 2026.xlsx"),
        )
        .unwrap();
        // Старая общая привязка не назначает произвольный счёт для данного файла.
        let savings = account(db.conn(), "Накопительный");
        remember_self(db.conn(), Bank::Tbank, Some(&savings)).unwrap();
        let first = crate::auto_import::scan(db.conn_mut(), dir.path()).unwrap();
        assert_eq!(first.files[0].error, None);
        assert_eq!(first.added, 14 + 5);
        let accounts = accounts::list(db.conn(), false).unwrap();
        assert_eq!(accounts.len(), 3);
        assert_eq!(
            accounts
                .iter()
                .find(|a| a.kind == "investment")
                .unwrap()
                .balance,
            14_882
        );
        assert_eq!(
            accounts.iter().find(|a| a.id == savings).unwrap().balance,
            0
        );
        assert!(crate::auto_import::scan(db.conn_mut(), dir.path())
            .unwrap()
            .files
            .is_empty());
        assert_eq!(
            crate::import_log::history(db.conn(), 1).unwrap()[0].added,
            14 + 5
        );
        let c = db.conn();
        let refunds: i64 = c
            .query_row(
                "SELECT count(*) FROM transactions WHERE refund = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(refunds, 1);
    }
    /// Переводы «Между своими счетами»: с выбранным вторым счётом — переводы,
    /// а не расходы и доходы; выбор запоминается, повтор не удваивает.
    #[test]
    fn own_transfers_go_to_chosen_account() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations.xlsx");

        // До явного решения редактируется только план.
        let p = crate::csv_import::preview(db.conn(), &path, None).unwrap();
        assert_eq!((p.self_transfers, p.self_account_id.as_deref()), (3, None));
        assert!(!p.needs_transfer_choice);
        assert_eq!(p.rows.iter().filter(|r| r.unpaired_own_transfer).count(), 3);
        assert!(crate::import_log::history(db.conn(), 1).unwrap().is_empty());
        assert_eq!(p.rows[13].kind, "Расход");

        let p = crate::csv_import::preview_with(db.conn(), &path, None, Some(&savings)).unwrap();
        assert!(!p.needs_transfer_choice);
        let kinds: Vec<_> = [0, 8, 9, 12, 13]
            .iter()
            .map(|&i| (p.rows[i].kind.as_str(), p.rows[i].category.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("Перевод", "из «Накопительный»"),
                ("Перевод", "на «Накопительный»"),
                ("Доход", "Пополнения (новая)"),
                ("Расход", "Переводы (новая)"),
                ("Перевод", "на «Накопительный»"),
            ]
        );
        let saved =
            crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some(&savings))
                .unwrap();
        assert_eq!(saved.added, 14 + 5);
        let c = db.conn();
        let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            n("SELECT count(*) FROM transactions WHERE type = 'transfer'"),
            3 + 5
        );
        assert_eq!(
            n(&format!(
                "SELECT coalesce(sum(CASE WHEN to_account_id = '{savings}' THEN amount ELSE -amount END), 0)
                 FROM transactions WHERE type = 'transfer' AND (account_id='{savings}' OR to_account_id='{savings}')"
            )),
            4_000_000 + 2_000_000 - 1_000_000
        );
        // Переводы себе не ждут подтверждения «это перевод?».
        assert_eq!(
            n("SELECT count(*) FROM import_suggestions WHERE kind = 'transfer'"),
            0
        );
        // Повтор учитывает решение у ранее записанной строки.
        let p = crate::csv_import::preview(c, &path, None).unwrap();
        assert_eq!(p.self_account_id, None);
        assert_eq!((p.valid, p.duplicates), (0, 14));
        assert_eq!(
            crate::csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            0
        );
    }

    /// Записанные раньше расходом и доходом переводы себе не удваиваются,
    /// когда второй счёт выбрали позже: те же записи становятся переводами.
    #[test]
    fn own_transfers_chosen_later_are_not_doubled() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations.xlsx");
        crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some("")).unwrap();
        let p = crate::csv_import::preview_with(db.conn(), &path, None, Some(&savings)).unwrap();
        assert_eq!((p.valid, p.duplicates, p.to_transfers), (0, 11, 3));
    }

    #[test]
    fn explicit_personal_and_external_self_stay_separate_in_a_broader_statement() {
        use crate::csv_import::{self, BankReview};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("учебная.csv");
        let header =
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Описание\n";
        let row = |account, clock, amount, payee| {
            format!("{account};03.11.2026 {clock};{amount};RUB;Ок;Переводы;{payee}\n")
        };
        let personal = row("Карта А", "10:00:00", "-90", "Между своими счетами");
        let external = row("Карта А", "12:00:00", "-70", "Себе в другой банк");
        let masked = row("Карта Б", "15:00:00", "50", "Пополнение по СБП");
        let first = format!("{header}{personal}{external}{masked}");
        std::fs::write(&path, &first).unwrap();
        let overrides = [(2, String::new()), (4, csv_import::UNPAIRED_OWN.into())].into();
        let p =
            csv_import::preview_with_transfers(db.conn(), &path, None, None, &overrides).unwrap();
        assert_eq!(
            p.rows
                .iter()
                .map(|r| r.unpaired_own_transfer)
                .collect::<Vec<_>>(),
            [false, true, true]
        );
        let saved = csv_import::import_reviewed(
            db.conn_mut(),
            &path,
            false,
            None,
            None,
            BankReview {
                restore_archived_accounts: false,
                expected_plan: p.bank_plan_digest.as_deref(),
                decisions: &BTreeMap::new(),
                overrides: &overrides,
            },
        )
        .unwrap();
        assert_eq!(saved.added, 3);
        let later = format!(
            "{first}{}{}",
            row("Карта Б", "10:00:01", "90", "Между своими счетами"),
            row("Карта Б", "12:00:01", "70", "Между своими счетами")
        );
        std::fs::write(&path, &later).unwrap();
        let repeat = csv_import::preview(db.conn(), &path, None).unwrap();
        assert_eq!(
            (repeat.valid, repeat.duplicates, repeat.to_transfers),
            (2, 3, 0)
        );
        assert_eq!(
            repeat
                .rows
                .iter()
                .map(|r| r.unpaired_own_transfer)
                .collect::<Vec<_>>(),
            [false, true, true, true, true]
        );
        csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        let sums = crate::transactions::sum_filter(db.conn(), &Default::default()).unwrap();
        assert_eq!((sums.income, sums.expense), (0, 9_000));
        let amounts: BTreeMap<_, _> = accounts::list(db.conn(), false)
            .unwrap()
            .into_iter()
            .map(|a| (a.name, a.balance))
            .collect();
        assert_eq!(
            amounts,
            [
                ("Карта А".to_owned(), -16_000),
                ("Карта Б".to_owned(), 21_000)
            ]
            .into()
        );
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            0
        );
    }

    /// Обе стороны перевода себе в одной выписке (карты на разных счетах) —
    /// один перевод, вторая строка не записывается.
    #[test]
    fn both_sides_in_one_statement_make_one_transfer() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Карта *1111");
        let deposit = account(db.conn(), "Вклад *2222");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("operations.csv");
        std::fs::write(
            &path,
            "\"Дата операции\";\"Номер карты\";\"Статус\";\"Сумма операции\";\"Валюта операции\";\"Сумма платежа\";\"Валюта платежа\";\"Категория\";\"Описание\"\n\
             \"03.11.2026 10:00:00\";\"*1111\";\"OK\";\"-500,00\";\"RUB\";\"-500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n\
             \"03.11.2026 10:00:01\";\"*2222\";\"OK\";\"500,00\";\"RUB\";\"500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n",
        )
        .unwrap();
        let p = crate::csv_import::preview(db.conn(), &path, None).unwrap();
        assert_eq!(p.rows[0].kind, "Перевод");
        assert_eq!(p.rows[0].category, "на «Вклад *2222»");
        assert!(!p.needs_transfer_choice);
        assert!(p.rows[1].duplicate);
        assert_eq!(p.errors, 0);
        let saved = crate::csv_import::import(db.conn_mut(), &path, false, Some(&card)).unwrap();
        assert_eq!(saved.added, 1);
        let (from, to): (String, String) = db
            .conn()
            .query_row(
                "SELECT account_id, to_account_id FROM transactions WHERE type = 'transfer'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((from, to), (card.clone(), deposit));
        assert_eq!(
            crate::csv_import::import(db.conn_mut(), &path, false, Some(&card))
                .unwrap()
                .added,
            0
        );
    }

    fn write_transfer_statement(path: &Path, card: &str, amounts: &[&str]) {
        let mut csv = "Дата операции;Номер карты;Статус;Сумма операции;Валюта операции;Сумма платежа;Валюта платежа;Категория;Описание\n".to_owned();
        for amount in amounts {
            csv.push_str(&format!(
                "03.11.2026 10:00:00;{card};OK;{amount};RUB;{amount};RUB;Переводы;Между своими счетами\n"
            ));
        }
        fs::write(path, csv).unwrap();
    }

    #[test]
    fn bank_people_and_own_accounts_are_reviewed_individually_and_repeat_safely() {
        use crate::csv_import::{self, BankReview, TransferOverrides};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let main = account(db.conn(), "Учебная карта");
        let second = account(db.conn(), "Учебный резерв");
        let broker = account(db.conn(), "Учебные инвестиции");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("operations.csv");
        let mut csv = "Имя счёта;Номер карты;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Ваша категория;Описание;Учёт в аналитике\n".to_string();
        for (name, card, sum, payee) in [
            ("Учебная карта", "1111", "-200", "Учебный получатель"),
            ("Учебный резерв", "2222", "200", "Учебный отправитель"),
            ("Учебная карта", "1111", "350", "Входящий перевод по СБП"),
            ("Учебная карта", "1111", "-100", "Пополнение инвесткопилки"),
            ("Учебная карта", "1111", "50", "Вывод с брокерского счёта"),
        ] {
            csv.push_str(&format!("{name};*{card};20.11.2026 10:00:00;{sum};RUB;Ок;Переводы;Учебная категория;{payee};Нет\n"));
        }
        std::fs::write(&file, csv).unwrap();
        let preview = |db: &Storage, choices: &TransferOverrides| {
            csv_import::preview_with_transfers(db.conn(), &file, Some(&main), None, choices)
                .unwrap()
        };
        let save = |db: &mut Storage, choices: &TransferOverrides, plan: &str| {
            csv_import::import_reviewed(
                db.conn_mut(),
                &file,
                false,
                Some(&main),
                None,
                BankReview {
                    restore_archived_accounts: false,
                    expected_plan: Some(plan),
                    decisions: &BTreeMap::new(),
                    overrides: choices,
                },
            )
        };
        settings::set(
            db.conn(),
            "bank_accounts",
            &serde_json::json!({"tbank:2222": main}).to_string(),
        )
        .unwrap();
        let auto = preview(&db, &BTreeMap::new());
        assert!(!auto.needs_transfer_choice);
        assert_eq!(
            auto.rows
                .iter()
                .map(|r| r.transfer_group.unwrap())
                .collect::<Vec<_>>(),
            ["other", "other", "other", "savings", "broker"]
        );
        assert_eq!(auto.rows[1].account_id.as_ref(), Some(&second));
        let choices = [
            (auto.rows[3].line, second.clone()),
            (auto.rows[4].line, broker.clone()),
        ]
        .into();
        let p = preview(&db, &choices);
        assert!(!p.needs_transfer_choice);
        assert_eq!(
            p.rows.iter().map(|r| r.kind.as_str()).collect::<Vec<_>>(),
            ["Расход", "Доход", "Доход", "Перевод", "Перевод"]
        );
        assert!(save(&mut db, &choices, auto.bank_plan_digest.as_deref().unwrap()).is_err());
        assert!(crate::import_log::history(db.conn(), 10)
            .unwrap()
            .is_empty());
        assert_eq!(
            save(&mut db, &choices, p.bank_plan_digest.as_deref().unwrap())
                .unwrap()
                .added,
            5
        );
        assert_eq!(remembered(db.conn()).unwrap()["tbank:2222"], second);
        let repeat = preview(&db, &BTreeMap::new());
        assert_eq!(
            (
                repeat.valid,
                repeat.duplicates,
                repeat.needs_transfer_choice
            ),
            (0, 5, false)
        );
        assert_eq!(repeat.rows[4].kind, "Перевод");
        let override_row = [(auto.rows[2].line, broker.clone())].into();
        let changed = preview(&db, &override_row);
        assert_eq!(changed.to_transfers, 1);
        let saved = save(
            &mut db,
            &override_row,
            changed.bank_plan_digest.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!((saved.added, saved.converted), (0, 1));
        let totals = |c: &Connection| {
            c.query_row(
                "SELECT sum(iif(type='income',amount,0)), sum(iif(type='expense',amount,0)),
                    sum(iif(type='transfer' AND to_account_id=?1,amount,0)) FROM transactions",
                [&main],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        assert_eq!(totals(db.conn()), (20_000, 20_000, 40_000));
        let r = preview(&db, &BTreeMap::new());
        assert_eq!(
            (
                r.valid,
                r.duplicates,
                r.to_transfers,
                r.rows[2].kind.as_str()
            ),
            (0, 5, 0, "Перевод")
        );
        crate::import_log::undo(db.conn(), &saved.import_id).unwrap();
        assert_eq!(totals(db.conn()), (55_000, 20_000, 5_000));
        let r = preview(&db, &BTreeMap::new());
        assert_eq!(
            (r.valid, r.duplicates, r.rows[2].kind.as_str()),
            (0, 5, "Доход")
        );
    }

    #[test]
    fn wider_statement_keeps_manual_match_and_records_the_missing_side() {
        use crate::csv_import::{self, BankImportDecision, BankReview};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("свои.csv");
        let header =
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Описание\n";
        let debit = "Карта А;10.11.2026 11:11:00;-100;RUB;Ок;Переводы;Между своими счетами\n";
        let credit = "Карта Б;10.11.2026 11:11:01;100;RUB;Ок;Переводы;Между своими счетами\n";
        for first_side in [debit, credit] {
            let mut db = Storage::open_in_memory().unwrap();
            crate::categories::seed_defaults(db.conn()).unwrap();
            for name in ["Карта А", "Карта Б"] {
                account(db.conn(), name);
            }
            std::fs::write(&path, format!("{header}{first_side}")).unwrap();
            let (bank, ops) = read(&path).unwrap().unwrap();
            let (mut parsed, extra) = to_parsed(db.conn(), bank, &ops, None, None).unwrap();
            csv_import::create_categories(db.conn(), &mut parsed, &extra.categories).unwrap();
            let mut manual = parsed.remove(0).input.unwrap();
            manual.payee = Some("Ручная запись".into());
            let id = crate::transactions::create(db.conn(), &manual).unwrap();
            let review = csv_import::preview(db.conn(), &path, None).unwrap();
            assert_eq!((review.linked, review.doubtful), (0, 1));
            let saved = csv_import::import_reviewed(
                db.conn_mut(),
                &path,
                false,
                None,
                None,
                BankReview {
                    restore_archived_accounts: false,
                    expected_plan: review.bank_plan_digest.as_deref(),
                    decisions: &[(
                        2,
                        BankImportDecision::Link {
                            transaction_id: id.clone(),
                        },
                    )]
                    .into(),
                    overrides: &BTreeMap::new(),
                },
            )
            .unwrap();
            assert_eq!((saved.added, saved.linked), (0, 1));
            assert!(
                crate::transactions::get(db.conn(), &id)
                    .unwrap()
                    .unpaired_own_transfer
            );
            std::fs::write(&path, format!("{header}{debit}{credit}")).unwrap();
            let next = csv_import::import(db.conn_mut(), &path, false, None).unwrap();
            assert_eq!((next.added, next.converted), (1, 0));
            let balances: BTreeMap<_, _> = accounts::list(db.conn(), false)
                .unwrap()
                .into_iter()
                .map(|a| (a.name, a.balance))
                .collect();
            assert_eq!(
                balances,
                [
                    ("Карта А".to_owned(), -10_000),
                    ("Карта Б".to_owned(), 10_000)
                ]
                .into()
            );
            assert_eq!(
                csv_import::preview(db.conn(), &path, None)
                    .unwrap()
                    .duplicates,
                2
            );
            crate::import_log::undo(db.conn(), &saved.import_id).unwrap();
            assert!(
                !crate::transactions::get(db.conn(), &id)
                    .unwrap()
                    .unpaired_own_transfer
            );
        }
    }

    #[test]
    fn broker_topups_and_savings_share_one_investment_account() {
        use crate::{bank_analytics, csv_import, transactions};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Карта А");
        let second = account(db.conn(), "Карта Б");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("банк.csv");
        let header = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Ваша категория;Описание;Учёт в аналитике\n";
        let row = |account, amount, category, custom, payee, flag| {
            format!(
                "{account};10.11.2026 12:00:00;{amount};RUB;{category};{custom};{payee};{flag}\n"
            )
        };
        let debit = row(
            "Карта А",
            "-100",
            "Переводы",
            "Пополнения инвестиций",
            "Учебное начисление",
            "Да",
        );
        let savings = row(
            "Карта А",
            "-100",
            "Переводы",
            "",
            "Пополнение инвесткопилки",
            "Нет",
        );
        let withdrawal = row(
            "Карта Б",
            "100",
            "Переводы",
            "",
            "Вывод из инвесткопилки",
            "Да",
        );
        let sample = format!("{header}{debit}{savings}{withdrawal}");
        fs::write(&file, &sample).unwrap();
        let p = csv_import::preview(db.conn(), &file, None).unwrap();
        assert_eq!(p.planned_accounts.len(), 1);
        let broker = p.planned_accounts[0].id.clone();
        assert!(p.planned_accounts[0].is_broker);
        assert_eq!(accounts::list(db.conn(), false).unwrap().len(), 2);
        assert!(p.rows.iter().all(|r| r.kind == "Перевод" && !r.duplicate));
        let saved = csv_import::import(db.conn_mut(), &file, false, None).unwrap();
        assert_eq!(saved.added, 3);
        assert_eq!(
            csv_import::import(db.conn_mut(), &file, false, None)
                .unwrap()
                .added,
            0
        );
        let c = db.conn();
        let balances = |c: &Connection| {
            [card.as_str(), second.as_str(), broker.as_str()]
                .map(|id| accounts::balance(c, id, None).unwrap())
        };
        assert_eq!(balances(c), [-20_000, 10_000, 10_000]);
        let totals = transactions::sum_filter(c, &Default::default()).unwrap();
        assert_eq!((totals.expense, totals.income), (0, 0));
        let bank = bank_analytics::sums(c, &Default::default(), true)
            .unwrap()
            .sums;
        assert_eq!((bank.expense, bank.income), (10_000, 10_000));
        // При повторе сумма, до которой дотрагивались три разных назначения,
        // должна сохранить каждое фактическое списание.
        let all = accounts::list(c, false).unwrap();
        let b = all.iter().find(|a| a.id == broker).unwrap();
        assert_eq!(
            (b.kind.as_str(), b.invest_kind.as_deref()),
            ("investment", Some("broker"))
        );
        let undo = csv_import::preview(c, &file, None).unwrap();
        assert!(undo.planned_accounts.is_empty());
        crate::import_log::undo(db.conn(), &saved.import_id).unwrap();
        assert_eq!(balances(db.conn()), [0, 0, 0]);
    }

    #[test]
    fn separate_broker_statements_confirm_one_movement_in_either_order() {
        use crate::csv_import;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("брокер.csv");
        let header = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание\n";
        let card = "Карта;10.11.2026 11:59:59;-314;RUB;Переводы;Пополнение инвестиций\n";
        for (broker, first_credit, combined) in [
            (
                "Инвесткопилка;11.11.2026;314;RUB;Пополнения;Инвесткопилка\n",
                true,
                false,
            ),
            (
                "Инвесткопилка;11.11.2026;314;RUB;Пополнения;Инвесткопилка\n",
                false,
                false,
            ),
            (
                "Брокерский счёт;11.11.2026;314;RUB;Переводы;Между своими счетами\n",
                false,
                true,
            ),
            (
                "Инвесткопилка;10.11.2026 12:00:01;314;RUB;Пополнения;Инвесткопилка\n",
                true,
                true,
            ),
        ] {
            let mut db = Storage::open_in_memory().unwrap();
            crate::categories::seed_defaults(db.conn()).unwrap();
            let card_id = account(db.conn(), "Карта");
            let load = |db: &mut Storage, rows: &str| {
                fs::write(&path, format!("{header}{rows}")).unwrap();
                csv_import::import(db.conn_mut(), &path, false, None).unwrap()
            };
            let (first, second) = if first_credit {
                (broker, card)
            } else {
                (card, broker)
            };
            if combined {
                assert_eq!(load(&mut db, &format!("{first}{second}")).added, 1);
            } else {
                assert_eq!(load(&mut db, first).added, 1);
                let second_import = load(&mut db, second);
                assert_eq!(second_import.added, 0);
                assert_eq!(second_import.converted, usize::from(first_credit));
            }
            assert_eq!(load(&mut db, first).added, 0);
            assert_eq!(load(&mut db, second).added, 0);
            assert_eq!(load(&mut db, &format!("{card}{broker}")).added, 0);
            let c = db.conn();
            assert_eq!(
                c.query_row("SELECT count(*) FROM transactions", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                1
            );
            let accounts = accounts::list(c, false).unwrap();
            assert_eq!(accounts.len(), 2);
            assert_eq!(
                accounts
                    .iter()
                    .find(|a| a.kind == "investment")
                    .unwrap()
                    .balance,
                31_400
            );
            assert_eq!(accounts::balance(c, &card_id, None).unwrap(), -31_400);
            assert_eq!(
                c.query_row("SELECT count(*) FROM bank_legs", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                2
            );
        }
    }

    #[test]
    fn broker_confirmation_respects_the_selected_card_and_repeated_statement() {
        use crate::csv_import::{self, BankReview};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let a = account(db.conn(), "Карта А");
        let b = account(db.conn(), "Карта Б");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("взносы.csv");
        let header = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Ваша категория;Описание\n";
        let outgoing = |name: &str, day| {
            format!("{name};{day}.11.2026;-100;RUB;Инвесткопилка;Накопления;Взнос\n")
        };
        let credit = "Инвесткопилка;11.11.2026;100;RUB;Переводы;;Инвесткопилка\n";
        let write = |rows: String| fs::write(&path, format!("{header}{rows}")).unwrap();
        write(format!(
            "{}{}",
            outgoing("Карта А", 10),
            outgoing("Карта Б", 10)
        ));
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            2
        );
        let broker = accounts::list(db.conn(), false)
            .unwrap()
            .into_iter()
            .find(|a| a.kind == "investment")
            .unwrap()
            .id;
        write(credit.to_owned());
        let p = csv_import::preview(db.conn(), &path, None).unwrap();
        assert!(p.rows[0].error.is_some());
        assert!(csv_import::import(db.conn_mut(), &path, false, None).is_err());
        assert_eq!(accounts::balance(db.conn(), &broker, None).unwrap(), 20_000);
        let overrides = [(p.rows[0].line, a.clone())].into();
        let p =
            csv_import::preview_with_transfers(db.conn(), &path, None, None, &overrides).unwrap();
        assert_eq!(p.duplicates, 1);
        csv_import::import_reviewed(
            db.conn_mut(),
            &path,
            false,
            None,
            None,
            BankReview {
                restore_archived_accounts: false,
                expected_plan: p.bank_plan_digest.as_deref(),
                decisions: &BTreeMap::new(),
                overrides: &overrides,
            },
        )
        .unwrap();
        write(format!(
            "{}{credit}{}",
            outgoing("Карта А", 10),
            outgoing("Карта А", 12)
        ));
        let p = csv_import::preview(db.conn(), &path, None).unwrap();
        assert_eq!(p.rows[2].category, "на «Брокерский счёт»");
        let decisions = [(p.rows[2].line, csv_import::BankImportDecision::Add)].into();
        assert_eq!(
            csv_import::import_with_decisions(
                db.conn_mut(),
                &path,
                false,
                None,
                None,
                p.bank_plan_digest.as_deref(),
                &decisions
            )
            .unwrap()
            .added,
            1
        );
        let c = db.conn();
        assert_eq!(
            [a, b, broker].map(|id| accounts::balance(c, &id, None).unwrap()),
            [-20_000, -10_000, 30_000]
        );
    }

    #[test]
    fn ambiguous_broker_legs_in_one_file_cannot_post_the_same_balance_twice() {
        use crate::csv_import;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("две-стороны.csv");
        for label in ["Пополнение инвестиций", "Между своими счетами"]
        {
            let mut db = Storage::open_in_memory().unwrap();
            crate::categories::seed_defaults(db.conn()).unwrap();
            let card = account(db.conn(), "Карта");
            fs::write(&path, format!("Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание\nКарта;10.11.2026;-100;RUB;Переводы;{label}\nИнвесткопилка;11.11.2026;100;RUB;Переводы;Инвесткопилка\nБрокерский счёт;12.11.2026;100;RUB;Переводы;Инвесткопилка\n")).unwrap();
            let p = csv_import::preview(db.conn(), &path, None).unwrap();
            let broker = p.planned_accounts[0].id.clone();
            assert!(p.rows.iter().all(|r| r.unpaired_own_transfer));
            for (i, other) in [(0, &broker), (1, &card)] {
                let overrides = [(p.rows[i].line, other.clone())].into();
                let manual =
                    csv_import::preview_with_transfers(db.conn(), &path, None, None, &overrides)
                        .unwrap();
                assert!(manual.rows[i].error.is_some());
            }
            assert_eq!(
                csv_import::import(db.conn_mut(), &path, false, None)
                    .unwrap()
                    .added,
                3
            );
            assert_eq!(
                [&card, &broker].map(|id| accounts::balance(db.conn(), id, None).unwrap()),
                [-10_000, 20_000]
            );
        }
    }

    #[test]
    fn broker_label_on_the_broker_alone_pairs_a_unique_card_movement() {
        use crate::csv_import;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("брокер.csv");
        for broker_day in ["10.11.2026", "11.11.2026"] {
            for card_amount in [-100, 100] {
                let mut db = Storage::open_in_memory().unwrap();
                crate::categories::seed_defaults(db.conn()).unwrap();
                let card = account(db.conn(), "Карта");
                let broker_amount = -card_amount;
                fs::write(&path, format!("Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание\nКарта;10.11.2026;{card_amount};RUB;Переводы;Между своими счетами\nИнвесткопилка;{broker_day};{broker_amount};RUB;Переводы;Инвесткопилка\n")).unwrap();
                let broker = csv_import::preview(db.conn(), &path, None)
                    .unwrap()
                    .planned_accounts[0]
                    .id
                    .clone();
                let result = csv_import::import(db.conn_mut(), &path, false, None).unwrap();
                assert_eq!(result.added, 1);
                assert_eq!(
                    [&card, &broker].map(|id| accounts::balance(db.conn(), id, None).unwrap()),
                    [card_amount * 100, broker_amount * 100]
                );
                assert_eq!(
                    csv_import::preview(db.conn(), &path, None)
                        .unwrap()
                        .duplicates,
                    2
                );
            }
        }
    }

    #[test]
    fn broker_destination_keeps_ambiguous_and_manual_choices() {
        use crate::csv_import::{self, BankReview};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Карта");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("переводы.csv");
        fs::write(&path,"Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание\nКарта;10.11.2026;-200;RUB;Прочие;Пополнение инвестиций\n").unwrap();
        let p = csv_import::preview(db.conn(), &path, None).unwrap();
        for &(v, own) in &[("@own", true), ("", false)] {
            let overrides = [(p.rows[0].line, v.to_string())].into();
            let p = csv_import::preview_with_transfers(db.conn(), &path, None, None, &overrides)
                .unwrap();
            assert!(p.planned_accounts.is_empty());
            let saved = csv_import::import_reviewed(
                db.conn_mut(),
                &path,
                false,
                None,
                None,
                BankReview {
                    restore_archived_accounts: false,
                    expected_plan: p.bank_plan_digest.as_deref(),
                    decisions: &BTreeMap::new(),
                    overrides: &overrides,
                },
            )
            .unwrap();
            let again = csv_import::preview(db.conn(), &path, None).unwrap();
            assert_eq!(
                (
                    again.duplicates,
                    again.to_transfers,
                    again.rows[0].unpaired_own_transfer
                ),
                (1, 0, own)
            );
            assert!(again.planned_accounts.is_empty());
            crate::import_log::undo(db.conn(), &saved.import_id).unwrap();
        }
        let broker = |c: &Connection, name: &str, kind: &str, cur: &str| {
            accounts::create(
                c,
                &AccountInput {
                    name: name.into(),
                    kind: "investment".into(),
                    currency_code: cur.into(),
                    opening_balance: 0,
                    opening_date: "2026-01-01".into(),
                    credit_limit: None,
                    include_in_total: true,
                    invest_kind: Some(kind.into()),
                },
            )
            .unwrap()
        };
        broker(db.conn(), "Первый", "broker", "RUB");
        broker(db.conn(), "Валютный", "broker", "USD");
        broker(db.conn(), "ИИС", "iis", "RUB");
        let one = csv_import::preview(db.conn(), &path, None).unwrap();
        assert_eq!(one.rows[0].category, "на «Первый»");
        broker(db.conn(), "Второй", "broker", "RUB");
        let many = csv_import::preview(db.conn(), &path, None).unwrap();
        assert!(many.rows[0].unpaired_own_transfer);
        assert!(many.planned_accounts.is_empty());
        assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), 0);
    }

    #[test]
    fn same_second_transfers_require_the_original_statement_description() {
        use crate::csv_import;
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("банк.csv");
        let header =
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Описание\n";
        let row = |a, amount, payee| {
            format!("{a};10.11.2026 12:00:00;{amount};RUB;Ок;Переводы;{payee}\n")
        };
        std::fs::write(
            &path,
            format!(
                "{header}{}{}",
                row("Карта А", "-100", "Между своими счетами"),
                row("Карта Б", "100", "Между своими счетами")
            ),
        )
        .unwrap();
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            1
        );
        let b = accounts::list(db.conn(), false)
            .unwrap()
            .into_iter()
            .find(|a| a.name == "Карта Б")
            .unwrap();
        remember_self(db.conn(), Bank::Tbank, Some(&b.id)).unwrap();
        let names = [
            "Себе в другой банк",
            "Пополнение брокерского счёта",
            "Инвесткопилка",
            "Перевод между своими картами",
        ];
        for name in names {
            std::fs::write(&path, format!("{header}{}", row("Карта А", "-100", name))).unwrap();
            let p = csv_import::preview(db.conn(), &path, None).unwrap();
            assert_eq!(
                (p.valid, p.duplicates, p.rows[0].unpaired_own_transfer),
                (1, 0, !broker_movement(p.rows[0].transfer_group)),
                "{name}"
            );
            assert_eq!(
                csv_import::import(db.conn_mut(), &path, false, None)
                    .unwrap()
                    .added,
                1
            );
            assert_eq!(
                csv_import::import(db.conn_mut(), &path, false, None)
                    .unwrap()
                    .added,
                0
            );
        }
        // Новая полная пара по тем же двум счетам также сохраняет обе свои стороны.
        let pair = format!(
            "{header}{}{}",
            row("Карта А", "-100", "Перевод между своими счетами"),
            row("Карта Б", "100", "Перевод между своими счетами")
        );
        std::fs::write(&path, pair).unwrap();
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            1
        );
        for name in ["Перевод между своими счетами", "Между своими счетами"]
        {
            for (account, amount) in [("Карта А", "-100"), ("Карта Б", "100")] {
                std::fs::write(&path, format!("{header}{}", row(account, amount, name))).unwrap();
                let p = csv_import::preview(db.conn(), &path, None).unwrap();
                assert_eq!(
                    (p.valid, p.duplicates, p.rows[0].kind.as_str()),
                    (0, 1, "Перевод")
                );
            }
        }
        let accounts = accounts::list(db.conn(), false).unwrap();
        assert_eq!(
            accounts
                .iter()
                .find(|a| a.name == "Карта А")
                .unwrap()
                .balance,
            -60_000
        );
    }

    #[test]
    fn mapped_csv_converted_in_journal_is_one_transfer_in_the_native_statement() {
        use crate::csv_import::{self, profiles};
        let dir = tempfile::tempdir().unwrap();
        let mapped = dir.path().join("таблица.csv");
        let native = dir.path().join("банк.csv");
        let payee = "Между своими счетами";
        std::fs::write(&native, format!("Имя счёта;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Описание\nКарта А;20.10.2026 10:00:00;-100;RUB;Ок;Переводы;{payee}\nКарта Б;20.10.2026 10:00:01;100;RUB;Ок;Переводы;{payee}\n")).unwrap();
        let old_key = format!("{}{}:2", profiles::SOURCE_KEY_PREFIX, "0".repeat(64));
        for (original, legacy_key) in [(payee, None), ("", None), ("", Some(old_key.as_str()))] {
            let mut db = Storage::open_in_memory().unwrap();
            crate::categories::seed_defaults(db.conn()).unwrap();
            let a = account(db.conn(), "Карта А");
            let b = account(db.conn(), "Карта Б");
            std::fs::write(
                &mapped,
                format!("Дата;Сумма;Получатель\n20.10.2026;-100;{original}\n"),
            )
            .unwrap();
            let sample = profiles::inspect(&mapped, None, None).unwrap();
            let opts = profiles::CsvImportOptions {
                mapping: profiles::CsvMapping {
                    headers: sample.headers,
                    delimiter: sample.delimiter,
                    encoding: sample.encoding,
                    date_format: profiles::DateFormat::Standard,
                    date: 0,
                    amount: profiles::AmountColumn::Signed { column: 1 },
                    payee: Some(2),
                    note: None,
                    currency: None,
                },
                decisions: Default::default(),
            };
            assert_eq!(
                profiles::import(db.conn_mut(), &mapped, false, &a, &opts)
                    .unwrap()
                    .added,
                1
            );
            let id: String = db
                .conn()
                .query_row("SELECT id FROM transactions", [], |r| r.get(0))
                .unwrap();
            if let Some(legacy_key) = legacy_key {
                db.conn()
                    .execute(
                        "UPDATE import_keys SET bank_payee=?1 WHERE transaction_id=?2",
                        params![legacy_key, id],
                    )
                    .unwrap();
            }
            crate::transactions::update(
                db.conn(),
                &id,
                &TxnInput {
                    kind: "transfer".into(),
                    date: "2026-10-20".into(),
                    account_id: a.clone(),
                    to_account_id: Some(b.clone()),
                    amount: 10_000,
                    to_amount: None,
                    category_id: None,
                    payee: None,
                    note: None,
                },
            )
            .unwrap();
            for _ in 0..2 {
                let review = csv_import::preview(db.conn(), &native, None).unwrap();
                assert_eq!(
                    (review.valid, review.duplicates),
                    (0, 2),
                    "исходное описание {original:?}"
                );
                assert_eq!(
                    csv_import::import(db.conn_mut(), &native, false, None)
                        .unwrap()
                        .added,
                    0
                );
            }
            // У той же стороны могут сохраняться имена и из профиля, и из подтверждённой
            // банковской связи. Оба узнаются независимо от порядка чтения таблиц.
            if original == payee {
                let alias = "Перевод между своими картами";
                db.conn().execute("UPDATE import_links SET bank_payee=?1 WHERE transaction_id=?2 AND account_id=?3",
                    params![format!("{}{alias}",crate::import_log::RAW_LINK_PREFIX),id,a]).unwrap();
                let index = StatementTimes::load(db.conn(), &[]).unwrap();
                for known in [payee, alias] {
                    assert_eq!(index.matches_transfer_payee(&id, &a, known), Some(true));
                }
                assert_eq!(
                    index.matches_transfer_payee(&id, &a, "Перевод самому себе"),
                    Some(false)
                );
            }
            let balances: BTreeMap<_, _> = accounts::list(db.conn(), false)
                .unwrap()
                .into_iter()
                .map(|a| (a.id, a.balance))
                .collect();
            assert_eq!(balances, [(a, -10_000), (b, 10_000)].into());
        }
    }

    fn manual_transfer(c: &Connection, from: &str, to: &str, date: &str) -> String {
        crate::transactions::create(
            c,
            &TxnInput {
                kind: "transfer".into(),
                date: date.into(),
                account_id: from.into(),
                amount: 50_000,
                category_id: None,
                to_account_id: Some(to.into()),
                to_amount: None,
                payee: None,
                note: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn own_pairs_verify_both_currencies_and_possible_sources() {
        let db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        for name in ["Карта А", "Карта Б", "Карта В"] {
            account(db.conn(), name);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pair.csv");
        let write = |rows: &[(&str, &str, &str)]| {
            let mut csv = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Описание\n".to_string();
            for (name, amount, currency) in rows {
                csv.push_str(&format!("{name};03.11.2026 10:00:00;{amount};{currency};Ок;Переводы;Между своими счетами\n"));
            }
            std::fs::write(&path, csv).unwrap();
            crate::csv_import::preview(db.conn(), &path, None).unwrap()
        };
        for (out, inc) in [("RUB", "EUR"), ("EUR", "RUB")] {
            let p = write(&[("Карта А", "-100", out), ("Карта Б", "100", inc)]);
            // Второй валютный счёт будет создан, две разные валюты не образуют пару.
            assert_eq!(p.planned_accounts.len(), 1);
            assert_eq!(p.planned_accounts[0].currency_code, "EUR");
            assert_eq!(
                (p.errors, p.duplicates, p.needs_transfer_choice),
                (0, 0, false)
            );
        }
        let p = write(&[
            ("Карта А", "-100", "RUB"),
            ("Карта Б", "-100", "RUB"),
            ("Карта В", "100", "RUB"),
        ]);
        assert_eq!(
            (p.errors, p.duplicates, p.needs_transfer_choice),
            (0, 0, false)
        );
        let p = write(&[
            ("Карта Б", "-100", "RUB"),
            ("Карта В", "-100", "RUB"),
            ("Карта А", "100", "RUB"),
            ("Карта В", "100", "RUB"),
        ]);
        assert_eq!(
            (p.valid, p.duplicates, p.needs_transfer_choice),
            (2, 2, false)
        );
        assert_eq!(p.rows[0].category, "на «Карта В»");
        assert_eq!(p.rows[1].category, "на «Карта А»");
    }

    #[test]
    fn repeated_outgoing_bank_side_can_have_a_different_destination() {
        use crate::csv_import::{self, BankReview};
        let mut db = Storage::open_in_memory().unwrap();
        let card = account(db.conn(), "Карта *1111");
        let savings = account(db.conn(), "Вклад");
        let other = account(db.conn(), "Другой");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("card.csv");
        write_transfer_statement(&path, "*1111", &["-500,00"]);
        csv_import::import_with(db.conn_mut(), &path, false, Some(&card), Some(&savings)).unwrap();
        write_transfer_statement(&path, "*1111", &["-500,00", "-500,00"]);
        let p = csv_import::preview(db.conn(), &path, Some(&card)).unwrap();
        let choices = [(p.rows[0].line, savings), (p.rows[1].line, other.clone())].into();
        let p = csv_import::preview_with_transfers(db.conn(), &path, Some(&card), None, &choices)
            .unwrap();
        assert_eq!((p.valid, p.duplicates), (1, 1));
        let saved = csv_import::import_reviewed(
            db.conn_mut(),
            &path,
            false,
            Some(&card),
            None,
            BankReview {
                restore_archived_accounts: false,
                expected_plan: p.bank_plan_digest.as_deref(),
                decisions: &BTreeMap::new(),
                overrides: &choices,
            },
        )
        .unwrap();
        assert_eq!(saved.added, 1);
        let repeat = csv_import::preview(db.conn(), &path, Some(&card)).unwrap();
        assert_eq!(
            (repeat.valid, repeat.duplicates, repeat.to_transfers),
            (0, 2, 0)
        );
        accounts::set_archived(db.conn(), &other, true).unwrap();
        let repeat = csv_import::preview(db.conn(), &path, Some(&card)).unwrap();
        assert_eq!(
            (
                repeat.valid,
                repeat.duplicates,
                repeat.needs_transfer_choice
            ),
            (0, 2, false)
        );
    }

    #[test]
    fn full_transfer_to_another_account_is_not_linked_to_manual_transfer() {
        use crate::csv_import::{import_with, preview_with};
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = account(c, "Карта *1111");
        let deposit = account(c, "Вклад");
        let other = account(c, "Копилка");
        manual_transfer(c, &card, &other, "2026-11-03");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("card.csv");
        write_transfer_statement(&path, "*1111", &["-500,00"]);
        let p = preview_with(c, &path, Some(&card), Some(&deposit)).unwrap();
        assert_eq!((p.valid, p.linked, p.doubtful, p.duplicates), (1, 0, 0, 0));
        let saved = import_with(db.conn_mut(), &path, false, Some(&card), Some(&deposit)).unwrap();
        assert_eq!((saved.added, saved.linked), (1, 0));
        for to in [&deposit, &other] {
            let count: i64 = db
                .conn()
                .query_row(
                    "SELECT count(*) FROM transactions WHERE type = 'transfer'
                     AND account_id = ?1 AND to_account_id = ?2 AND amount = 50000",
                    params![card, to],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1);
        }
    }

    #[test]
    fn similar_directed_transfer_needs_an_explicit_add_or_skip() {
        use crate::csv_import::{import_with_decisions, preview_with, BankImportDecision};
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = account(c, "Карта *1111");
        let deposit = account(c, "Вклад");
        let manual = manual_transfer(c, &card, &deposit, "2026-11-02");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("card.csv");
        write_transfer_statement(&file, "*1111", &["-500,00"]);
        let p = preview_with(c, &file, Some(&card), Some(&deposit)).unwrap();
        let line = p.rows[0].line;
        assert_eq!((p.linked, p.doubtful, p.rows[0].maybe), (0, 1, 1));
        assert_eq!(p.matches[&line][0].id, manual);
        let load = |db: &mut Storage, decision: Option<BankImportDecision>| {
            let decisions = decision.into_iter().map(|d| (line, d)).collect();
            import_with_decisions(
                db.conn_mut(),
                &file,
                false,
                Some(&card),
                Some(&deposit),
                p.bank_plan_digest.as_deref(),
                &decisions,
            )
        };
        let counts = |db: &Storage| -> (i64, i64) {
            db.conn().query_row(
                "SELECT (SELECT count(*) FROM transactions), (SELECT count(*) FROM import_batches)",
                [], |r| Ok((r.get(0)?, r.get(1)?)),
            ).unwrap()
        };
        assert!(load(&mut db, None)
            .unwrap_err()
            .to_string()
            .contains("выберите действие"));
        let link = BankImportDecision::Link {
            transaction_id: manual,
        };
        assert!(load(&mut db, Some(link))
            .unwrap_err()
            .to_string()
            .contains("добавление или пропуск"));
        assert_eq!(counts(&db), (1, 0));
        let skipped = load(&mut db, Some(BankImportDecision::Skip)).unwrap();
        assert_eq!((skipped.added, skipped.linked), (0, 0));
        assert_eq!(counts(&db), (1, 1));
        let added = load(&mut db, Some(BankImportDecision::Add)).unwrap();
        assert_eq!((added.added, added.linked), (1, 0));
        assert_eq!(counts(&db), (2, 2));
        let p = preview_with(db.conn(), &file, Some(&card), Some(&deposit)).unwrap();
        assert_eq!((p.duplicates, p.doubtful), (1, 0));
    }

    #[test]
    fn exact_transfer_reserves_each_statement_side_before_matching_ordinary_rows() {
        use crate::csv_import::{import_with, preview_with};
        for both_sides in [false, true] {
            let mut db = Storage::open_in_memory().unwrap();
            let c = db.conn();
            crate::categories::seed_defaults(c).unwrap();
            let card = account(c, "Карта *1111");
            let deposit = account(c, "Вклад *2222");
            manual_transfer(c, &card, &deposit, "2026-11-03");
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("card.csv");
            let mut csv = "Дата операции;Номер карты;Статус;Сумма операции;Валюта операции;Категория;Описание\n".to_owned();
            csv.push_str("03.11.2026;*1111;OK;-500,00;RUB;Супермаркеты;Магазин\n");
            if both_sides {
                csv.push_str("03.11.2026;*2222;OK;500,00;RUB;Зарплата;Работа\n");
                csv.push_str("03.11.2026;*2222;OK;500,00;RUB;Переводы;Между своими счетами\n");
            }
            csv.push_str("03.11.2026;*1111;OK;-500,00;RUB;Переводы;Между своими счетами\n");
            fs::write(&file, csv).unwrap();
            let n = if both_sides { 2 } else { 1 };
            let p = preview_with(c, &file, Some(&card), Some(&deposit)).unwrap();
            assert_eq!(
                (p.valid, p.duplicates, p.linked, p.doubtful, p.errors),
                (n, n, 0, 0, 0)
            );
            let s = import_with(db.conn_mut(), &file, false, Some(&card), Some(&deposit)).unwrap();
            assert_eq!((s.added, s.linked), (n, 0));
            let counts: (i64, i64, i64) = db
                .conn()
                .query_row(
                    "SELECT count(*) FILTER (WHERE type = 'transfer'),
                        count(*) FILTER (WHERE type = 'expense' AND account_id = ?1),
                        count(*) FILTER (WHERE type = 'income' AND account_id = ?2)
                 FROM transactions WHERE amount = 50000",
                    params![card, deposit],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(counts, (1, 1, i64::from(both_sides)));
        }
    }

    #[test]
    fn nearby_full_transfer_and_competing_rows_require_review_on_both_accounts() {
        use crate::csv_import::{import_with, preview_with};
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта *1111");
        let deposit = account(c, "Вклад *2222");
        manual_transfer(c, &card, &deposit, "2026-11-02");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("card.csv");
        write_transfer_statement(&file, "*1111", &["-500,00"]);
        let mut csv = fs::read_to_string(&file).unwrap();
        csv.push_str("03.11.2026;*1111;OK;-500,00;RUB;-500,00;RUB;Супермаркеты;Магазин\n");
        fs::write(&file, &csv).unwrap();
        let p = preview_with(c, &file, Some(&card), Some(&deposit)).unwrap();
        assert_eq!((p.linked, p.doubtful), (0, 2));
        csv.push_str("03.11.2026;*2222;OK;500,00;RUB;500,00;RUB;Зарплата;Работа\n");
        fs::write(&file, csv).unwrap();
        let p = preview_with(c, &file, Some(&card), Some(&deposit)).unwrap();
        assert_eq!((p.linked, p.doubtful), (0, 3));
        let err =
            import_with(db.conn_mut(), &file, false, Some(&card), Some(&deposit)).unwrap_err();
        assert!(err.to_string().contains("выберите действие"));
    }

    #[test]
    fn opposite_statement_sides_repeat_only_the_same_directed_transfer() {
        use crate::csv_import::{import_with, preview_with};
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("card.csv");
        let incoming = dir.path().join("deposit.csv");
        write_transfer_statement(&out, "*1111", &["-500,00"]);
        // Одинаковые суммы и дата. Первая строка B → A, вторая подтверждает A → B.
        write_transfer_statement(&incoming, "*2222", &["-500,00", "500,00"]);
        for delete_original in [false, true] {
            let mut db = Storage::open_in_memory().unwrap();
            let card = account(db.conn(), "Карта *1111");
            let deposit = account(db.conn(), "Вклад *2222");
            let saved =
                import_with(db.conn_mut(), &out, false, Some(&card), Some(&deposit)).unwrap();
            assert_eq!(saved.added, 1);
            if delete_original {
                let id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM transactions WHERE import_id = ?1",
                        [&saved.import_id],
                        |r| r.get(0),
                    )
                    .unwrap();
                crate::transactions::delete(db.conn(), &id).unwrap();
            }
            let p = preview_with(db.conn(), &incoming, Some(&deposit), Some(&card)).unwrap();
            assert_eq!((p.valid, p.duplicates), (1, 1));
            assert!(!p.rows[0].duplicate && p.rows[1].duplicate);
            let saved =
                import_with(db.conn_mut(), &incoming, false, Some(&deposit), Some(&card)).unwrap();
            assert_eq!((saved.added, saved.linked), (1, 0));
            let counts: (i64, i64) = db
                .conn()
                .query_row(
                    "SELECT count(*) FILTER (WHERE account_id = ?1 AND to_account_id = ?2),
                        count(*) FILTER (WHERE account_id = ?2 AND to_account_id = ?1)
                 FROM transactions WHERE type = 'transfer' AND amount = 50000",
                    params![card, deposit],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(counts, (i64::from(!delete_original), 1));
            let repeated = preview_with(db.conn(), &incoming, Some(&deposit), Some(&card)).unwrap();
            assert_eq!((repeated.valid, repeated.duplicates), (0, 2));
        }
    }

    /// Банк исключил внешнее пополнение из своей аналитики. Принадлежность
    /// встречного счёта не установлена, поэтому это обычный доход.
    #[test]
    fn bank_analytics_flag_does_not_change_external_income() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let premium = account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations-analytics.csv");
        let p = crate::csv_import::preview_with(db.conn(), &path, None, Some(&savings)).unwrap();
        assert_eq!(p.self_transfers, 3);
        let kinds: Vec<_> = p.rows.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "Перевод",
                "Доход",
                "Расход",
                "Расход",
                "Перевод",
                "Перевод",
                "Расход",
                "Доход",
                "Доход"
            ]
        );
        crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some(&savings)).unwrap();
        let c = db.conn();
        let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            n(&format!("SELECT sum(amount) FROM transactions WHERE type = 'expense' AND account_id = '{premium}'")),
            17_000 * 2 + 210_948
        );
        assert_eq!(
            n(&format!("SELECT sum(amount) FROM transactions WHERE type = 'income' AND account_id = '{premium}'")),
            154_380 + 10_258_600 + 2_030_691
        );
        // Обед в одном кафе два дня подряд — две строки банка, не «Дубль?».
        let checks = crate::checks::list(c, "2026-11-14").unwrap();
        assert!(checks.iter().all(|ch| ch.kind != "duplicate"), "{checks:?}");
    }

    /// Выписка загружена без второго счёта (переводы — расходом и доходом), потом
    /// более свежая выписка за пересекающийся период с выбранным счётом: те же
    /// записи становятся переводами (теги и заметки остаются), новых нет.
    #[test]
    fn statement_conversion_of_reconciled_entries_requires_confirmation() {
        for target in [true, false] {
            check_conversion(target);
        }
    }

    fn check_conversion(target: bool) {
        use crate::{csv_import, reconciliation};
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations-analytics.csv");
        let conn = db.conn_mut();
        csv_import::import_with(conn, &path, false, None, Some("")).unwrap();
        let date = "2027-01-01";
        let side = if target { &savings } else { &card };
        let mark = reconciliation::preview(conn, side, date).unwrap();
        reconciliation::complete(conn, side, date, mark.balance, &mark.revision).unwrap();
        let p = csv_import::preview_with(conn, &path, None, Some(&savings)).unwrap();
        let load = |db: &mut Connection, key: Option<&str>| {
            csv_import::import_confirmed(
                db,
                &path,
                false,
                None,
                Some(&savings),
                csv_import::BankReview {
                    expected_plan: p.bank_plan_digest.as_deref(),
                    decisions: &Default::default(),
                    overrides: &Default::default(),
                    restore_archived_accounts: false,
                },
                key,
            )
        };
        let error = load(conn, None).unwrap_err().to_string();
        assert!(error.starts_with("KAZNA_RECONCILED|"), "{error}");
        assert!(!reconciliation::list(conn).unwrap()[0].stale);
        assert_eq!(
            csv_import::preview_with(conn, &path, None, Some(&savings))
                .unwrap()
                .to_transfers,
            3
        );
        let result = load(conn, error.split('|').nth(1)).unwrap();
        assert_eq!(result.converted, 3);
        assert!(
            crate::import_log::undo_checked(conn, &result.import_id, None)
                .unwrap_err()
                .to_string()
                .starts_with("KAZNA_RECONCILED|")
        );
    }

    #[test]
    fn fresher_statement_turns_loaded_rows_into_transfers() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let premium = account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations-analytics.csv");
        let first =
            crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some("")).unwrap();
        assert_eq!(first.added, 9);
        let c = db.conn();
        let n = |c: &Connection, sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            n(
                c,
                "SELECT count(*) FROM transactions WHERE type = 'transfer'"
            ),
            0
        );
        let copilka: String = c
            .query_row(
                "SELECT id FROM transactions WHERE payee = 'Инвесткопилка'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        c.execute(
            "UPDATE transactions SET note = 'моя заметка' WHERE id = ?1",
            [&copilka],
        )
        .unwrap();

        let p = crate::csv_import::preview_with(c, &path, None, Some(&savings)).unwrap();
        assert_eq!((p.valid, p.duplicates, p.to_transfers), (0, 6, 3));
        assert!(p.rows[0].to_transfer && !p.rows[0].duplicate);
        let again =
            crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some(&savings))
                .unwrap();
        assert_eq!((again.added, again.converted), (0, 3));
        let c = db.conn();
        assert_eq!(n(c, "SELECT count(*) FROM transactions"), 9);
        assert_eq!(
            n(
                c,
                "SELECT count(*) FROM transactions WHERE type = 'transfer'"
            ),
            3
        );
        let (kind, note, to): (String, Option<String>, Option<String>) = c
            .query_row(
                "SELECT type, note, to_account_id FROM transactions WHERE id = ?1",
                [&copilka],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (kind.as_str(), note.as_deref(), to.as_deref()),
            ("transfer", Some("моя заметка"), Some(savings.as_str()))
        );
        assert_eq!(
            n(c, &format!("SELECT sum(amount) FROM transactions WHERE type = 'income' AND account_id = '{premium}'")),
            154_380 + 10_258_600 + 2_030_691
        );
        // Третья загрузка — ничего не меняет.
        let p = crate::csv_import::preview_with(c, &path, None, Some(&savings)).unwrap();
        assert_eq!((p.valid, p.duplicates, p.to_transfers), (0, 9, 0));
    }

    /// Удалённую вручную операцию следующая выписка не возвращает (и разбитый
    /// чек — одна строка), а после отмены загрузки выписка грузится целиком.
    #[test]
    fn deleted_rows_do_not_come_back_but_undone_import_does() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        account(db.conn(), "Premium");
        let path = testdata("tbank-operations-analytics.csv");
        let saved =
            crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some("")).unwrap();
        let c = db.conn();
        let id = |payee: &str| -> String {
            c.query_row(
                "SELECT id FROM transactions WHERE payee = ?1",
                [payee],
                |r| r.get(0),
            )
            .unwrap()
        };
        crate::transactions::delete(c, &id("АЗС")).unwrap();
        let p = crate::csv_import::preview_with(c, &path, None, Some("")).unwrap();
        assert_eq!((p.valid, p.duplicates), (0, 9));

        // Отмена загрузки: та же выписка возвращает всё, кроме удалённого вами.
        crate::import_log::undo(c, &saved.import_id).unwrap();
        let p = crate::csv_import::preview_with(c, &path, None, Some("")).unwrap();
        assert_eq!((p.valid, p.duplicates), (8, 1));
    }

    /// Ревью #91 п.4: обе стороны перевода раньше загружены отдельно (расход с
    /// карты и доход на вклад), потом выписка с обеими: один перевод, доход на
    /// вклад не остаётся вторым. «Отменить импорт» возвращает обе записи (п.2).
    #[test]
    fn sides_loaded_apart_become_one_transfer_and_undo_brings_them_back() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Карта *1111");
        let deposit = account(db.conn(), "Вклад *2222");
        let dir = tempfile::tempdir().unwrap();
        let head = "\"Дата операции\";\"Номер карты\";\"Статус\";\"Сумма операции\";\"Валюта операции\";\"Сумма платежа\";\"Валюта платежа\";\"Категория\";\"Описание\"\n";
        let out = "\"03.11.2026 10:00:00\";\"*1111\";\"OK\";\"-500,00\";\"RUB\";\"-500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
        let inc = "\"03.11.2026 10:00:01\";\"*2222\";\"OK\";\"500,00\";\"RUB\";\"500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
        let file = |name: &str, body: String| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let a = file("a.csv", format!("{head}{out}"));
        let b = file("b.csv", format!("{head}{inc}"));
        let both = file("both.csv", format!("{head}{out}{inc}"));
        crate::csv_import::import(db.conn_mut(), &a, false, Some(&card)).unwrap();
        crate::csv_import::import(db.conn_mut(), &b, false, Some(&deposit)).unwrap();
        let n = |c: &Connection, sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        let balance = |c: &Connection, acc: &str| -> i64 {
            n(c, &format!(
                "SELECT coalesce(sum(CASE WHEN type = 'income' AND account_id = '{acc}' THEN amount
                                          WHEN type = 'expense' AND account_id = '{acc}' THEN -amount
                                          WHEN type = 'transfer' AND to_account_id = '{acc}' THEN amount
                                          WHEN type = 'transfer' AND account_id = '{acc}' THEN -amount
                                          ELSE 0 END), 0) FROM transactions"
            ))
        };
        assert_eq!(n(db.conn(), "SELECT count(*) FROM transactions"), 2);

        let p = crate::csv_import::preview_with(db.conn(), &both, Some(&card), None).unwrap();
        assert_eq!((p.valid, p.to_transfers), (0, 1));
        let saved =
            crate::csv_import::import_with(db.conn_mut(), &both, false, Some(&card), None).unwrap();
        assert_eq!((saved.added, saved.converted), (0, 1));
        let c = db.conn();
        assert_eq!(n(c, "SELECT count(*) FROM transactions"), 1);
        assert_eq!((balance(c, &card), balance(c, &deposit)), (-50_000, 50_000));
        // Повтор каждой выписки ничего не добавляет.
        for f in [&a, &b, &both] {
            let p = crate::csv_import::preview_with(c, f, None, None).unwrap();
            assert_eq!((p.valid, p.to_transfers), (0, 0), "{f:?}");
        }

        // Отмена этой выписки: расход и доход возвращаются как были.
        crate::import_log::undo(c, &saved.import_id).unwrap();
        assert_eq!(
            n(
                c,
                "SELECT count(*) FROM transactions WHERE type = 'transfer'"
            ),
            0
        );
        assert_eq!(n(c, "SELECT count(*) FROM transactions"), 2);
        assert_eq!((balance(c, &card), balance(c, &deposit)), (-50_000, 50_000));
        let p = crate::csv_import::preview_with(c, &b, Some(&deposit), Some("")).unwrap();
        assert_eq!((p.valid, p.duplicates), (0, 1));
    }

    /// Ревью #91 п.2: «Отменить импорт» свежей выписки возвращает записи,
    /// ставшие переводами, расходом и доходом (с прежними категориями).
    #[test]
    fn undo_of_fresher_statement_restores_converted_rows() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations-analytics.csv");
        crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some("")).unwrap();
        let snapshot = |c: &Connection| -> Vec<(String, String, Option<String>, Option<String>)> {
            c.prepare("SELECT id, type, category_id, payee FROM transactions ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        let before = snapshot(db.conn());
        let saved =
            crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some(&savings))
                .unwrap();
        assert_eq!(saved.converted, 3);
        crate::import_log::undo(db.conn(), &saved.import_id).unwrap();
        assert_eq!(snapshot(db.conn()), before);
    }

    /// Ревью #91 п.3: удалённый загруженный перевод не возвращается.
    #[test]
    fn deleted_imported_transfer_does_not_come_back() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations-analytics.csv");
        crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some(&savings)).unwrap();
        let c = db.conn();
        let id: String = c
            .query_row(
                "SELECT id FROM transactions WHERE type = 'transfer' AND amount = 8000000",
                [],
                |r| r.get(0),
            )
            .unwrap();
        crate::transactions::delete(c, &id).unwrap();
        let p = crate::csv_import::preview_with(c, &path, None, Some(&savings)).unwrap();
        assert_eq!((p.valid, p.duplicates, p.to_transfers), (0, 9, 0));
    }

    /// Ревью #91 (повторное) п.1: перевод собран из расхода выписки A и дохода
    /// выписки B. Отмена A возвращает доход B; отмена B — расход A как был.
    #[test]
    fn undo_of_either_side_import_keeps_the_other_side() {
        let dir = tempfile::tempdir().unwrap();
        let head = "\"Дата операции\";\"Номер карты\";\"Статус\";\"Сумма операции\";\"Валюта операции\";\"Сумма платежа\";\"Валюта платежа\";\"Категория\";\"Описание\"\n";
        let out = "\"03.11.2026 10:00:00\";\"*1111\";\"OK\";\"-500,00\";\"RUB\";\"-500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
        let inc = "\"03.11.2026 10:00:01\";\"*2222\";\"OK\";\"500,00\";\"RUB\";\"500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
        let file = |name: &str, body: String| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let a = file("a.csv", format!("{head}{out}"));
        let b = file("b.csv", format!("{head}{inc}"));
        let both = file("both.csv", format!("{head}{out}{inc}"));
        let rows = |c: &Connection| -> Vec<(String, String, i64)> {
            c.prepare("SELECT type, account_id, amount FROM transactions ORDER BY type")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        for undo_a in [true, false] {
            let mut db = Storage::open_in_memory().unwrap();
            crate::categories::seed_defaults(db.conn()).unwrap();
            let card = account(db.conn(), "Карта *1111");
            let deposit = account(db.conn(), "Вклад *2222");
            let ia = crate::csv_import::import(db.conn_mut(), &a, false, Some(&card))
                .unwrap()
                .import_id;
            let ib = crate::csv_import::import(db.conn_mut(), &b, false, Some(&deposit))
                .unwrap()
                .import_id;
            crate::csv_import::import_with(db.conn_mut(), &both, false, Some(&card), None).unwrap();
            let c = db.conn();
            assert_eq!(rows(c), [("transfer".to_string(), card.clone(), 50_000)]);
            if undo_a {
                crate::import_log::undo(c, &ia).unwrap();
                assert_eq!(rows(c), [("income".to_string(), deposit.clone(), 50_000)]);
                // Строка B узнаётся: повтор её выписки ничего не добавит.
                let p = crate::csv_import::preview_with(c, &b, Some(&deposit), Some("")).unwrap();
                assert_eq!((p.valid, p.duplicates), (0, 1));
            } else {
                crate::import_log::undo(c, &ib).unwrap();
                assert_eq!(rows(c), [("expense".to_string(), card.clone(), 50_000)]);
                let p = crate::csv_import::preview_with(c, &a, Some(&card), Some("")).unwrap();
                assert_eq!((p.valid, p.duplicates), (0, 1));
            }
        }
    }

    /// Ревью #91 (повторное) п.2: удалённый перевод A → B не мешает новому A → C.
    #[test]
    fn deleted_transfer_does_not_block_transfer_to_other_account() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let other = account(db.conn(), "Копилка");
        let path = testdata("tbank-operations-analytics.csv");
        crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some(&savings)).unwrap();
        let c = db.conn();
        let id: String = c
            .query_row(
                "SELECT id FROM transactions WHERE type = 'transfer' AND amount = 8000000",
                [],
                |r| r.get(0),
            )
            .unwrap();
        crate::transactions::delete(c, &id).unwrap();
        let p = crate::csv_import::preview_with(c, &path, None, Some(&other)).unwrap();
        let row = p.rows.iter().find(|r| r.amount == "80000,00").unwrap();
        assert!(!row.duplicate && row.error.is_none(), "{row:?}");
    }

    /// Ревью #91 (третье) п.3: расход с возвратом не превращается в перевод —
    /// строка пропускается, остальное загружается.
    #[test]
    fn purchase_with_refund_is_not_converted() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        account(db.conn(), "Premium");
        let savings = account(db.conn(), "Накопительный");
        let path = testdata("tbank-operations-analytics.csv");
        crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some("")).unwrap();
        let c = db.conn();
        let copilka: String = c
            .query_row(
                "SELECT id FROM transactions WHERE payee = 'Инвесткопилка'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        crate::refunds::create(
            c,
            &crate::refunds::RefundInput {
                of: copilka.clone(),
                date: "2026-11-14".into(),
                account_id: None,
                amount: 10_000,
                in_purchase_month: false,
                note: None,
            },
        )
        .unwrap();
        let p = crate::csv_import::preview_with(c, &path, None, Some(&savings)).unwrap();
        assert_eq!(p.to_transfers, 2);
        assert!(p.rows[0].duplicate && !p.rows[0].to_transfer);
        let saved =
            crate::csv_import::import_with(db.conn_mut(), &path, false, None, Some(&savings))
                .unwrap();
        assert_eq!((saved.added, saved.converted), (0, 2));
        let kind: String = db
            .conn()
            .query_row(
                "SELECT type FROM transactions WHERE id = ?1",
                [&copilka],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kind, "expense");
    }

    /// Ревью #91 (третье) п.2: заметку второй стороны перенесли с перевода на
    /// другую операцию — отмена импорта её не забирает.
    #[test]
    fn undo_keeps_note_moved_after_conversion() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Карта *1111");
        let deposit = account(db.conn(), "Вклад *2222");
        let dir = tempfile::tempdir().unwrap();
        let head = "\"Дата операции\";\"Номер карты\";\"Статус\";\"Сумма операции\";\"Валюта операции\";\"Сумма платежа\";\"Валюта платежа\";\"Категория\";\"Описание\"\n";
        let out = "\"03.11.2026 10:00:00\";\"*1111\";\"OK\";\"-500,00\";\"RUB\";\"-500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
        let inc = "\"03.11.2026 10:00:01\";\"*2222\";\"OK\";\"500,00\";\"RUB\";\"500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
        let file = |name: &str, body: String| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let a = file("a.csv", format!("{head}{out}"));
        let b = file("b.csv", format!("{head}{inc}"));
        let both = file("both.csv", format!("{head}{out}{inc}"));
        crate::csv_import::import(db.conn_mut(), &a, false, Some(&card)).unwrap();
        crate::csv_import::import(db.conn_mut(), &b, false, Some(&deposit)).unwrap();
        let c = db.conn();
        let income: String = c
            .query_row(
                "SELECT id FROM transactions WHERE type = 'income'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        c.execute(
            "INSERT INTO notes (id, body, transaction_id, created_at, updated_at)
             VALUES ('n1', 'чек', ?1, '2026-11-03', '2026-11-03')",
            [&income],
        )
        .unwrap();
        let saved =
            crate::csv_import::import_with(db.conn_mut(), &both, false, Some(&card), None).unwrap();
        let c = db.conn();
        let transfer: String = c
            .query_row(
                "SELECT id FROM transactions WHERE type = 'transfer'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let note_on = |c: &Connection| -> Option<String> {
            c.query_row(
                "SELECT transaction_id FROM notes WHERE id = 'n1'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(note_on(c).as_deref(), Some(transfer.as_str()));
        // Заметку перенесли на другую операцию (вклад, ручная запись).
        let other = crate::transactions::create(
            c,
            &crate::transactions::TxnInput {
                kind: "expense".into(),
                date: "2026-11-05".into(),
                account_id: deposit.clone(),
                amount: 1_000,
                category_id: c
                    .query_row(
                        "SELECT id FROM categories WHERE kind = 'expense' LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap(),
                to_account_id: None,
                to_amount: None,
                payee: None,
                note: None,
            },
        )
        .unwrap();
        c.execute(
            "UPDATE notes SET transaction_id = ?1 WHERE id = 'n1'",
            [&other],
        )
        .unwrap();
        crate::import_log::undo(c, &saved.import_id).unwrap();
        assert_eq!(note_on(c).as_deref(), Some(other.as_str()));
    }
    /// Ревью #91 (четвёртое) P1: стороны перевода загружены раньше отдельно, к
    /// расходу привязан возврат. Общая выписка не делает доход переводом (иначе
    /// карта ушла бы в −900 вместо −400) и не добавляет ничего второй раз.
    /// И наоборот: возврат на стороне дохода не даёт сделать переводом расход.
    #[test]
    fn side_with_refund_keeps_both_sides_as_they_are() {
        for refund_on_expense in [true, false] {
            let mut db = Storage::open_in_memory().unwrap();
            crate::categories::seed_defaults(db.conn()).unwrap();
            let card = account(db.conn(), "Карта *1111");
            let deposit = account(db.conn(), "Вклад *2222");
            let dir = tempfile::tempdir().unwrap();
            let head = "\"Дата операции\";\"Номер карты\";\"Статус\";\"Сумма операции\";\"Валюта операции\";\"Сумма платежа\";\"Валюта платежа\";\"Категория\";\"Описание\"\n";
            let out = "\"03.11.2026 10:00:00\";\"*1111\";\"OK\";\"-500,00\";\"RUB\";\"-500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
            let inc = "\"03.11.2026 10:00:01\";\"*2222\";\"OK\";\"500,00\";\"RUB\";\"500,00\";\"RUB\";\"Переводы\";\"Между своими счетами\"\n";
            let file = |name: &str, body: String| {
                let p = dir.path().join(name);
                std::fs::write(&p, body).unwrap();
                p
            };
            let a = file("a.csv", format!("{head}{out}"));
            let b = file("b.csv", format!("{head}{inc}"));
            let both = file("both.csv", format!("{head}{out}{inc}"));
            crate::csv_import::import_with(db.conn_mut(), &a, false, Some(&card), Some(""))
                .unwrap();
            crate::csv_import::import_with(db.conn_mut(), &b, false, Some(&deposit), Some(""))
                .unwrap();
            let c = db.conn();
            let kind = if refund_on_expense {
                "expense"
            } else {
                "income"
            };
            let of: String = c
                .query_row("SELECT id FROM transactions WHERE type = ?1", [kind], |r| {
                    r.get(0)
                })
                .unwrap();
            if refund_on_expense {
                crate::refunds::create(
                    c,
                    &crate::refunds::RefundInput {
                        of,
                        date: "2026-11-04".into(),
                        account_id: None,
                        amount: 10_000,
                        in_purchase_month: false,
                        note: None,
                    },
                )
                .unwrap();
            } else {
                c.execute("UPDATE transactions SET refund = 1 WHERE id = ?1", [&of])
                    .unwrap();
            }
            let before = (
                crate::accounts::balance(c, &card, None).unwrap(),
                crate::accounts::balance(c, &deposit, None).unwrap(),
            );
            let p = crate::csv_import::preview_with(c, &both, Some(&card), None).unwrap();
            assert_eq!((p.valid, p.to_transfers), (0, 0), "{kind}");
            let saved =
                crate::csv_import::import_with(db.conn_mut(), &both, false, Some(&card), None)
                    .unwrap();
            assert_eq!((saved.added, saved.converted), (0, 0), "{kind}");
            let c = db.conn();
            let after = (
                crate::accounts::balance(c, &card, None).unwrap(),
                crate::accounts::balance(c, &deposit, None).unwrap(),
            );
            assert_eq!(before, after, "{kind}");
            if refund_on_expense {
                assert_eq!(after.0, -40_000);
            }
        }
    }
}
