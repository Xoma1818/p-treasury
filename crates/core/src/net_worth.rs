//! Чистые активы по месяцам (В3): значение на конец каждого бюджетного месяца.
//! Деньги на счетах «в общем балансе», инвестиции по последней оценке не позже
//! конца месяца, имущество по оценке на ту дату, плюс «мне должны», минус
//! «я должен». Всё в основной валюте по курсу на конец месяца.
//!
//! Остаток долга на дату читается здесь по служебному счёту долга (его баланс
//! равен остатку со знаком), модуль долгов не меняется.

use rusqlite::Connection;
use serde::Serialize;

use crate::{accounts, assets, budgets, currencies, time, Result};

/// Больше стольких месяцев график не строится (20 лет).
pub const MAX_MONTHS: usize = 240;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub month: String,
    /// Дата значения: конец месяца, у текущего — сегодня.
    pub date: String,
    /// Деньги: счета «в общем балансе», кроме брокерских.
    pub cash: i64,
    /// Брокерские счета и ИИС по последней оценке.
    pub investments: i64,
    pub assets: i64,
    pub owed_to_me: i64,
    pub i_owe: i64,
    /// cash + investments + assets + owed_to_me − i_owe.
    pub net: i64,
    /// Изменение к прошлому месяцу; у первой точки `None`.
    pub change: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub base_currency: String,
    pub base_symbol: String,
    pub points: Vec<Point>,
    pub missing_rates: Vec<String>,
}

fn miss(missing: &mut Vec<String>, c: &str) {
    if !missing.iter().any(|m| m == c) {
        missing.push(c.to_string());
    }
}

/// Самая ранняя дата учёта: открытие счёта, операция, оценка имущества, долг.
fn first_date(conn: &Connection) -> Result<Option<String>> {
    Ok(conn.query_row(
        "SELECT min(d) FROM (
            SELECT min(opening_date) AS d FROM accounts
            UNION ALL SELECT min(date) FROM transactions
            UNION ALL SELECT min(date) FROM account_values
            UNION ALL SELECT min(date) FROM asset_values
            UNION ALL SELECT min(issue_date) FROM debts)",
        [],
        |r| r.get(0),
    )?)
}

struct AccountSeries {
    currency: String,
    investment: bool,
    values: Vec<i64>,
}

/// Как в календаре, читаем движения каждого счёта за весь диапазон один раз.
/// Пересчёт в основную валюту по-прежнему делаем по курсу на дату точки.
fn account_series(conn: &Connection, dates: &[String]) -> Result<Vec<AccountSeries>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, type, currency_code FROM accounts
         WHERE type <> 'debt' AND include_in_total = 1",
    )?;
    let mut rows = stmt.query([])?;
    let mut series = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let investment = row.get::<_, String>(1)? == "investment";
        series.push(AccountSeries {
            currency: row.get(2)?,
            investment,
            values: accounts::values_on_days(conn, &id, investment, dates)?,
        });
    }
    Ok(series)
}

/// Значение на дату `on` (без поля `change`).
pub fn on_date(conn: &Connection, on: &str, missing: &mut Vec<String>) -> Result<Point> {
    let series = account_series(conn, &[on.to_owned()])?;
    point_on(conn, on, &series, 0, missing)
}

fn point_on(
    conn: &Connection,
    on: &str,
    series: &[AccountSeries],
    index: usize,
    missing: &mut Vec<String>,
) -> Result<Point> {
    let base = currencies::base_currency(conn)?;
    let mut p = Point {
        date: on.to_string(),
        ..Default::default()
    };
    for account in series {
        let value = account.values[index];
        if value == 0 {
            continue;
        }
        match currencies::convert(conn, value, &account.currency, &base, on)? {
            Some(v) if account.investment => p.investments += v,
            Some(v) => p.cash += v,
            None => miss(missing, &account.currency),
        }
    }
    let (assets_value, assets_missing) = assets::total(conn, on)?;
    p.assets = assets_value;
    for c in assets_missing {
        miss(missing, &c);
    }
    let mut stmt = conn.prepare(
        "SELECT d.account_id, d.direction, d.currency_code FROM debts d WHERE d.issue_date <= ?1",
    )?;
    let debts: Vec<(String, String, String)> = stmt
        .query_map([on], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (account, direction, currency) in debts {
        // Баланс служебного счёта: «я дал» — плюс, «я взял» — минус.
        let balance = accounts::balance(conn, &account, Some(on))?;
        let left = if direction == "lent" {
            balance
        } else {
            -balance
        }
        .max(0);
        if left == 0 {
            continue;
        }
        match currencies::convert(conn, left, &currency, &base, on)? {
            Some(v) if direction == "lent" => p.owed_to_me += v,
            Some(v) => p.i_owe += v,
            None => miss(missing, &currency),
        }
    }
    p.net = p.cash + p.investments + p.assets + p.owed_to_me - p.i_owe;
    Ok(p)
}

/// Ряд за последние `months` месяцев по текущий (`None` — за всё время учёта).
pub fn history(conn: &Connection, today: &str, months: Option<u32>) -> Result<History> {
    time::check_date(today)?;
    let base = currencies::base_currency(conn)?;
    let base_symbol = currencies::get(conn, &base)?.symbol;
    let sd = budgets::start_day(conn)?;
    let current = budgets::month_of(conn, today)?.month;
    let first_month = match months {
        Some(n) => budgets::shift_month(&current, 1 - n.clamp(1, MAX_MONTHS as u32) as i32)?,
        None => match first_date(conn)? {
            Some(d) if d.as_str() < today => budgets::month_of(conn, &d)?.month,
            _ => current.clone(),
        },
    };
    let mut labels = Vec::new();
    let mut dates = Vec::new();
    let mut month = first_month;
    loop {
        let p = budgets::period(&month, sd)?;
        let on = if p.end.as_str() > today {
            today.to_string()
        } else {
            p.end
        };
        dates.push(on);
        labels.push(month.clone());
        if month >= current || dates.len() >= MAX_MONTHS {
            break;
        }
        month = budgets::shift_month(&month, 1)?;
    }
    let series = account_series(conn, &dates)?;
    let mut points: Vec<Point> = Vec::with_capacity(dates.len());
    let mut missing = Vec::new();
    for (index, label) in labels.into_iter().enumerate() {
        let mut point = point_on(conn, &dates[index], &series, index, &mut missing)?;
        point.month = label;
        point.change = points.last().map(|prev| point.net - prev.net);
        points.push(point);
    }
    Ok(History {
        base_currency: base,
        base_symbol,
        points,
        missing_rates: missing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::tests::input;
    use crate::assets::AssetInput;
    use crate::debts::{self, DebtInput};
    use crate::invest;
    use crate::storage::Storage;
    use crate::transactions::{self, TxnInput};

    #[test]
    fn monthly_cash_matches_individual_queries_across_openings_and_transfers() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::settings::set(c, "month_start_day", "25").unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 100_000)).unwrap();
        let usd = accounts::create(c, &input("Валюта", "cash", "USD", 300)).unwrap();
        currencies::set_rate(c, "2026-10-01", "USD", "RUB", "90").unwrap();
        currencies::set_rate(c, "2026-11-01", "USD", "RUB", "95").unwrap();
        for date in [
            "2026-09-22",
            "2026-10-24",
            "2026-10-24",
            "2026-10-25",
            "2026-11-20",
        ] {
            transactions::create(
                c,
                &TxnInput {
                    kind: "transfer".into(),
                    date: date.into(),
                    account_id: card.clone(),
                    amount: 9_000,
                    to_account_id: Some(usd.clone()),
                    to_amount: Some(100),
                    category_id: None,
                    payee: None,
                    note: None,
                },
            )
            .unwrap();
        }
        accounts::set_archived(c, &usd, true).unwrap();
        let h = history(c, "2026-11-09", Some(4)).unwrap();
        let dates: Vec<_> = h.points.iter().map(|p| p.date.clone()).collect();
        let daily = accounts::totals_on_days(c, &dates).unwrap();
        let mut missing = vec![];
        for (p, sum) in h.points.iter().zip(daily) {
            let original = on_date(c, &p.date, &mut missing).unwrap();
            assert_eq!(p.cash, original.cash, "{}", p.date);
            assert_eq!(p.cash, sum);
        }
        assert_eq!(h.missing_rates, ["USD"]);
        assert_eq!(h.missing_rates, missing);
        assert_eq!(h.points[2].cash, 100_000 - 27_000 + 600 * 90);
        assert_eq!(h.points[3].cash, 100_000 - 36_000 + 700 * 95);
    }

    #[test]
    fn month_end_values_with_investments_assets_and_debts() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let c = db.conn();
        let mut card_in = input("Карта", "debit", "RUB", 10_000_000);
        card_in.opening_date = "2026-07-01".into();
        let card = accounts::create(c, &card_in).unwrap();
        let mut usd_in = input("Доллары", "cash", "USD", 100_000);
        usd_in.opening_date = "2026-08-15".into();
        accounts::create(c, &usd_in).unwrap();
        currencies::set_rate(c, "2026-08-01", "USD", "RUB", "90").unwrap();
        currencies::set_rate(c, "2026-09-30", "USD", "RUB", "95").unwrap();
        let mut iis_in = input("ИИС", "investment", "RUB", 5_000_000);
        iis_in.opening_date = "2026-07-01".into();
        let iis = accounts::create(c, &iis_in).unwrap();
        invest::set_value(c, &iis, "2026-08-31", 5_500_000).unwrap();
        let food: String = c
            .query_row(
                "SELECT id FROM categories WHERE name = 'Магазины'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        transactions::create(
            c,
            &TxnInput {
                kind: "expense".into(),
                date: "2026-08-10".into(),
                account_id: card.clone(),
                amount: 1_000_000,
                category_id: Some(food),
                to_account_id: None,
                to_amount: None,
                payee: None,
                note: None,
            },
        )
        .unwrap();
        let flat = assets::create(
            c,
            &AssetInput {
                name: "Квартира".into(),
                kind: "realty".into(),
                currency_code: "RUB".into(),
                value: 900_000_000,
                date: "2026-07-01".into(),
                note: None,
            },
        )
        .unwrap();
        assets::set_value(c, &flat, "2026-09-15", 950_000_000).unwrap();
        debts::create(
            db.conn_mut(),
            &DebtInput {
                direction: "lent".into(),
                counterparty: "Иван".into(),
                note: None,
                currency_code: "RUB".into(),
                principal: 2_000_000,
                issue_date: "2026-09-05".into(),
                rate_bp: 0,
                repayment_type: "bullet".into(),
                term_months: None,
                first_payment_date: None,
                maturity_date: Some("2027-01-01".into()),
                account_id: Some(card.clone()),
                interest_method: None,
                rate_period: None,
                pay_every: None,
                rate_changes: vec![],
                planned_early: vec![],
            },
        )
        .unwrap();
        debts::create(
            db.conn_mut(),
            &DebtInput {
                direction: "borrowed".into(),
                counterparty: "Банк".into(),
                note: None,
                currency_code: "RUB".into(),
                principal: 30_000_000,
                issue_date: "2026-10-05".into(),
                rate_bp: 0,
                repayment_type: "bullet".into(),
                term_months: None,
                first_payment_date: None,
                maturity_date: Some("2027-10-05".into()),
                account_id: None,
                interest_method: None,
                rate_period: None,
                pay_every: None,
                rate_changes: vec![],
                planned_early: vec![],
            },
        )
        .unwrap();

        let h = history(db.conn(), "2026-10-20", Some(4)).unwrap();
        let months: Vec<&str> = h.points.iter().map(|p| p.month.as_str()).collect();
        assert_eq!(months, ["2026-07", "2026-08", "2026-09", "2026-10"]);
        let jul = &h.points[0];
        assert_eq!(
            (jul.cash, jul.investments, jul.assets, jul.net, jul.change),
            (10_000_000, 5_000_000, 900_000_000, 915_000_000, None),
            "доллары ещё не открыты"
        );
        let aug = &h.points[1];
        assert_eq!(aug.cash, 9_000_000 + 9_000_000);
        assert_eq!(aug.investments, 5_500_000, "по оценке на 31.08");
        assert_eq!(aug.change, Some(aug.net - jul.net));
        let sep = &h.points[2];
        assert_eq!(sep.date, "2026-09-30");
        assert_eq!(sep.cash, 7_000_000 + 9_500_000, "курс на конец месяца");
        assert_eq!(
            (sep.assets, sep.owed_to_me, sep.i_owe),
            (950_000_000, 2_000_000, 0)
        );
        let oct = &h.points[3];
        assert_eq!(oct.date, "2026-10-20", "текущий месяц — на сегодня");
        assert_eq!(oct.i_owe, 30_000_000);
        // Сегодняшняя точка совпадает со сводкой «Долгов».
        let s = debts::summary(db.conn(), "2026-10-20", 0).unwrap();
        assert_eq!(oct.net, s.net_worth);

        let all = history(db.conn(), "2026-10-20", None).unwrap();
        assert_eq!(all.points.len(), 4, "всё время — с июля");
    }
}
