//! Короткий прогноз по фактическим покупкам и сводка за полную неделю.
//! Все чтения одной карточки выполняются на одном снимке SQLite.
use crate::{
    accounts, checks, currencies, forecast, free_money, habits, reconciliation, time, Error, Result,
};
use chrono::Duration;
use rusqlite::{params, Connection};
use serde::Serialize;

fn exact(value: i128) -> Result<i64> {
    if !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&value) {
        return Err(Error::Validation("Сумма вне точного диапазона".into()));
    }
    Ok(value as i64)
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Pace {
    pub average: i64,
    pub projected: i64,
    pub first_gap: Option<String>,
    pub first_gap_amount: i64,
    pub reduce_by: i64,
}

fn simulate(
    today: &str,
    average: i64,
    spent: i64,
    before_inflows: i64,
    balances: &[i64],
) -> Result<Pace> {
    let date = time::parse_date(today)?;
    let mut result = Pace {
        average,
        projected: 0,
        first_gap: None,
        first_gap_amount: 0,
        reduce_by: 0,
    };
    let mut spent_later = 0i128;
    for (day, &balance) in balances.iter().enumerate() {
        let today_left = (average - spent).max(0);
        spent_later += i128::from(if day == 0 { today_left } else { average });
        // Итог на конец дня учитывает ожидаемые деньги. Для риска сегодня
        // оставляем средства на платежи до зачисления, как в дневном плане.
        result.projected = exact(i128::from(balance) - spent_later)?;
        let available = if day == 0 {
            balance.min(before_inflows)
        } else {
            balance
        };
        let left = i128::from(available) - spent_later;
        if left < 0 && result.first_gap.is_none() {
            result.first_gap = Some((date + Duration::days(day as i64)).to_string());
            result.first_gap_amount = exact(-left)?;
        }
        // Экономию после сегодняшнего дня можно применить ко всем будущим дням.
        // Сегодня нельзя вернуть уже потраченное.
        if left < 0 {
            let deficit = -left;
            let n = day as i128;
            let need = if deficit <= (n + 1) * i128::from(today_left) {
                (deficit + n) / (n + 1)
            } else if n > 0 {
                (deficit - i128::from(today_left) + n - 1) / n
            } else {
                i128::from(average) + 1
            };
            result.reduce_by = result.reduce_by.max(exact(need)?);
        }
    }
    Ok(result)
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Outlook {
    pub from: String,
    pub until: String,
    pub currency: String,
    pub pace: Option<Pace>,
    pub reason: Option<&'static str>,
}

pub fn outlook(conn: &Connection, today: &str) -> Result<Outlook> {
    let tx = conn.unchecked_transaction()?;
    let plan = free_money::preview_purchase(&tx, today, None, None)?;
    let from = (time::parse_date(today)? - Duration::days(28)).to_string();
    let mut out = Outlook {
        from,
        until: plan.before.until,
        currency: plan.before.base_currency,
        pace: None,
        reason: None,
    };
    let Some(days) = plan.daily_plan else {
        out.reason = Some("Для оценки нужен полный прогноз по счетам.");
        return Ok(out);
    };
    let skip = forecast::excluded_accounts(&tx)?;
    let ids: Vec<_> = forecast::liquid_accounts(&tx)?
        .into_iter()
        .filter(|a| !skip.contains(&a.id))
        .map(|a| a.id)
        .collect();
    let scope = serde_json::to_string(&ids).map_err(|e| Error::Validation(e.to_string()))?;
    // Отбираем физические движения на доступных счетах. Покупки из календаря
    // уже представлены в будущих платежах, поэтому не экстраполируем их.
    // Прогноз покупки работает с перечнем доступных счетов. В общий
    // отбор серий передаём его дополнение, включая архив и инвестиции.
    let excluded: String = tx.query_row(
        "SELECT json_group_array(id) FROM accounts WHERE id NOT IN (SELECT value FROM json_each(?1))",
        [&scope],
        |r| r.get(0),
    )?;
    let mut stmt = tx.prepare(&format!(
        "{}
         SELECT t.date, CASE WHEN t.refund=1 THEN -t.amount ELSE t.amount END, a.currency_code
         FROM counted_transactions t JOIN accounts a ON a.id=t.account_id
         LEFT JOIN transactions p ON p.id=t.refund_of
         WHERE t.status='cleared' AND t.date>=?1 AND t.date<=?2
           AND t.account_id IN (SELECT value FROM json_each(?4))
           AND (t.type='expense' OR t.refund=1)
           AND t.recurring_rule_id IS NULL AND t.debt_id IS NULL
           AND p.recurring_rule_id IS NULL AND p.debt_id IS NULL
           AND t.id NOT IN (SELECT id FROM scheduled)",
        forecast::SCHEDULED
    ))?;
    let rows = stmt.query_map(params![out.from, today, excluded, scope], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut sum = 0i128;
    let mut spent = 0i128;
    let mut activity = std::collections::BTreeSet::new();
    for row in rows {
        let (d, amount, currency) = row?;
        let Some(v) = currencies::convert(&tx, amount, &currency, &out.currency, &d)? else {
            out.reason = Some("Нет курса для части покупок за четыре недели.");
            return Ok(out);
        };
        if d == today {
            spent += i128::from(v);
            continue;
        }
        sum += i128::from(v);
        if v > 0 {
            activity.insert(d);
        }
    }
    let history: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM transactions WHERE status='cleared' AND date<=?1
           AND account_id IN (SELECT value FROM json_each(?2)))",
        params![out.from, scope],
        |r| r.get(0),
    )?;
    if !history || activity.len() < 4 || sum <= 0 {
        out.reason = Some("Нужно 28 дней истории и покупки хотя бы в четыре разных дня.");
    } else {
        out.pace = Some(simulate(
            today,
            exact((sum + 14) / 28)?,
            exact(spent.max(0))?,
            days.before_inflows,
            &days.free_by_day,
        )?);
    }
    Ok(out)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub account_id: String,
    pub name: String,
    pub last_date: Option<String>,
    pub checked: Option<String>,
    pub stale: bool,
    pub recent: bool,
}

pub fn coverage(conn: &Connection, today: &str) -> Result<Vec<Coverage>> {
    let tx = conn.unchecked_transaction()?;
    let checked = reconciliation::latest(&tx)?;
    let mut rows = Vec::new();
    let mut latest =
        tx.prepare("SELECT MAX(bank_date) FROM bank_legs WHERE account_id=?1 AND bank_date<=?2")?;
    for a in accounts::list(&tx, false)? {
        if a.kind == "debt" || a.opening_date.as_str() > today {
            continue;
        }
        let bank: Option<String> = latest.query_row(params![a.id, today], |r| r.get(0))?;
        let stamp = checked.iter().find(|c| c.account_id == a.id);
        let date = stamp.map(|x| x.date.clone());
        let stale = stamp.is_some_and(|x| x.stale);
        let recent = !stale && date.as_deref() == Some(today);
        rows.push(Coverage {
            account_id: a.id,
            name: a.name,
            last_date: bank,
            checked: date,
            stale,
            recent,
        });
    }
    Ok(rows)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Digest {
    pub week: habits::WeekSummary,
    pub currency: String,
    pub growth: Option<habits::HabitCategory>,
    pub suggested: Option<habits::HabitCategory>,
    pub payments: Vec<forecast::Item>,
    pub unusual: Vec<Alert>,
    pub truncated: bool,
    pub contributions: i64,
    pub missing: Vec<String>,
    pub comparable: bool,
    pub next_end: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    #[serde(flatten)]
    pub check: checks::Check,
    pub payment_ids: Vec<String>,
}

pub(crate) fn expand_receipts(c: &Connection, ids: &[String]) -> Result<Vec<String>> {
    let raw = serde_json::to_string(ids).map_err(|e| Error::Validation(e.to_string()))?;
    let mut q = c.prepare_cached(
        "WITH ids AS (SELECT value AS id FROM json_each(?1)),
        pieces AS (SELECT split_id FROM transactions WHERE id IN ids AND split_id IS NOT NULL
            UNION SELECT substr(id,7) FROM ids WHERE substr(id,1,6)='split:')
        SELECT id FROM transactions WHERE id IN ids OR split_id IN pieces ORDER BY id",
    )?;
    let items = q
        .query_map([raw], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(items)
}

pub fn digest(conn: &Connection, today: &str) -> Result<Digest> {
    let tx = conn.unchecked_transaction()?;
    let week = habits::last_week(&tx, today)?;
    let mut report = habits::report(&tx, "custom", &week.from, &week.to, today, 1, None)?;
    let next_end = (time::parse_date(today)? + Duration::days(6)).to_string();
    let mut missing = report.missing_rates;
    let excluded = forecast::excluded_accounts(&tx)?;
    let liquid = forecast::liquid_accounts(&tx)?;
    let available = liquid
        .iter()
        .filter(|a| !excluded.contains(&a.id))
        .map(|a| a.id.as_str())
        .collect();
    let mut payments = vec![];
    for p in forecast::scheduled_items(
        &tx,
        today,
        &next_end,
        forecast::ScheduleScope::Purchase(&available),
    )? {
        if let Some(item) = p.convert(&tx, &report.base_currency, today, &mut missing)? {
            if item.amount < 0 {
                payments.push(item);
            }
        }
    }
    payments.sort_by(|a, b| a.date.cmp(&b.date));
    let mut unusual = vec![];
    let (alerts, truncated) = checks::week(&tx, &week.to)?;
    for check in alerts {
        let ids = std::iter::once(check.transaction_id.clone())
            .chain(check.second_id.clone())
            .collect::<Vec<_>>();
        unusual.push(Alert {
            payment_ids: expand_receipts(&tx, &ids)?,
            check,
        });
    }
    let mut total = 0i128;
    let mut q=tx.prepare("SELECT d.amount, g.currency_code, d.date FROM goal_deposits d JOIN goals g ON g.id=d.goal_id WHERE d.date BETWEEN ?1 AND ?2")?;
    for row in q.query_map(params![week.from, week.to], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (value, cur, date) = row?;
        match currencies::convert(&tx, value, &cur, &report.base_currency, &date)? {
            Some(v) => total += i128::from(v),
            None => missing.push(cur),
        }
    }
    for (start, end) in [(&week.from, &week.to), (&report.prev_from, &report.prev_to)] {
        missing.extend(
            crate::calendar::range(&tx, time::parse_date(start)?, time::parse_date(end)?, today)?
                .missing_rates,
        );
    }
    missing.sort();
    missing.dedup();
    let comparable = report.has_history
        && missing.is_empty()
        && habits::first_day(&tx)?.is_some_and(|d| d <= report.prev_from);
    let suggested = if missing.is_empty() {
        report
            .categories
            .iter()
            .find(|r| r.saving.is_some_and(|v| v > 0))
            .cloned()
    } else {
        None
    };
    let growth = if comparable && report.categories.first().is_some_and(|r| r.diff > 0) {
        Some(report.categories.remove(0))
    } else {
        None
    };
    Ok(Digest {
        week,
        currency: report.base_currency,
        growth,
        suggested,
        payments,
        unusual,
        truncated,
        contributions: exact(total)?,
        missing,
        comparable,
        next_end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortfall_precedes_future_income() {
        let p = simulate("2026-03-01", 1000, 200, 1300, &[1300, 1300, 6000]).unwrap();
        assert_eq!(p.first_gap.as_deref(), Some("2026-03-02"));
        assert_eq!(
            (p.first_gap_amount, p.reduce_by, p.projected),
            (500, 250, 3200)
        );
        let p = simulate("2026-03-01", 1000, 1300, 100, &[100, 200, 200]).unwrap();
        assert_eq!((p.reduce_by, p.projected), (900, -1800));
    }
    #[test]
    fn pending_inflow_does_not_pay_for_shopping_right_now() {
        let p = simulate("2026-03-01", 6000, 0, 1000, &[11000]).unwrap();
        assert_eq!(p.projected, 5000);
        assert_eq!(p.first_gap.as_deref(), Some("2026-03-01"));
        assert_eq!((p.first_gap_amount, p.reduce_by), (5000, 5000));
        let p = simulate("2026-03-01", 6000, 4500, -100, &[9900]).unwrap();
        assert!(p.reduce_by > p.average);
        assert_eq!(p.first_gap_amount, 1600);
    }

    #[test]
    fn empty_budget_does_not_invent_history() {
        let db = crate::storage::Storage::open_in_memory().unwrap();
        let c = db.conn();
        let count = c.total_changes();
        assert!(outlook(c, "2026-03-02").unwrap().pace.is_none());
        assert_eq!(digest(c, "2026-03-02").unwrap().week.from, "2026-02-23");
        assert!(coverage(c, "2026-03-02").unwrap().is_empty());
        assert_eq!(c.total_changes(), count);
    }
}
