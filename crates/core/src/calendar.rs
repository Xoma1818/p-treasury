//! Календарь: собственной таблицы нет, дни собираются из операций, графиков
//! долгов, срабатываний напоминаний и заметок. Суммы операций и итоги — в
//! основной валюте по курсу на дату; платежи по долгам и напоминания показываются
//! в своей валюте.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, NaiveTime};
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::error::invalid;
use crate::reminders::{self, Occurrence};
use crate::{currencies, Result};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DebtDue {
    pub debt_id: String,
    pub schedule_id: String,
    pub counterparty: String,
    /// `lent` — мне вернут, `borrowed` — плачу я.
    pub direction: String,
    pub payment: i64,
    pub currency_symbol: String,
    pub minor_units: u32,
    /// `pending`, `paid`, `partial`.
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub date: String,
    pub income: i64,
    pub expense: i64,
    pub debts: Vec<DebtDue>,
    /// Свои напоминания этого дня (о долгах календарь показывает сам платёж).
    pub reminders: Vec<Occurrence>,
    pub notes: u32,
    /// Тексты дня для клетки календаря: сначала заметки на эту дату, затем
    /// комментарии к доходам и расходам (по времени создания).
    pub memos: Vec<String>,
    /// День без трат: прошёл (или сегодня), расходов нет, а учёт уже вёлся.
    pub no_spend: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Month {
    /// `YYYY-MM`.
    pub month: String,
    pub base_currency: String,
    pub currency_symbol: String,
    pub minor_units: u32,
    pub days: Vec<Day>,
    pub income: i64,
    pub expense: i64,
    /// Ещё предстоит заплатить с сегодняшнего дня до конца месяца: платежи по
    /// взятым долгам и напоминания-расходы, которые не выполнены.
    pub planned_expense: i64,
    /// Ещё ожидается: возвраты по выданным долгам и напоминания-доходы.
    pub planned_income: i64,
    pub missing_rates: Vec<String>,
}

fn parse_month(month: &str) -> Result<(NaiveDate, NaiveDate)> {
    let Ok(first) = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d") else {
        return invalid(format!("некорректный месяц: {month}"));
    };
    let last = reminders::add_months(first, 1) - Duration::days(1);
    Ok((first, last))
}

/// Календарь месяца `YYYY-MM`. `today` отделяет прошлое (факт) от будущего (план).
pub fn month(conn: &Connection, month: &str, today: &str) -> Result<Month> {
    let (first, last) = parse_month(month)?;
    let r = range(conn, first, last, today)?;
    Ok(Month {
        month: month.to_string(),
        ..r
    })
}

/// Дни с `first` по `last` включительно (для месяца и недели).
pub fn range(conn: &Connection, first: NaiveDate, last: NaiveDate, today: &str) -> Result<Month> {
    if last < first || (last - first).num_days() > 62 {
        return invalid("календарь строится не больше чем на два месяца");
    }
    let base = currencies::base_currency(conn)?;
    let bc = currencies::get(conn, &base)?;
    let (from, to) = (first.to_string(), last.to_string());
    let mut days: BTreeMap<String, Day> = BTreeMap::new();
    let mut d = first;
    while d <= last {
        days.insert(
            d.to_string(),
            Day {
                date: d.to_string(),
                income: 0,
                expense: 0,
                debts: Vec::new(),
                reminders: Vec::new(),
                notes: 0,
                memos: Vec::new(),
                no_spend: true,
            },
        );
        d += Duration::days(1);
    }
    let mut missing: Vec<String> = Vec::new();
    let miss = |c: String, missing: &mut Vec<String>| {
        if !missing.contains(&c) {
            missing.push(c);
        }
    };

    // Операции: доходы и расходы (переводы и корректировки не считаются).
    let mut stmt = conn.prepare(
        "SELECT t.type, t.date, t.amount, a.currency_code, t.refund FROM counted_transactions t
         JOIN accounts a ON a.id = t.account_id
         WHERE t.status = 'cleared' AND t.type IN ('income', 'expense') AND t.date BETWEEN ?1 AND ?2",
    )?;
    let rows: Vec<(String, String, i64, String, bool)> = stmt
        .query_map(params![from, to], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (kind, date, amount, currency, refund) in rows {
        let Some(day) = days.get_mut(&date) else {
            continue;
        };
        // Покупка прерывает серию дней без трат, даже если деньги вернули в тот же день.
        if kind == "expense" {
            day.no_spend = false;
        }
        let Some(v) = currencies::convert(conn, amount, &currency, &base, &date)? else {
            miss(currency, &mut missing);
            continue;
        };
        // Календарь показывает движение в день возврата, включая возвраты за прошлые месяцы.
        if refund {
            day.expense -= v;
        } else if kind == "income" {
            day.income += v;
        } else {
            day.expense += v;
        }
    }

    let (mut planned_expense, mut planned_income) = (0i64, 0i64);

    // Платежи по графикам долгов.
    let mut stmt = conn.prepare(
        "SELECT s.id, s.due_date, s.payment, s.status, d.id, d.counterparty, d.direction, d.currency_code,
                c.symbol, c.minor_units
         FROM debt_schedule s JOIN debts d ON d.id = s.debt_id JOIN currencies c ON c.code = d.currency_code
         WHERE s.payment > 0 AND s.due_date BETWEEN ?1 AND ?2
         ORDER BY s.due_date, d.counterparty",
    )?;
    type DebtRow = (
        String,
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
        String,
        u32,
    );
    let rows: Vec<DebtRow> = stmt
        .query_map(params![from, to], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (sid, due, payment, status, debt_id, who, direction, currency, sym, mu) in rows {
        if status == "pending" && due.as_str() >= today {
            match currencies::convert(conn, payment, &currency, &base, today)? {
                Some(v) if direction == "borrowed" => planned_expense += v,
                Some(v) => planned_income += v,
                None => miss(currency, &mut missing),
            }
        }
        if let Some(day) = days.get_mut(&due) {
            day.debts.push(DebtDue {
                debt_id,
                schedule_id: sid,
                counterparty: who,
                direction,
                payment,
                currency_symbol: sym,
                minor_units: mu,
                status,
            });
        }
    }

    // Свои напоминания (о долгах уже показан сам платёж).
    let start = first.and_time(NaiveTime::MIN);
    let end = last.and_hms_opt(23, 59, 0).expect("время");
    for o in reminders::occurrences(conn, start, end)? {
        if o.key.source != "reminder" {
            continue;
        }
        let date = o.pay_at[..10].to_string();
        let open = matches!(o.status.as_str(), "pending" | "snoozed");
        if open && date.as_str() >= today {
            if let Some(a) = o.amount {
                match currencies::convert(conn, a, &o.amount_currency, &base, today)? {
                    Some(v) if o.txn_type.as_deref() == Some("income") => planned_income += v,
                    Some(v) => planned_expense += v,
                    None => miss(o.amount_currency.clone(), &mut missing),
                }
            }
        }
        if let Some(day) = days.get_mut(&date) {
            day.reminders.push(o);
        }
    }

    // Заметки.
    let mut stmt = conn
        .prepare("SELECT date, COUNT(*) FROM notes WHERE date BETWEEN ?1 AND ?2 GROUP BY date")?;
    let rows: Vec<(String, u32)> = stmt
        .query_map(params![from, to], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (date, n) in rows {
        if let Some(day) = days.get_mut(&date) {
            day.notes = n;
        }
    }

    // Тексты для клетки: заметки дня, затем комментарии к операциям.
    let mut stmt = conn.prepare(
        "SELECT date, body FROM (
             SELECT date, body, 0 AS kind, created_at FROM notes
             WHERE date BETWEEN ?1 AND ?2 AND trim(body) <> ''
             UNION ALL
             SELECT date, note, 1, created_at FROM transactions
             WHERE date BETWEEN ?1 AND ?2 AND type IN ('expense', 'income')
               AND note IS NOT NULL AND trim(note) <> ''
         ) ORDER BY date, kind, created_at",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map(params![from, to], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (date, text) in rows {
        if let Some(day) = days.get_mut(&date) {
            day.memos.push(text.trim().to_string());
        }
    }

    let started = crate::habits::first_day(conn)?;
    let mut days: Vec<Day> = days.into_values().collect();
    for d in &mut days {
        d.no_spend = d.no_spend
            && d.date.as_str() <= today
            && started.as_deref().is_some_and(|s| d.date.as_str() >= s);
    }
    Ok(Month {
        month: format!("{:04}-{:02}", first.year(), first.month()),
        base_currency: base,
        currency_symbol: bc.symbol,
        minor_units: bc.minor_units,
        income: days.iter().map(|d| d.income).sum(),
        expense: days.iter().map(|d| d.expense).sum(),
        days,
        planned_expense,
        planned_income,
        missing_rates: missing,
    })
}

/// Р6 «Остаток на конец дня»: общий баланс счетов (как на Главной) на конец каждого
/// прошедшего дня с `first` по `last`; будущие дни — `None`. Считается отдельно от
/// календаря, только когда слой включён.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayBalance {
    pub date: String,
    pub balance: Option<i64>,
}

pub fn balances(
    conn: &Connection,
    first: NaiveDate,
    last: NaiveDate,
    today: &str,
) -> Result<Vec<DayBalance>> {
    if last < first || (last - first).num_days() > 62 {
        return invalid("календарь строится не больше чем на два месяца");
    }
    let mut all = Vec::new();
    let mut d = first;
    while d <= last {
        all.push(d.to_string());
        d += Duration::days(1);
    }
    let past: Vec<String> = all
        .iter()
        .filter(|d| d.as_str() <= today)
        .cloned()
        .collect();
    let totals = crate::accounts::totals_on_days(conn, &past)?;
    Ok(all
        .into_iter()
        .enumerate()
        .map(|(i, date)| DayBalance {
            balance: totals.get(i).copied(),
            date,
        })
        .collect())
}

/// Р7 вид «Год»: траты по дням года в основной валюте (тепловая карта).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YearHeat {
    pub year: i32,
    pub currency_symbol: String,
    pub minor_units: u32,
    /// Все дни года по порядку: расход за день.
    pub days: Vec<HeatDay>,
    pub total: i64,
    /// Самый дорогой день — от него считаются оттенки.
    pub max: i64,
    pub missing_rates: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatDay {
    pub date: String,
    pub expense: i64,
}

pub fn year_heat(conn: &Connection, year: i32) -> Result<YearHeat> {
    let (Some(first), Some(last)) = (
        NaiveDate::from_ymd_opt(year, 1, 1),
        NaiveDate::from_ymd_opt(year, 12, 31),
    ) else {
        return invalid(format!("некорректный год: {year}"));
    };
    let base = currencies::base_currency(conn)?;
    let bc = currencies::get(conn, &base)?;
    let mut by_day: BTreeMap<String, i64> = BTreeMap::new();
    let mut d = first;
    while d <= last {
        by_day.insert(d.to_string(), 0);
        d += Duration::days(1);
    }
    let mut missing: Vec<String> = Vec::new();
    // Траты в основной валюте складываются за день в SQLite. Другие валюты
    // пересчитываются каждая отдельно, как в календаре и отчётах: сумма
    // округлённых пересчётов, иначе день «Года» и календаря расходился на копейку.
    let mut stmt = conn.prepare(
        "SELECT t.date, a.currency_code, sum(CASE WHEN t.refund = 1 THEN -t.amount ELSE t.amount END)
         FROM counted_transactions t
         JOIN accounts a ON a.id = t.account_id
         WHERE t.status = 'cleared' AND (t.type = 'expense' OR t.refund = 1) AND t.date BETWEEN ?1 AND ?2
         GROUP BY t.date, a.currency_code, CASE WHEN a.currency_code = ?3 THEN '' ELSE t.id END",
    )?;
    let rows: Vec<(String, String, i64)> = stmt
        .query_map(params![first.to_string(), last.to_string(), base], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (date, currency, amount) in rows {
        match currencies::convert(conn, amount, &currency, &base, &date)? {
            Some(v) => {
                if let Some(x) = by_day.get_mut(&date) {
                    *x += v;
                }
            }
            None if !missing.contains(&currency) => missing.push(currency),
            None => {}
        }
    }
    let days: Vec<HeatDay> = by_day
        .into_iter()
        .map(|(date, expense)| HeatDay { date, expense })
        .collect();
    Ok(YearHeat {
        year,
        currency_symbol: bc.symbol,
        minor_units: bc.minor_units,
        total: days.iter().map(|d| d.expense).sum(),
        max: days.iter().map(|d| d.expense).max().unwrap_or(0).max(0),
        days,
        missing_rates: missing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, tests::input};
    use crate::categories;
    use crate::debts::{self, DebtInput};
    use crate::notes::{self, NoteInput};
    use crate::reminders::ReminderInput;
    use crate::storage::Storage;
    use crate::transactions::{self, TxnInput};

    fn reminder(title: &str, start: &str, repeat: &str, amount: Option<i64>) -> ReminderInput {
        ReminderInput {
            title: title.into(),
            start_at: start.into(),
            repeat: repeat.into(),
            amount,
            ..Default::default()
        }
    }

    /// «Вид месяца»: в ноябре 15-го платёж по кредиту, 20-го «Подарок, 5 000 ₽»,
    /// до конца месяца запланировано ещё 26 000 ₽ платежей.
    #[test]
    fn november_view_with_loan_gift_and_planned_total() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let card =
            accounts::create(db.conn(), &input("Карта", "debit", "RUB", 10_000_000)).unwrap();
        let debt = debts::create(
            db.conn_mut(),
            &DebtInput {
                direction: "borrowed".into(),
                counterparty: "Кредит".into(),
                note: None,
                currency_code: "RUB".into(),
                principal: 2_100_000,
                issue_date: "2026-10-15".into(),
                rate_bp: 0,
                repayment_type: "annuity".into(),
                term_months: Some(12),
                first_payment_date: Some("2026-11-15".into()),
                maturity_date: None,
                account_id: Some(card.clone()),
                interest_method: None,
                rate_period: None,
                pay_every: None,
                rate_changes: vec![],
                planned_early: vec![],
            },
        )
        .unwrap();
        let c = db.conn();
        // Без процентов: 21 000 / 12 = 1 750 ₽ в месяц.
        reminders::create(
            c,
            &reminder("Подарок маме", "2026-11-20T10:00", "yearly", Some(500_000)),
        )
        .unwrap();
        let mut zhkh = reminder(
            "Коммунальные платежи",
            "2026-09-10T10:00",
            "monthly",
            Some(600_000),
        );
        zhkh.day_of_month = Some(10);
        reminders::create(c, &zhkh).unwrap();
        // Разовое напоминание 25-го: ремонт 14 250 ₽.
        reminders::create(
            c,
            &reminder("Ремонт", "2026-11-25T12:00", "once", Some(1_425_000)),
        )
        .unwrap();
        notes::create(
            c,
            &NoteInput {
                body: "Подарок: шарф".into(),
                date: Some("2026-11-20".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let cat: String = c
            .query_row(
                "SELECT id FROM categories WHERE name = 'Питание'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        transactions::create(
            c,
            &TxnInput {
                kind: "expense".into(),
                date: "2026-11-03".into(),
                account_id: card.clone(),
                amount: 123_400,
                category_id: Some(cat),
                to_account_id: None,
                to_amount: None,
                payee: None,
                note: Some("К празднику".into()),
            },
        )
        .unwrap();

        let m = month(c, "2026-11", "2026-11-12").unwrap();
        assert_eq!(m.days.len(), 30);
        let day = |n: usize| &m.days[n - 1];
        assert_eq!(day(3).expense, 123_400);
        assert_eq!(day(10).reminders[0].title, "Коммунальные платежи");
        assert_eq!(day(15).debts.len(), 1);
        assert_eq!(day(15).debts[0].counterparty, "Кредит");
        assert_eq!(day(15).debts[0].payment, 175_000);
        assert_eq!(day(20).reminders[0].title, "Подарок маме");
        assert_eq!(day(20).notes, 1);
        assert_eq!(day(20).memos, vec!["Подарок: шарф".to_string()]);
        assert_eq!(day(3).memos, vec!["К празднику".to_string()]);
        assert!(day(10).memos.is_empty());
        assert_eq!(m.expense, 123_400);
        // 12-го: ЖКХ 10-го уже прошло → не в плане; кредит 1 750 + подарок 5 000 + ремонт 14 250 = 21 000.
        assert_eq!(m.planned_expense, 175_000 + 500_000 + 1_425_000);
        // Напоминание о долге (за 3 дня) календарь не показывает отдельно.
        assert!(m
            .days
            .iter()
            .all(|d| d.reminders.iter().all(|r| r.key.source == "reminder")));

        // Платёж по кредиту отмечен → в календаре «оплачен», из плана ушёл.
        let next = debts::get(c, &debt, "2026-11-12")
            .unwrap()
            .card
            .next_payment
            .unwrap();
        debts::pay(
            db.conn_mut(),
            &debt,
            &debts::PaymentInput {
                date: "2026-11-12".into(),
                account_id: card,
                principal: next.principal_part,
                interest: next.interest_part,
                schedule_id: Some(next.id),
                recalc_mode: None,
            },
        )
        .unwrap();
        let c = db.conn();
        let m = month(c, "2026-11", "2026-11-12").unwrap();
        assert_eq!(m.days[14].debts[0].status, "paid");
        assert_eq!(m.planned_expense, 500_000 + 1_425_000);
        // Выполненное напоминание тоже уходит из плана.
        let gift = m.days[19].reminders[0].key.clone();
        reminders::complete(c, &gift, None).unwrap();
        let m = month(c, "2026-11", "2026-11-12").unwrap();
        assert_eq!(m.planned_expense, 1_425_000);
        assert_eq!(m.days[19].reminders[0].status, "done");

        debts::add_holiday(
            db.conn_mut(),
            &debt,
            &crate::loan_calc::HolidayInput {
                from_seq: 2,
                months: 1,
                kind: "interest_only".into(),
            },
        )
        .unwrap();
        let c = db.conn();
        let december = month(c, "2026-12", "2026-12-01").unwrap();
        assert!(
            december.days[14].debts.is_empty(),
            "нулевой взнос не требует оплаты"
        );
        let during_holiday = reminders::occurrences(
            c,
            NaiveDate::from_ymd_opt(2026, 12, 1)
                .unwrap()
                .and_time(NaiveTime::MIN),
            NaiveDate::from_ymd_opt(2026, 12, 31)
                .unwrap()
                .and_time(NaiveTime::MIN),
        )
        .unwrap();
        assert!(during_holiday
            .iter()
            .all(|o| o.debt_id.as_deref() != Some(debt.as_str())));
    }

    #[test]
    fn calendar_nets_refunds_on_actual_days_and_keeps_purchases_in_the_streak() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let txn = |kind: &str, date: &str, amount| {
            let category: String = c
                .query_row(
                    "SELECT id FROM categories WHERE kind = ?1 LIMIT 1",
                    [kind],
                    |r| r.get(0),
                )
                .unwrap();
            transactions::create(
                c,
                &TxnInput {
                    kind: kind.into(),
                    date: date.into(),
                    account_id: card.clone(),
                    amount,
                    category_id: Some(category),
                    to_account_id: None,
                    to_amount: None,
                    payee: None,
                    note: None,
                },
            )
            .unwrap()
        };
        let refund = |of: &str, date: &str, amount| {
            crate::refunds::create(
                c,
                &crate::refunds::RefundInput {
                    of: of.into(),
                    date: date.into(),
                    account_id: None,
                    amount,
                    in_purchase_month: true,
                    note: None,
                },
            )
            .unwrap();
        };
        let purchase = txn("expense", "2026-10-31", 100_000);
        txn("income", "2026-11-23", 439_000);
        txn("expense", "2026-11-23", 477_500);
        refund(&purchase, "2026-11-23", 40_000);
        refund(&purchase, "2026-11-24", 60_000);
        let same_day = txn("expense", "2026-11-25", 200);
        refund(&same_day, "2026-11-25", 200);

        let m = month(c, "2026-11", "2026-11-26").unwrap();
        assert_eq!((m.days[22].income, m.days[22].expense), (439_000, 437_500));
        assert_eq!(
            (m.days[23].income, m.days[23].expense, m.days[23].no_spend),
            (0, -60_000, true)
        );
        assert_eq!((m.days[24].expense, m.days[24].no_spend), (0, false));
        assert_eq!(m.expense, 377_500);
        let year = year_heat(c, 2026).unwrap();
        let expenses = |date: &str| year.days.iter().find(|d| d.date == date).unwrap().expense;
        assert_eq!(
            (
                expenses("2026-10-31"),
                expenses("2026-11-23"),
                expenses("2026-11-24"),
                year.total
            ),
            (100_000, 437_500, -60_000, 477_500)
        );
        let weekly = crate::habits::last_week(c, "2026-11-30").unwrap();
        assert_eq!(
            (weekly.income, weekly.expense, weekly.top_amount),
            (439_000, 377_500, 377_500)
        );
        assert_eq!(accounts::balance(c, &card, None).unwrap(), -38_500);
    }

    #[test]
    fn week_range_across_months_and_limits() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        let w = range(c, d("2026-10-26"), d("2026-11-01"), "2026-10-20").unwrap();
        assert_eq!(w.days.len(), 7);
        assert_eq!(w.days[6].date, "2026-11-01");
        assert!(range(c, d("2026-11-01"), d("2026-10-01"), "2026-10-20").is_err());
        assert!(range(c, d("2026-01-01"), d("2026-12-31"), "2026-10-20").is_err());
        assert!(month(c, "2026-13", "2026-10-20").is_err());
        assert_eq!(month(c, "2028-02", "2026-10-20").unwrap().days.len(), 29);
    }

    #[test]
    fn day_balances_for_past_days_only() {
        let db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let c = db.conn();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 100_000)).unwrap();
        let food: String = c
            .query_row(
                "SELECT id FROM categories WHERE name = 'Питание'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        transactions::create(
            c,
            &TxnInput {
                kind: "expense".into(),
                date: "2026-11-02".into(),
                account_id: card,
                amount: 30_000,
                category_id: Some(food),
                to_account_id: None,
                to_amount: None,
                payee: None,
                note: None,
            },
        )
        .unwrap();
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        let b = balances(c, d("2026-11-01"), d("2026-11-04"), "2026-11-03").unwrap();
        let got: Vec<Option<i64>> = b.iter().map(|x| x.balance).collect();
        assert_eq!(got, [Some(100_000), Some(70_000), Some(70_000), None]);
    }

    #[test]
    fn history_books_opening_on_its_date_and_preserves_earlier_movements() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        let mut start = input("Карта", "debit", "RUB", 500_000);
        start.opening_date = "2026-05-10".into();
        let card = accounts::create(c, &start).unwrap();
        let from = crate::time::parse_date("2026-05-09").unwrap();
        let to = crate::time::parse_date("2026-05-11").unwrap();
        let days = balances(c, from, to, "2026-05-10").unwrap();
        assert_eq!(
            days.iter().map(|d| d.balance).collect::<Vec<_>>(),
            [Some(0), Some(500_000), None]
        );
        assert_eq!(
            crate::reconciliation::preview(c, &card, "2026-05-09")
                .unwrap()
                .balance,
            500_000
        );

        // Учитываем покупку до открытия и движение в сам день открытия.
        // На разреженной сетке начальная сумма всё равно появляется один раз.
        categories::seed_defaults(c).unwrap();
        let food = categories::list(c, false)
            .unwrap()
            .into_iter()
            .find(|cat| cat.name == "Питание")
            .unwrap()
            .id;
        for (date, amount) in [("2026-05-08", 2_000), ("2026-05-10", 10_000)] {
            transactions::create(
                c,
                &TxnInput {
                    kind: "expense".into(),
                    date: date.into(),
                    account_id: card.clone(),
                    amount,
                    category_id: Some(food.clone()),
                    to_account_id: None,
                    to_amount: None,
                    payee: None,
                    note: None,
                },
            )
            .unwrap();
        }
        let dates = ["2026-05-07", "2026-05-09", "2026-05-12"].map(String::from);
        let expected = [0, -2_000, 488_000];
        assert_eq!(accounts::totals_on_days(c, &dates).unwrap(), expected);
        for (date, total) in dates.iter().zip(expected) {
            assert_eq!(accounts::totals(c, date).unwrap().total, total);
            assert_eq!(crate::reports::balances_on(c, date).unwrap().total, total);
            assert_eq!(crate::explain::balance(c, date).unwrap().total, total);
            assert_eq!(
                crate::net_worth::on_date(c, date, &mut vec![])
                    .unwrap()
                    .cash,
                total
            );
        }
        assert_eq!(
            crate::reconciliation::preview(c, &card, "2026-05-09")
                .unwrap()
                .balance,
            498_000
        );
    }

    #[test]
    fn archiving_after_transfer_preserves_previous_calendar_balances() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let old = accounts::create(c, &input("Старый", "debit", "RUB", 500_000)).unwrap();
        let new = accounts::create(c, &input("Новый", "debit", "RUB", 0)).unwrap();
        transactions::create(
            c,
            &TxnInput {
                kind: "transfer".into(),
                date: "2026-10-08".into(),
                account_id: old.clone(),
                to_account_id: Some(new.clone()),
                amount: 500_000,
                to_amount: Some(500_000),
                category_id: None,
                payee: None,
                note: None,
            },
        )
        .unwrap();
        accounts::set_archived(c, &old, true).unwrap();
        let dates = ["2026-10-07", "2026-10-08", "2026-10-09"].map(String::from);
        assert_eq!(accounts::totals_on_days(c, &dates).unwrap(), [500_000; 3]);
        for day in &dates {
            assert_eq!(crate::reports::balances_on(c, day).unwrap().total, 500_000);
        }
        // Закрытие счёта с ненулевой суммой убирает его из действующих счетов,
        // но сохраняет остаток в истории.
        accounts::set_archived(c, &new, true).unwrap();
        assert_eq!(accounts::totals(c, &dates[2]).unwrap().total, 0);
        assert_eq!(accounts::totals_on_days(c, &dates).unwrap(), [500_000; 3]);
    }

    #[test]
    fn investment_history_applies_dated_valuations_and_opening_once() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let mut start = input("Брокер", "investment", "RUB", 40_000);
        start.opening_date = "2026-05-10".into();
        let broker = accounts::create(c, &start).unwrap();
        let dates = ["2026-05-07", "2026-05-09", "2026-05-10", "2026-05-12"].map(String::from);
        assert_eq!(
            accounts::totals_on_days(c, &dates).unwrap(),
            [0, 0, 40_000, 40_000]
        );
        crate::invest::set_value(c, &broker, "2026-05-08", 30_000).unwrap();
        crate::invest::set_value(c, &broker, "2026-05-11", 110_000).unwrap();
        let expected = [0, 30_000, 30_000, 110_000];
        assert_eq!(accounts::totals_on_days(c, &dates).unwrap(), expected);
        for (date, value) in dates.iter().zip(expected) {
            assert_eq!(accounts::totals(c, date).unwrap().total, value);
            assert_eq!(
                crate::net_worth::on_date(c, date, &mut vec![])
                    .unwrap()
                    .investments,
                value
            );
        }
        assert_eq!(
            crate::invest::invested_on(c, &broker, &dates[1]).unwrap(),
            0
        );
        assert_eq!(
            crate::invest::invested_on(c, &broker, &dates[2]).unwrap(),
            40_000
        );
    }

    #[test]
    fn year_heat_sums_days_in_base() {
        let db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let c = db.conn();
        let rub = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let usd = accounts::create(c, &input("Доллары", "cash", "USD", 0)).unwrap();
        let food: String = c
            .query_row(
                "SELECT id FROM categories WHERE name = 'Питание'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let spend = |acc: &str, date: &str, amount: i64| {
            transactions::create(
                c,
                &TxnInput {
                    kind: "expense".into(),
                    date: date.into(),
                    account_id: acc.into(),
                    amount,
                    category_id: Some(food.clone()),
                    to_account_id: None,
                    to_amount: None,
                    payee: None,
                    note: None,
                },
            )
            .unwrap();
        };
        spend(&rub, "2028-02-29", 10_000);
        spend(&rub, "2028-02-29", 5_000);
        spend(&usd, "2028-03-01", 100);
        let h = year_heat(c, 2028).unwrap();
        assert_eq!(h.days.len(), 366, "високосный год");
        assert_eq!(h.total, 15_000);
        assert_eq!(h.missing_rates, ["USD"]);
        currencies::set_rate(c, "2028-01-01", "USD", "RUB", "90").unwrap();
        let h = year_heat(c, 2028).unwrap();
        assert_eq!(h.max, 15_000);
        assert_eq!(h.total, 24_000);
        assert_eq!(h.days[59].date, "2028-02-29");
    }
}
