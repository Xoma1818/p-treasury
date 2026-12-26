//! Странные списания (А3) — карточка Главной «Проверьте» за последние 30 дней:
//! похоже на дубль, крупнее обычного, подорожал регулярный платёж.
//! «Всё в порядке» запоминается в `check_dismissed` по стабильному ключу
//! строки, и строка больше не появляется.

use std::collections::{HashMap, HashSet};

use chrono::Duration;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::{currencies, money, subscriptions, time, transactions, Result};

/// За сколько дней показывать.
pub const WINDOW_DAYS: i64 = 30;
/// «Крупнее обычного»: больше стольких медиан категории…
pub const LARGE_MEDIANS: i64 = 3;
/// …и больше стольких единиц основной валюты.
pub const LARGE_MIN_UNITS: i64 = 3_000;
/// За сколько дней до траты брать медиану категории (≈ 6 месяцев).
pub const LARGE_HISTORY_DAYS: i64 = 183;
/// Сколько трат категории нужно для медианы.
pub const LARGE_MIN_SAMPLES: usize = 3;
/// «Подорожало»: дороже прошлого больше чем на столько процентов.
pub const PRICE_MIN_PERCENT: i64 = 5;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// Стабильный ключ строки: по нему «Всё в порядке».
    pub key: String,
    /// `duplicate`, `large` или `price`.
    pub kind: String,
    /// «Похоже на дубль: Пятёрочка».
    pub title: String,
    /// «2 раза по 1 250 ₽: 05.10 и 06.10».
    pub detail: String,
    pub date: String,
    /// Операция, которую открывает «Открыть».
    pub transaction_id: String,
    /// У дубля — вторая (более поздняя) операция для «Удалить второй».
    pub second_id: Option<String>,
}

fn dd_mm(date: &str) -> String {
    format!("{}.{}", &date[8..10], &date[5..7])
}

fn fmt(amount: i64, minor: u32, symbol: &str) -> String {
    format!("{} {symbol}", money::format_amount(amount, minor, true))
}

fn dismissed(conn: &Connection) -> Result<HashSet<String>> {
    Ok(conn
        .prepare("SELECT key FROM check_dismissed")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// «Всё в порядке»: строка с этим ключом больше не показывается.
pub fn dismiss(conn: &Connection, key: &str) -> Result<()> {
    if key.trim().is_empty() {
        return crate::error::invalid("пустой ключ проверки");
    }
    conn.execute(
        "INSERT OR IGNORE INTO check_dismissed (key, created_at) VALUES (?1, ?2)",
        params![key, time::now_utc()],
    )?;
    Ok(())
}

struct Spend {
    id: String,
    date: String,
    created_at: String,
    amount: i64,
    account_id: String,
    payee: String,
    note: String,
    category_id: String,
    category_name: String,
    currency: String,
    symbol: String,
    minor: u32,
    split_id: Option<String>,
    /// Операция — строка выписки банка (загружена или связана с ней).
    from_bank: bool,
    excluded_from_spending: bool,
}

fn spends(conn: &Connection, from: &str, to: &str) -> Result<Vec<Spend>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.date, t.created_at, t.amount, t.account_id, trim(coalesce(t.payee, '')),
                trim(coalesce(t.note, '')), t.category_id, c.name, a.currency_code, cur.symbol,
                cur.minor_units, t.split_id,
                EXISTS (SELECT 1 FROM import_keys k WHERE k.transaction_id = t.id)
                  OR EXISTS (SELECT 1 FROM import_links l WHERE l.transaction_id = t.id),
                t.id IN (SELECT id FROM analytics_excluded_transactions)
         FROM transactions t
         JOIN accounts a ON a.id = t.account_id
         JOIN currencies cur ON cur.code = a.currency_code
         JOIN categories c ON c.id = t.category_id
         WHERE t.status = 'cleared' AND t.type = 'expense' AND likely(t.debt_id IS NULL) AND t.unpaired_own_transfer = 0
           AND t.date BETWEEN ?1 AND ?2
         ORDER BY t.date, t.created_at, t.id",
    )?;
    let rows = stmt.query_map(params![from, to], |r| {
        Ok(Spend {
            id: r.get(0)?,
            date: r.get(1)?,
            created_at: r.get(2)?,
            amount: r.get(3)?,
            account_id: r.get(4)?,
            payee: r.get(5)?,
            note: r.get(6)?,
            category_id: r.get(7)?,
            category_name: r.get(8)?,
            currency: r.get(9)?,
            symbol: r.get(10)?,
            minor: r.get(11)?,
            split_id: r.get(12)?,
            from_bank: r.get(13)?,
            excluded_from_spending: r.get(14)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn days_apart(a: &str, b: &str) -> Result<i64> {
    Ok((time::parse_date(a)? - time::parse_date(b)?)
        .num_days()
        .abs())
}

/// Сравниваемая единица: одиночная операция или разбитый чек целиком.
struct Unit<'a> {
    /// Id операции или `split:<split_id>` у чека: ключ строки и «Удалить второй».
    id: String,
    /// Операция, которую открывает «Открыть» (у чека — его первая часть).
    open_id: &'a str,
    date: &'a str,
    account_id: &'a str,
    amount: i64,
    payee: &'a str,
    note: &'a str,
    symbol: &'a str,
    minor: u32,
    /// Частей у разбитого чека; 0 — обычная операция.
    parts: usize,
    /// Строка выписки банка (у чека — хоть одна часть).
    from_bank: bool,
}

/// Префикс id разбитого чека в `second_id`.
const SPLIT_PREFIX: &str = "split:";

/// Части одного разбитого чека сводятся в одну единицу с суммой чека: так чек
/// сравнивается целиком и с другим чеком, и с одиночной операцией на ту же сумму.
fn units(list: &[Spend]) -> Vec<Unit<'_>> {
    let mut out: Vec<Unit> = Vec::new();
    let mut receipt_at: HashMap<&str, usize> = HashMap::new();
    for s in list {
        let unit = Unit {
            id: s.id.clone(),
            open_id: &s.id,
            date: &s.date,
            account_id: &s.account_id,
            amount: s.amount,
            payee: &s.payee,
            note: &s.note,
            symbol: &s.symbol,
            minor: s.minor,
            parts: 0,
            from_bank: s.from_bank,
        };
        let Some(split) = s.split_id.as_deref() else {
            out.push(unit);
            continue;
        };
        match receipt_at.get(split) {
            Some(&i) => {
                let r = &mut out[i];
                r.amount += s.amount;
                r.parts += 1;
                r.from_bank |= s.from_bank;
                // Описание общее, только если оно у всех частей одинаковое.
                if r.note.to_lowercase() != s.note.to_lowercase() {
                    r.note = "";
                }
            }
            None => {
                receipt_at.insert(split, out.len());
                out.push(Unit {
                    id: format!("{SPLIT_PREFIX}{split}"),
                    parts: 1,
                    ..unit
                });
            }
        }
    }
    out
}

/// «из 3 частей», «из 21 части».
fn parts_of(n: usize) -> String {
    let word = if n % 10 == 1 && n % 100 != 11 {
        "части"
    } else {
        "частей"
    };
    format!("{n} {word}")
}

/// Похоже на дубль: один счёт, одна сумма, тот же получатель (или то же
/// описание), тот же или соседний день, и хотя бы одна из двух записана не из
/// выписки банка. Разбитый чек сравнивается целиком
/// (сумма всех частей), а «Удалить второй» удаляет его весь.
fn duplicates(
    list: &[Spend],
    since: &str,
    hidden: &HashSet<String>,
    limit: usize,
) -> Result<Vec<Check>> {
    let all = units(list);
    let mut out = Vec::new();
    // Дата проверки — дата первого платежа. Начинаем с самых новых, чтобы
    // недельный обзор мог остановиться, не создавая все пары за каждый день.
    for (i, a) in all.iter().enumerate().rev() {
        let next_day = (time::parse_date(a.date)? + Duration::days(1)).to_string();
        if next_day.as_str() < since {
            break;
        }
        let later = &all[i + 1..];
        let end = later.partition_point(|b| b.date <= next_day.as_str());
        for b in later[..end].iter().rev() {
            if b.date < since || a.account_id != b.account_id || a.amount != b.amount {
                continue;
            }
            // Обе — разные строки выписки банка: две настоящие покупки (обед
            // в одном кафе два дня подряд), а одну строку банк дважды не даёт.
            if a.from_bank && b.from_bank {
                continue;
            }
            let same_payee =
                !a.payee.is_empty() && a.payee.to_lowercase() == b.payee.to_lowercase();
            let same_note = !a.note.is_empty() && a.note.to_lowercase() == b.note.to_lowercase();
            if !(same_payee || same_note) || days_apart(a.date, b.date)? > 1 {
                continue;
            }
            // Список упорядочен по дате и времени записи: b — второй.
            let (lo, hi) = if a.id < b.id {
                (&a.id, &b.id)
            } else {
                (&b.id, &a.id)
            };
            let key = format!("dup:{lo}:{hi}");
            if hidden.contains(&key) {
                continue;
            }
            let who = if same_payee { a.payee } else { a.note };
            let when = if a.date == b.date {
                dd_mm(a.date)
            } else {
                format!("{} и {}", dd_mm(a.date), dd_mm(b.date))
            };
            let receipt = match (a.parts, b.parts) {
                (0, 0) => String::new(),
                (n, 0) => format!(" (первый — чек из {})", parts_of(n)),
                (0, n) => format!(" (второй — чек из {})", parts_of(n)),
                _ => " (оба — разбитые чеки)".to_string(),
            };
            out.push(Check {
                key,
                kind: "duplicate".into(),
                title: format!("Похоже на дубль: {who}"),
                detail: format!(
                    "2 раза по {}: {when}{receipt}",
                    fmt(a.amount, a.minor, a.symbol)
                ),
                // Дата — та же операция, что открывает «Открыть».
                date: a.date.to_string(),
                transaction_id: a.open_id.to_string(),
                second_id: Some(b.id.clone()),
            });
            if out.len() == limit {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

fn median(mut v: Vec<i64>) -> i64 {
    v.sort_unstable();
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        ((i128::from(v[n / 2 - 1]) + i128::from(v[n / 2])) / 2) as i64
    }
}

/// Крупнее обычного: больше трёх медиан трат категории за полгода до траты
/// и больше 3 000 единиц основной валюты.
fn large(conn: &Connection, list: &[Spend], since: &str) -> Result<Vec<Check>> {
    let base = currencies::base_currency(conn)?;
    let base_cur = currencies::get(conn, &base)?;
    let min = LARGE_MIN_UNITS * 10i64.pow(base_cur.minor_units);
    // У большинства недель нет даже кандидата. Не загружаем за полгода
    // большие строки чеков, комментарии и связи импорта для расчёта медианы.
    let mut rates = currencies::PeriodRates::new(&base);
    let mut candidates = Vec::new();
    for s in list.iter().filter(|s| s.date.as_str() >= since) {
        if let Some(value) = rates.convert(conn, s.amount, &s.currency, &s.date)? {
            if value > min {
                candidates.push((s, value));
            }
        }
    }
    let Some((last, _)) = candidates.last() else {
        return Ok(Vec::new());
    };
    let from = (time::parse_date(since)? - Duration::days(LARGE_HISTORY_DAYS)).to_string();
    let mut history = conn.prepare_cached(
        "SELECT t.date,t.created_at,t.amount,a.currency_code FROM transactions t
         JOIN accounts a ON a.id=t.account_id
         WHERE t.category_id=?1 AND t.date BETWEEN ?2 AND ?3
         AND t.status='cleared' AND t.type='expense' AND t.debt_id IS NULL
         AND t.unpaired_own_transfer=0
         AND t.id NOT IN (SELECT id FROM analytics_excluded_transactions WHERE id IS NOT NULL)
         ORDER BY t.date,t.created_at",
    )?;
    let mut categories = HashMap::new();
    for (s, _) in &candidates {
        if categories.contains_key(&s.category_id) {
            continue;
        }
        let mut rows = history.query(params![s.category_id, from, last.date])?;
        let mut values = Vec::new();
        while let Some(row) = rows.next()? {
            let date: String = row.get(0)?;
            let currency: String = row.get(3)?;
            if let Some(value) = rates.convert(conn, row.get(2)?, &currency, &date)? {
                values.push((date, row.get::<_, String>(1)?, value));
            }
        }
        categories.insert(&s.category_id, values);
    }
    let mut out = Vec::new();
    let mut medians = HashMap::new();
    for (s, v) in candidates {
        let from = (time::parse_date(&s.date)? - Duration::days(LARGE_HISTORY_DAYS)).to_string();
        let values = &categories[&s.category_id];
        let start = values.partition_point(|(date, _, _)| date < &from);
        let end = values.partition_point(|(date, at, _)| (date, at) < (&s.date, &s.created_at));
        if end - start < LARGE_MIN_SAMPLES {
            continue;
        }
        let m = *medians
            .entry((&s.category_id, start, end))
            .or_insert_with(|| {
                median(
                    values[start..end]
                        .iter()
                        .map(|(_, _, value)| *value)
                        .collect(),
                )
            });
        if m <= 0 || i128::from(v) <= i128::from(LARGE_MEDIANS) * i128::from(m) {
            continue;
        }
        let what = if s.payee.is_empty() {
            s.category_name.clone()
        } else {
            format!("{} ({})", s.payee, s.category_name)
        };
        out.push(Check {
            key: format!("big:{}", s.id),
            kind: "large".into(),
            title: format!("Крупнее обычного: {what}"),
            detail: format!(
                "{} {}, обычно около {}",
                dd_mm(&s.date),
                fmt(v, base_cur.minor_units, &base_cur.symbol),
                fmt(m, base_cur.minor_units, &base_cur.symbol)
            ),
            date: s.date.clone(),
            transaction_id: s.id.clone(),
            second_id: None,
        });
    }
    Ok(out)
}

/// Строки карточки «Проверьте» на `today`, новые сверху, без отмеченных
/// «Всё в порядке». Пусто — карточка показывает «Всё спокойно».
pub fn list(conn: &Connection, today: &str) -> Result<Vec<Check>> {
    // Г12: за сколько дней смотреть — настройка «checks_days» (7–180), по умолчанию 30.
    let window = crate::settings::get(conn, "checks_days")?
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|d| (7..=180).contains(d))
        .unwrap_or(WINDOW_DAYS);
    collect(conn, today, Scope::Home(window))
}

const WEEK_LIMIT: usize = 40;

/// Семь дней включительно. Лишняя видимая пара позволяет отличить ровно
/// сорок проверок от неполной выдачи без подсчёта остальных совпадений.
pub(crate) fn week(conn: &Connection, to: &str) -> Result<(Vec<Check>, bool)> {
    let mut checks = collect(conn, to, Scope::Week)?;
    let more = checks.len() > WEEK_LIMIT;
    // Десятки повторов одной покупки не должны скрывать все крупные траты
    // и подорожания. Оставляем до четырёх мест для таких предупреждений.
    let reserved = checks
        .iter()
        .filter(|c| c.kind != "duplicate")
        .take(4)
        .count();
    let mut duplicates = 0;
    checks.retain(|c| {
        if c.kind != "duplicate" {
            return true;
        }
        duplicates += 1;
        duplicates <= WEEK_LIMIT - reserved
    });
    checks.truncate(WEEK_LIMIT);
    Ok((checks, more))
}

enum Scope {
    Home(i64),
    Week,
}

fn collect(conn: &Connection, today: &str, scope: Scope) -> Result<Vec<Check>> {
    let today_d = time::parse_date(today)?;
    let (window, limit) = match scope {
        Scope::Home(days) => (days, usize::MAX),
        Scope::Week => (7, WEEK_LIMIT + 1),
    };
    let since = (today_d - Duration::days(window - 1)).to_string();
    let history_from = (today_d - Duration::days(window)).to_string();
    let mut all = spends(conn, &history_from, today)?;
    let hidden = dismissed(conn)?;
    // На Главной оставляем пару на стыке окна. В обзоре обе операции
    // относятся к выбранной неделе. Для медиан нужна более ранняя история.
    let start = match scope {
        Scope::Home(_) => 0,
        Scope::Week => all.partition_point(|s| s.date < since),
    };
    let mut out = duplicates(&all[start..], &since, &hidden, limit)?;
    // Для поиска дублей важны списания со счёта целиком, для сравнения трат — учтённые строки.
    all.retain(|s| !s.excluded_from_spending);
    out.extend(large(conn, &all, &since)?);
    for p in subscriptions::price_rises(conn, today, &since, PRICE_MIN_PERCENT)? {
        let money = |v: i64| fmt(v, p.minor_units, &p.currency_symbol);
        let per = if p.period == "month" {
            format!(
                "+{} в месяц, +{} в год",
                money(p.monthly_diff),
                money(p.yearly_diff)
            )
        } else {
            format!("+{} в год", money(p.yearly_diff))
        };
        out.push(Check {
            key: format!("price:{}:{}", p.key, p.transaction_id),
            kind: "price".into(),
            title: format!("Подорожало: {}", p.payee),
            detail: format!(
                "{}: было {}, стало {} ({per})",
                p.payee,
                money(p.old_amount),
                money(p.new_amount)
            ),
            date: p.date,
            transaction_id: p.transaction_id,
            second_id: None,
        });
    }
    out.retain(|c| !hidden.contains(&c.key));
    out.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.key.cmp(&b.key)));
    Ok(out)
}

/// «Удалить второй» у дубля: обычное удаление операции (в оболочке — шагом
/// журнала отмены, Ctrl+Z возвращает её).
pub fn delete_second(conn: &Connection, second_id: &str) -> Result<()> {
    // Разбитый чек приходит как `split:<id>`: строка показывала сумму всего чека.
    if let Some(split) = second_id.strip_prefix(SPLIT_PREFIX) {
        return crate::receipts::delete(conn, split);
    }
    // Защита и от устаревшей карточки: по id одной части «Удалить второй» не
    // удаляет чек целиком, показывая пользователю только сумму этой части.
    if transactions::get(conn, second_id)?.split_id.is_some() {
        return crate::error::invalid(
            "это часть разбитого чека: удалите чек целиком в «Операциях»",
        );
    }
    transactions::delete(conn, second_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, tests::input};
    use crate::storage::Storage;
    use crate::transactions::TxnInput;
    use crate::undo::Journal;

    #[test]
    fn median_does_not_overflow_before_division() {
        assert_eq!(median(vec![i64::MAX, i64::MAX - 2]), i64::MAX - 1);
        assert_eq!(median(vec![1, 5, 2, 4]), 3);
    }

    fn cat(c: &Connection, name: &str) -> String {
        c.query_row(
            "SELECT id FROM categories WHERE name = ?1 AND kind = 'expense'",
            [name],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn spend(c: &Connection, acc: &str, cat: &str, date: &str, amount: i64, payee: &str) -> String {
        transactions::create(
            c,
            &TxnInput {
                kind: "expense".into(),
                date: date.into(),
                account_id: acc.into(),
                amount,
                category_id: Some(cat.into()),
                to_account_id: None,
                to_amount: None,
                payee: Some(payee.into()).filter(|p: &String| !p.is_empty()),
                note: None,
            },
        )
        .unwrap()
    }

    const TODAY: &str = "2026-10-20";

    #[test]
    fn week_caps_visible_pairs_and_keeps_other_alerts() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let food = cat(c, "Магазины");
        for day in ["2026-08-01", "2026-08-10", "2026-08-20"] {
            spend(c, &card, &food, day, 10_000, "Магазин");
        }
        // Первая операция до начала недели. На Главной пару по-прежнему видно.
        spend(c, &card, &food, "2026-10-13", 3_000, "Киоск");
        spend(c, &card, &food, "2026-10-14", 3_000, "Киоск");
        assert_eq!(list(c, TODAY).unwrap().len(), 1);
        assert!(week(c, TODAY).unwrap().0.is_empty());

        // Десять платежей дают 45 разных пар. Отклонённые не расходуют лимит.
        let ids: Vec<_> = (0..10)
            .map(|_| spend(c, &card, &food, TODAY, 10_000, "Кафе"))
            .collect();
        let (pairs, more) = week(c, TODAY).unwrap();
        assert!(more);
        assert_eq!(pairs.len(), 40);
        assert_eq!(
            pairs.iter().map(|p| &p.key).collect::<HashSet<_>>().len(),
            40
        );
        for p in &pairs {
            let second = p.second_id.as_ref().unwrap();
            assert_ne!(p.transaction_id, *second);
            assert!(ids.contains(&p.transaction_id) && ids.contains(second));
        }
        for p in &pairs[..5] {
            dismiss(c, &p.key).unwrap();
        }
        let (exact, more) = week(c, TODAY).unwrap();
        assert_eq!(exact.len(), 40);
        assert!(!more);
        assert!(exact
            .iter()
            .all(|p| !pairs[..5].iter().any(|d| d.key == p.key)));

        let big = spend(c, &card, &food, "2026-10-14", 500_000, "Техника");
        let (mixed, more) = week(c, TODAY).unwrap();
        assert!(more);
        assert_eq!(mixed.len(), 40);
        assert_eq!(mixed[0].date, TODAY);
        assert_eq!(mixed.last().unwrap().transaction_id, big);
    }

    /// Перебор пар останавливается на следующем дне: пара на стыке окна
    /// находится, пара через день — нет, даже с другими тратами между ними.
    #[test]
    fn duplicate_scan_stops_after_next_day() {
        let db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 1_000_000)).unwrap();
        let food = cat(db.conn(), "Магазины");
        let c = db.conn();
        // Окно — 30 дней до 20.10: с 21.09. Первая трата за день до окна.
        spend(c, &card, &food, "2026-09-20", 70_000, "Лента");
        spend(c, &card, &food, "2026-09-21", 70_000, "Лента");
        spend(c, &card, &food, "2026-10-01", 30_000, "Ашан");
        spend(c, &card, &food, "2026-10-02", 1_000, "Кофе");
        spend(c, &card, &food, "2026-10-03", 30_000, "Ашан");
        // Совсем старая пара — вне окна.
        spend(c, &card, &food, "2026-08-01", 5_000, "Аптека");
        spend(c, &card, &food, "2026-08-01", 5_000, "Аптека");
        let checks = list(c, TODAY).unwrap();
        let titles: Vec<_> = checks.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Похоже на дубль: Лента"], "{checks:?}");
        assert_eq!(checks[0].date, "2026-09-20");
    }

    #[test]
    fn receipt_parts_are_not_deletable_duplicate_candidates() {
        use crate::receipts::{self, PartInput, ReceiptInput};

        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 1_000_000)).unwrap();
        let food = cat(db.conn(), "Магазины");
        let drug = cat(db.conn(), "Лекарства");
        let c = db.conn_mut();
        let first = spend(c, &card, &food, "2026-10-19", 100_000, "Ашан");
        let receipt = || ReceiptInput {
            date: TODAY.into(),
            account_id: card.clone(),
            payee: Some("Ашан".into()),
            note: None,
            total: 150_000,
            parts: vec![
                PartInput {
                    category_id: food.clone(),
                    amount: 100_000,
                    note: None,
                },
                PartInput {
                    category_id: drug.clone(),
                    amount: 50_000,
                    note: None,
                },
            ],
            tags: vec![],
            event_id: None,
        };
        let split = receipts::create(c, &receipt()).unwrap();
        let other_split = receipts::create(c, &receipt()).unwrap();
        // Части по отдельности не сравниваются: строка одна — на чеки целиком.
        let checks = list(c, TODAY).unwrap();
        assert_eq!(checks.len(), 1, "{checks:?}");
        assert_eq!(
            checks[0].second_id.as_deref(),
            Some(format!("split:{other_split}").as_str())
        );
        let (weekly, more) = week(c, TODAY).unwrap();
        assert!(!more);
        assert_eq!(weekly.len(), 1);
        assert_eq!(weekly[0].transaction_id, checks[0].transaction_id);
        assert_eq!(weekly[0].second_id, checks[0].second_id);

        // Даже прямой вызов из устаревшей карточки не удаляет весь чек за
        // 1 500 ₽ под видом одного дубля на 1 000 ₽.
        let part = receipts::get(c, &split).unwrap().parts[0].id.clone();
        let balance = accounts::balance(c, &card, None).unwrap();
        assert!(delete_second(c, &part).is_err());
        assert_eq!(receipts::get(c, &split).unwrap().total, 150_000);
        assert_eq!(receipts::get(c, &other_split).unwrap().total, 150_000);
        assert_eq!(accounts::balance(c, &card, None).unwrap(), balance);

        // Настоящие дубли одиночных операций по-прежнему обнаруживаются.
        let second = spend(c, &card, &food, TODAY, 100_000, "Ашан");
        let checks = list(c, TODAY).unwrap();
        let single: Vec<_> = checks
            .iter()
            .filter(|ch| ch.transaction_id == first)
            .collect();
        assert_eq!(checks.len(), 2, "{checks:?}");
        assert_eq!(single.len(), 1, "{checks:?}");
        assert_eq!(single[0].kind, "duplicate");
        assert_eq!(single[0].second_id.as_deref(), Some(second.as_str()));
    }

    #[test]
    fn whole_split_receipts_are_duplicates_and_deleted_whole_with_undo() {
        use crate::receipts::{self, PartInput, ReceiptInput};

        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 1_000_000)).unwrap();
        let cash = accounts::create(db.conn(), &input("Наличные", "cash", "RUB", 0)).unwrap();
        let food = cat(db.conn(), "Магазины");
        let drug = cat(db.conn(), "Лекарства");
        let receipt = |date: &str, account: &str, food_amount: i64| ReceiptInput {
            date: date.into(),
            account_id: account.into(),
            payee: Some("Перекрёсток".into()),
            note: None,
            total: food_amount + 50_000,
            parts: vec![
                PartInput {
                    category_id: food.clone(),
                    amount: food_amount,
                    note: None,
                },
                PartInput {
                    category_id: drug.clone(),
                    amount: 50_000,
                    note: None,
                },
            ],
            tags: vec![],
            event_id: None,
        };
        let c = db.conn_mut();
        let first = receipts::create(c, &receipt("2026-10-14", &card, 70_000)).unwrap();
        // Тот же чек, внесённый повторно на следующий день, но разбитый иначе:
        // сумма чека та же — это дубль.
        let mut again = receipt("2026-10-15", &card, 70_000);
        again.parts[0].amount = 60_000;
        again.parts[1].amount = 60_000;
        let second = receipts::create(c, &again).unwrap();
        // Не дубли: другой счёт, другая сумма чека, через день.
        receipts::create(c, &receipt("2026-10-15", &cash, 70_000)).unwrap();
        receipts::create(c, &receipt("2026-10-15", &card, 70_001)).unwrap();
        receipts::create(c, &receipt("2026-10-17", &card, 70_000)).unwrap();

        let checks = list(c, TODAY).unwrap();
        assert_eq!(checks.len(), 1, "{checks:?}");
        let d = &checks[0];
        assert_eq!(d.title, "Похоже на дубль: Перекрёсток");
        assert_eq!(
            d.detail,
            "2 раза по 1\u{a0}200 ₽: 14.10 и 15.10 (оба — разбитые чеки)"
        );
        // «Открыть» ведёт на часть первого чека и находит её за дату строки.
        let first_parts: Vec<String> = receipts::get(c, &first)
            .unwrap()
            .parts
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert!(first_parts.contains(&d.transaction_id), "{d:?}");
        assert_eq!(d.date, "2026-10-14");
        assert_eq!(
            d.second_id.as_deref(),
            Some(format!("split:{second}").as_str())
        );

        // «Удалить второй» удаляет второй чек целиком, первый не трогает;
        // одна отмена возвращает все его части.
        let balance = accounts::balance(c, &card, None).unwrap();
        let mut journal = Journal::default();
        journal
            .record(c, "Удалить второй", |c| {
                delete_second(c, d.second_id.as_deref().unwrap())
            })
            .unwrap();
        assert!(receipts::get(c, &second).is_err());
        assert_eq!(receipts::get(c, &first).unwrap().total, 120_000);
        assert_eq!(
            accounts::balance(c, &card, None).unwrap(),
            balance + 120_000
        );
        assert!(list(c, TODAY).unwrap().is_empty());
        journal.undo(c).unwrap();
        assert_eq!(receipts::get(c, &second).unwrap().parts.len(), 2);
        assert_eq!(accounts::balance(c, &card, None).unwrap(), balance);
        assert_eq!(list(c, TODAY).unwrap().len(), 1);
    }

    #[test]
    fn single_operation_duplicating_a_split_receipt() {
        use crate::receipts::{self, PartInput, ReceiptInput};

        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 0)).unwrap();
        let food = cat(db.conn(), "Магазины");
        let drug = cat(db.conn(), "Лекарства");
        let c = db.conn_mut();
        // Чек разбит вручную, затем та же покупка пришла одной операцией.
        let split = receipts::create(
            c,
            &ReceiptInput {
                date: "2026-10-14".into(),
                account_id: card.clone(),
                payee: Some("Лента".into()),
                note: None,
                total: 90_000,
                parts: [(&food, 40_000), (&drug, 30_000), (&food, 20_000)]
                    .into_iter()
                    .map(|(cat, amount)| PartInput {
                        category_id: cat.clone(),
                        amount,
                        note: None,
                    })
                    .collect(),
                tags: vec![],
                event_id: None,
            },
        )
        .unwrap();
        let single = spend(c, &card, &food, "2026-10-14", 90_000, "ЛЕНТА");
        let checks = list(c, TODAY).unwrap();
        assert_eq!(checks.len(), 1, "{checks:?}");
        assert_eq!(
            checks[0].detail,
            "2 раза по 900 ₽: 14.10 (первый — чек из 3 частей)"
        );
        assert_eq!(checks[0].second_id.as_deref(), Some(single.as_str()));
        delete_second(c, &single).unwrap();
        assert_eq!(receipts::get(c, &split).unwrap().total, 90_000);
        assert!(list(c, TODAY).unwrap().is_empty());
    }

    #[test]
    fn duplicate_found_dismissed_and_second_deleted_with_undo() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let c = db.conn();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let cash = accounts::create(c, &input("Наличные", "cash", "RUB", 0)).unwrap();
        let food = cat(c, "Магазины");
        assert!(list(c, TODAY).unwrap().is_empty(), "Всё спокойно");
        let first = spend(c, &card, &food, "2026-10-14", 125_000, "Пятёрочка");
        let second = spend(c, &card, &food, "2026-10-15", 125_000, "ПЯТЁРОЧКА");
        // Не дубли: другой счёт, другой день через один, другая сумма, давно.
        spend(c, &cash, &food, "2026-10-15", 125_000, "Пятёрочка");
        spend(c, &card, &food, "2026-10-17", 125_000, "Пятёрочка");
        spend(c, &card, &food, "2026-10-14", 125_001, "Пятёрочка");
        spend(c, &card, &food, "2026-08-01", 50_000, "Магнит");
        spend(c, &card, &food, "2026-08-02", 50_000, "Магнит");

        let checks = list(c, TODAY).unwrap();
        assert_eq!(checks.len(), 1, "{checks:?}");
        let d = &checks[0];
        assert_eq!(d.kind, "duplicate");
        assert_eq!(d.title, "Похоже на дубль: Пятёрочка");
        assert_eq!(d.detail, "2 раза по 1\u{a0}250 ₽: 14.10 и 15.10");
        assert_eq!(
            (d.transaction_id.as_str(), d.second_id.as_deref()),
            (first.as_str(), Some(second.as_str()))
        );
        // «Открыть» ищет операцию за дату строки: дата — у той же операции.
        assert_eq!(d.date, "2026-10-14");
        let opened: String = c
            .query_row(
                "SELECT date FROM transactions WHERE id = ?1",
                [&d.transaction_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(opened, d.date);

        // «Удалить второй» отменяется одним Ctrl+Z.
        let mut journal = Journal::default();
        journal
            .record(db.conn_mut(), "Удалить второй", |c| {
                delete_second(c, &second)
            })
            .unwrap();
        assert!(list(db.conn(), TODAY).unwrap().is_empty());
        journal.undo(db.conn()).unwrap();
        let checks = list(db.conn(), TODAY).unwrap();
        assert_eq!(checks.len(), 1);

        dismiss(db.conn(), &checks[0].key).unwrap();
        assert!(
            list(db.conn(), TODAY).unwrap().is_empty(),
            "больше не появляется"
        );
    }

    #[test]
    fn larger_than_usual_needs_three_medians_and_3000() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let tech = cat(c, "Прочие расходы");
        let cafe = cat(c, "Общепит");
        for (d, a) in [
            ("2026-06-10", 150_000),
            ("2026-07-10", 200_000),
            ("2026-08-10", 250_000),
        ] {
            spend(c, &card, &tech, d, a, "");
            spend(c, &card, &cafe, d, 50_000, "");
        }
        let big = spend(c, &card, &tech, "2026-10-12", 900_000, "DNS");
        spend(c, &card, &tech, "2026-10-13", 500_000, "Ozon");
        // Кафе: 2 000 ₽ — в 4 раза больше обычного, но меньше 3 000 ₽.
        spend(c, &card, &cafe, "2026-10-14", 200_000, "");
        let checks = list(c, TODAY).unwrap();
        assert_eq!(checks.len(), 1, "{checks:?}");
        assert_eq!(checks[0].key, format!("big:{big}"));
        assert_eq!(checks[0].title, "Крупнее обычного: DNS (Прочие расходы)");
        assert_eq!(
            checks[0].detail,
            "12.10 9\u{a0}000 ₽, обычно около 2\u{a0}000 ₽"
        );
    }

    #[test]
    fn subscription_price_rise() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let subs = cat(c, "Подписки");
        for d in ["2026-06-05", "2026-07-05", "2026-08-05", "2026-09-05"] {
            spend(c, &card, &subs, d, 39_900, "Яндекс Плюс");
        }
        let new = spend(c, &card, &subs, "2026-10-05", 44_900, "Яндекс Плюс");
        // Мелкое изменение (+2 %) — не подорожание.
        for d in ["2026-06-07", "2026-07-07", "2026-08-07", "2026-09-07"] {
            spend(c, &card, &subs, d, 100_000, "Связь");
        }
        spend(c, &card, &subs, "2026-10-07", 102_000, "Связь");
        let checks = list(c, TODAY).unwrap();
        assert_eq!(checks.len(), 1, "{checks:?}");
        let p = &checks[0];
        assert_eq!(
            (p.kind.as_str(), p.transaction_id.as_str()),
            ("price", new.as_str())
        );
        assert_eq!(
            p.detail,
            "Яндекс Плюс: было 399 ₽, стало 449 ₽ (+50 ₽ в месяц, +600 ₽ в год)"
        );
        // Магазин с плавающими суммами — не подписка с подорожанием.
        for (d, a) in [
            ("2026-06-09", 200_000),
            ("2026-07-09", 220_000),
            ("2026-08-09", 190_000),
            ("2026-09-09", 210_000),
        ] {
            spend(c, &card, &subs, d, a, "Лента");
        }
        spend(c, &card, &subs, "2026-10-09", 250_000, "Лента");
        let checks = list(c, TODAY).unwrap();
        assert_eq!(
            checks
                .iter()
                .filter(|x| x.kind == "price")
                .map(|x| x.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Подорожало: Яндекс Плюс"],
            "{checks:?}"
        );
        // Через 30 дней строка уходит сама.
        assert!(list(c, "2026-11-10")
            .unwrap()
            .iter()
            .all(|x| x.kind != "price"));
    }
}
