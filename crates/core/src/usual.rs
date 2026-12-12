//! Сравнение с обычным (А2): траты по категориям с начала месяца против
//! среднего за тот же отрезок дней трёх прошлых месяцев. Месяцы до начала
//! учёта в среднее не входят; без истории сравнения нет. Суммы в основной
//! валюте; поездки и события вне бюджета не считаются, трата на N месяцев
//! делится по месяцам — как в Бюджете.

use std::collections::HashMap;

use chrono::Duration;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::{budgets, categories, currencies, reports, time, Result};

/// Разница, начиная с которой категория «необычна»: процент и сумма в основной валюте.
pub const MIN_PERCENT: i64 = 25;
pub const MIN_DIFF_UNITS: i64 = 1_000;
/// Сколько прошлых месяцев брать.
pub const HISTORY: i32 = 3;
/// Сколько категорий показывать на Главной.
pub const HOME_LIMIT: usize = 3;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsualRow {
    pub category_id: String,
    pub parent_id: Option<String>,
    pub name: String,
    /// Траты с начала месяца (для верхней категории — вместе с подкатегориями).
    pub current: i64,
    /// Обычно за тот же отрезок дней.
    pub usual: i64,
    /// current − usual.
    pub diff: i64,
    /// На сколько процентов больше (меньше) обычного; `None`, если обычно 0.
    pub percent: Option<i64>,
    /// Разница не меньше 25 % и не меньше 1 000 единиц основной валюты.
    pub notable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsualReport {
    pub month: String,
    pub base_currency: String,
    pub base_symbol: String,
    /// Отрезок текущего месяца.
    pub from: String,
    pub to: String,
    /// Сколько прошлых месяцев вошло в «обычно» (0 — истории нет).
    pub months_counted: i64,
    /// Все категории расходов с тратами сейчас или раньше, по убыванию |diff|.
    pub items: Vec<UsualRow>,
    /// Карточка Главной «Необычно в этом месяце»: до трёх верхних категорий.
    pub home: Vec<UsualRow>,
    pub missing_rates: Vec<String>,
}

/// Один проход по представлению с возвратами и долями вместо отдельного
/// прохода для каждого месяца. Отрезки идут от текущего к самому раннему.
fn sums(
    conn: &Connection,
    periods: &[(String, String)],
    base: &str,
    missing: &mut Vec<String>,
) -> Result<Vec<HashMap<String, i64>>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT t.category_id, t.date, t.amount, a.currency_code FROM txn_by_month t
         JOIN accounts a ON a.id = t.account_id
         WHERE t.status = 'cleared' AND t.type = 'expense' AND {} IS NULL
           AND t.date BETWEEN ?1 AND ?2",
        crate::events::MONTH_EVENT
    ))?;
    let mut rows = stmt.query(params![periods[periods.len() - 1].0, periods[0].1])?;
    let mut out = vec![HashMap::new(); periods.len()];
    let mut missing_by_period = vec![Vec::new(); periods.len()];
    while let Some(row) = rows.next()? {
        let date: String = row.get(1)?;
        // После сегодняшнего дня месяца до начала следующего есть пропуск.
        let Some(i) = periods
            .iter()
            .position(|(from, to)| from <= &date && &date <= to)
        else {
            continue;
        };
        let cur: String = row.get(3)?;
        match currencies::convert(conn, row.get(2)?, &cur, base, &date)? {
            Some(v) => *out[i].entry(row.get(0)?).or_default() += v,
            None if !missing_by_period[i].contains(&cur) => missing_by_period[i].push(cur),
            None => {}
        }
    }
    // Сохраняем порядок предупреждений, начиная с текущего месяца.
    for code in missing_by_period.into_iter().flatten() {
        if !missing.contains(&code) {
            missing.push(code);
        }
    }
    Ok(out)
}

/// Сравнить месяц `month` с обычным. Если `today` внутри месяца, сравнивается
/// отрезок с начала месяца по `today`, иначе — месяц целиком.
pub fn compare(conn: &Connection, month: &str, today: &str) -> Result<UsualReport> {
    time::check_date(today)?;
    // Г12: порог «Необычно» — настройка «unusual_percent» (5–300 %), по умолчанию 25 %.
    let min_percent = crate::settings::get(conn, "unusual_percent")?
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|p| (5..=300).contains(p))
        .unwrap_or(MIN_PERCENT);
    let sd = budgets::start_day(conn)?;
    let p = budgets::period(month, sd)?;
    let base = currencies::base_currency(conn)?;
    let cur = currencies::get(conn, &base)?;
    let to = if p.start.as_str() <= today && today <= p.end.as_str() {
        today.to_string()
    } else {
        p.end.clone()
    };
    let offset = (time::parse_date(&to)? - time::parse_date(&p.start)?).num_days();
    let mut periods = vec![(p.start.clone(), to.clone())];
    let first: Option<String> = conn.query_row(
        "SELECT min(date) FROM transactions WHERE type IN ('expense', 'income') AND status = 'cleared'",
        [],
        |r| r.get(0),
    )?;
    for k in 1..=HISTORY {
        let mp = budgets::period(&budgets::shift_month(month, -k)?, sd)?;
        if first.as_deref().is_none_or(|f| mp.end.as_str() < f) {
            continue;
        }
        let end = (time::parse_date(&mp.start)? + Duration::days(offset))
            .to_string()
            .min(mp.end.clone());
        periods.push((mp.start, end));
    }
    let mut missing = Vec::new();
    let totals = sums(conn, &periods, &base, &mut missing)?;
    let now = &totals[0];
    let counted = (totals.len() - 1) as i64;
    let mut past: HashMap<String, i64> = HashMap::new();
    for period in &totals[1..] {
        for (cat, v) in period {
            *past.entry(cat.clone()).or_default() += v;
        }
    }

    let mut items = Vec::new();
    if counted > 0 {
        let cats = categories::list(conn, true)?;
        let min_diff = MIN_DIFF_UNITS * 10i64.pow(cur.minor_units);
        let total_of = |m: &HashMap<String, i64>, id: &str| -> i64 {
            cats.iter()
                .filter(|c| c.id == id || c.parent_id.as_deref() == Some(id))
                .filter_map(|c| m.get(&c.id))
                .sum()
        };
        for c in cats.iter().filter(|c| c.kind == "expense") {
            let current = total_of(now, &c.id);
            let usual = total_of(&past, &c.id) / counted;
            if current == 0 && usual == 0 {
                continue;
            }
            let diff = current - usual;
            let percent = (usual > 0).then(|| reports::percent(diff, usual));
            items.push(UsualRow {
                category_id: c.id.clone(),
                parent_id: c.parent_id.clone(),
                name: c.name.clone(),
                current,
                usual,
                diff,
                notable: percent.is_some_and(|p| p.abs() >= min_percent) && diff.abs() >= min_diff,
                percent,
            });
        }
        items.sort_by(|a, b| {
            b.diff
                .abs()
                .cmp(&a.diff.abs())
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    let home = items
        .iter()
        .filter(|r| r.notable && r.parent_id.is_none())
        .take(HOME_LIMIT)
        .cloned()
        .collect();
    Ok(UsualReport {
        month: month.to_string(),
        base_currency: base,
        base_symbol: cur.symbol,
        from: p.start,
        to,
        months_counted: counted,
        items,
        home,
        missing_rates: missing,
    })
}

/// Текст строки карточки: «Кафе: 8 400 ₽, на 34 % больше обычного».
pub fn text(r: &UsualRow, symbol: &str, minor_units: u32) -> String {
    let amount = crate::money::format_amount(r.current, minor_units, true);
    match r.percent {
        Some(p) if p >= 0 => format!("{}: {amount} {symbol}, на {p} % больше обычного", r.name),
        Some(p) => format!("{}: {amount} {symbol}, на {} % меньше обычного", r.name, -p),
        None => format!("{}: {amount} {symbol}", r.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, tests::input};
    use crate::storage::Storage;
    use crate::transactions::{self, TxnInput};

    fn cat(c: &Connection, name: &str) -> String {
        c.query_row(
            "SELECT id FROM categories WHERE name = ?1 AND kind = 'expense'",
            [name],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn spend(c: &Connection, card: &str, cat: &str, date: &str, amount: i64) -> String {
        transactions::create(
            c,
            &TxnInput {
                kind: "expense".into(),
                date: date.into(),
                account_id: card.into(),
                amount,
                category_id: Some(cat.into()),
                to_account_id: None,
                to_amount: None,
                payee: None,
                note: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn shifted_periods_keep_refunds_shares_and_rates_on_their_own_dates() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        crate::settings::set(c, "month_start_day", "25").unwrap();
        let rub = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let usd = accounts::create(c, &input("Доллары", "cash", "USD", 0)).unwrap();
        let cafe = cat(c, "Общепит");
        let spread = spend(c, &rub, &cafe, "2026-07-26", 301);
        transactions::set_spread(c, &spread, Some(3)).unwrap();
        let of = spend(c, &rub, &cafe, "2026-09-26", 599);
        crate::refunds::create(
            c,
            &crate::refunds::RefundInput {
                of,
                date: "2026-11-01".into(),
                amount: 300,
                account_id: None,
                in_purchase_month: true,
                note: None,
            },
        )
        .unwrap();
        spend(c, &usd, &cafe, "2026-09-25", 100); // Без курса.
        spend(c, &rub, &cafe, "2026-10-12", 999); // Вне сравниваемого отрезка.
        currencies::set_rate(c, "2026-10-25", "USD", "RUB", "90").unwrap();
        currencies::set_rate(c, "2026-11-02", "USD", "RUB", "91").unwrap();
        spend(c, &usd, &cafe, "2026-10-25", 120);
        spend(c, &usd, &cafe, "2026-11-02", 100);
        let report = compare(c, "2026-11", "2026-11-03").unwrap();
        let row = report.items.iter().find(|r| r.category_id == cafe).unwrap();
        assert_eq!(report.months_counted, 3);
        assert_eq!(row.current, 120 * 90 + 100 * 91);
        assert_eq!(row.usual, (301 + 599 - 300) / 3);
        assert_eq!(report.missing_rates, ["USD"]);
    }

    #[test]
    fn compares_same_days_of_three_previous_months() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let (cafe, lunch, taxi, food) = (
            cat(c, "Общепит"),
            cat(c, "Обеды"),
            cat(c, "Такси"),
            cat(c, "Магазины"),
        );
        assert!(compare(c, "2026-10", "2026-10-15")
            .unwrap()
            .items
            .is_empty());

        // Июль–сентябрь: кафе по 6 000 до 15-го (и 9 000 после — не в счёт).
        for m in ["07", "08", "09"] {
            spend(c, &card, &cafe, &format!("2026-{m}-05"), 400_000);
            spend(c, &card, &lunch, &format!("2026-{m}-10"), 200_000);
            spend(c, &card, &cafe, &format!("2026-{m}-25"), 900_000);
            spend(c, &card, &taxi, &format!("2026-{m}-07"), 100_000);
            spend(c, &card, &food, &format!("2026-{m}-03"), 2_000_000);
        }
        // Октябрь до 15-го: кафе 8 400 (+40 %), такси 1 500 (+50 %, но разница 500 ₽),
        // продукты 1 200 (−40 %).
        spend(c, &card, &cafe, "2026-10-02", 840_000);
        spend(c, &card, &taxi, "2026-10-03", 150_000);
        spend(c, &card, &food, "2026-10-04", 1_200_000);

        let r = compare(c, "2026-10", "2026-10-15").unwrap();
        assert_eq!(r.months_counted, 3);
        let row = |id: &str| r.items.iter().find(|x| x.category_id == id).unwrap();
        let cafe_row = row(&cafe);
        assert_eq!((cafe_row.current, cafe_row.usual), (840_000, 600_000));
        assert_eq!(cafe_row.percent, Some(40));
        assert!(cafe_row.notable);
        assert!(!row(&taxi).notable, "разница меньше 1 000 ₽");
        let food_row = row(&food);
        assert_eq!((food_row.percent, food_row.notable), (Some(-40), true));
        // Г12: порог 50 % — плюс 40 % уже не «необычно».
        crate::settings::set(c, "unusual_percent", "50").unwrap();
        let strict = compare(c, "2026-10", "2026-10-15").unwrap();
        assert!(
            !strict
                .items
                .iter()
                .find(|x| x.category_id == cafe)
                .unwrap()
                .notable
        );
        crate::settings::set(c, "unusual_percent", "25").unwrap();
        assert!(crate::settings::set(c, "unusual_percent", "1").is_err());
        let home: Vec<&str> = r.home.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(home, ["Питание", "Общепит"]);
        assert_eq!(
            text(cafe_row, "₽", 2),
            "Общепит: 8\u{a0}400 ₽, на 40 % больше обычного"
        );
        assert_eq!(
            text(food_row, "₽", 2),
            "Магазины: 12\u{a0}000 ₽, на 40 % меньше обычного"
        );
    }

    #[test]
    fn shorter_history_uses_what_there_is() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let cafe = cat(c, "Общепит");
        spend(c, &card, &cafe, "2026-09-03", 500_000);
        spend(c, &card, &cafe, "2026-10-03", 1_000_000);
        let r = compare(c, "2026-10", "2026-10-10").unwrap();
        assert_eq!(r.months_counted, 1, "июль и август — до начала учёта");
        assert_eq!(r.items[0].percent, Some(100));
    }
}
