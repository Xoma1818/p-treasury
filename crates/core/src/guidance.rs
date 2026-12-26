//! Короткий прогноз по фактическим покупкам и сводка за полную неделю.
//! Все чтения одной карточки выполняются на одном снимке SQLite.
use crate::{
    accounts, checks, currencies, forecast, free_money, habits, reconciliation, time, Error, Result,
};
use chrono::Duration;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

mod receipts;
pub use receipts::{Candidate, Comparison};

#[cfg(test)]
mod comparison_tests;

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
    /// Заполняется только при открытии списка чеков.
    pub candidates: Vec<Candidate>,
    pub comparison: Option<Comparison>,
}

pub fn outlook(conn: &Connection, today: &str) -> Result<Outlook> {
    projection(conn, today, None)
}

/// Временная примерка на одном снимке. Даже пустой выбор запрашивает список
/// чеков. Изменяем только темп за 28 завершённых дней, а не реальные остатки.
pub fn outlook_excluding(conn: &Connection, today: &str, excluded: &[String]) -> Result<Outlook> {
    projection(conn, today, Some(excluded))
}

fn projection(conn: &Connection, today: &str, choices: Option<&[String]>) -> Result<Outlook> {
    let tx = conn.unchecked_transaction()?;
    let plan = free_money::preview_purchase(&tx, today, None, None)?;
    let from = (time::parse_date(today)? - Duration::days(28)).to_string();
    let mut out = Outlook {
        from,
        until: plan.before.until,
        currency: plan.before.base_currency,
        pace: None,
        reason: None,
        candidates: vec![],
        comparison: None,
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
    let details = if choices.is_some() {
        ", CASE WHEN coalesce(p.split_id,t.split_id) IS NOT NULL
                THEN 'split:'||coalesce(p.split_id,t.split_id)
                ELSE coalesce(t.refund_of,t.id) END,
          a.name, t.refund, coalesce(nullif(trim(t.payee),''), CASE WHEN t.split_id IS NOT NULL
                THEN 'Чек по категориям' ELSE (SELECT name FROM categories WHERE id=t.category_id) END,
                'Покупка')"
    } else {
        ""
    };
    let mut stmt = tx.prepare(&format!(
        "{}
         SELECT t.date, CASE WHEN t.refund=1 THEN -t.amount ELSE t.amount END, a.currency_code{details}
         FROM counted_transactions t JOIN accounts a ON a.id=t.account_id
         LEFT JOIN transactions p ON p.id=t.refund_of
         WHERE t.status='cleared' AND t.date>=?1 AND t.date<=?2
           AND t.account_id IN (SELECT value FROM json_each(?4))
           AND (t.type='expense' OR t.refund=1)
           AND t.recurring_rule_id IS NULL AND likely(t.debt_id IS NULL)
           AND p.recurring_rule_id IS NULL AND p.debt_id IS NULL
           AND t.id NOT IN (SELECT id FROM scheduled)",
        forecast::SCHEDULED
    ))?;
    let mut rows = stmt.query(params![out.from, today, excluded, scope])?;
    let mut sum = 0i128;
    let mut spent = 0i128;
    let selected: BTreeSet<_> = choices
        .unwrap_or_default()
        .iter()
        .map(String::as_str)
        .collect();
    let mut purchases: BTreeMap<String, receipts::Receipt> = BTreeMap::new();
    let mut activity = BTreeSet::new();
    let mut kept = BTreeSet::new();
    let mut rates = currencies::PeriodRates::new(&out.currency);
    while let Some(row) = rows.next()? {
        let d: String = row.get(0)?;
        let currency: String = row.get(2)?;
        let Some(v) = rates.convert(&tx, row.get(1)?, &currency, &d)? else {
            out.reason = Some("Нет курса для части покупок за четыре недели.");
            return Ok(out);
        };
        if d == today {
            spent += i128::from(v);
            continue;
        }
        sum += i128::from(v);
        if choices.is_some() {
            let key: String = row.get(3)?;
            if v > 0 && !selected.contains(key.as_str()) {
                kept.insert(d.clone());
            }
            let receipt = purchases.entry(key).or_default();
            if row.get::<_, bool>(5)? {
                receipt.returned -= i128::from(v);
            } else {
                receipt.paid += i128::from(v);
                receipt.date.clone_from(&d);
                receipt.account = row.get(4)?;
                receipt.title = row.get(6)?;
            }
        }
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
        let project = |expenses: i128| {
            simulate(
                today,
                exact((expenses + 14) / 28)?,
                exact(spent.max(0))?,
                days.before_inflows,
                &days.free_by_day,
            )
        };
        out.pace = Some(project(sum)?);
        if choices.is_some() {
            out.candidates = receipts::candidates(purchases)?;
            if !selected.is_empty() {
                out.comparison = Some(receipts::compare(
                    &out.candidates,
                    &selected,
                    kept.len(),
                    sum,
                    project,
                )?);
            }
        }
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
    Ok(expand_groups(c, &[ids])?.pop().unwrap_or_default())
}

/// Один индексный поиск по id или split_id на ключ. Номер группы сохраняет
/// принадлежность чека к каждому из предупреждений и порядок предупреждений.
fn expand_groups(c: &Connection, groups: &[&[String]]) -> Result<Vec<Vec<String>>> {
    let mut result = vec![vec![]; groups.len()];
    if groups.is_empty() {
        return Ok(result);
    }
    let raw = serde_json::to_string(groups).map_err(|e| Error::Validation(e.to_string()))?;
    let mut q = c.prepare_cached(
        "WITH ids(grp,id) AS MATERIALIZED (
            SELECT g.key, item.value FROM json_each(?1) g CROSS JOIN json_each(g.value) item
        ), pieces(grp,split_id) AS (
            SELECT i.grp,t.split_id FROM ids i CROSS JOIN transactions t ON t.id=i.id
              WHERE t.split_id IS NOT NULL
            UNION SELECT grp,substr(id,7) FROM ids WHERE substr(id,1,6)='split:')
        SELECT i.grp,t.id FROM ids i CROSS JOIN transactions t ON t.id=i.id
        UNION SELECT p.grp,t.id FROM pieces p CROSS JOIN transactions t ON t.split_id=p.split_id
        ORDER BY 1,2",
    )?;
    let mut rows = q.query([raw])?;
    while let Some(row) = rows.next()? {
        result[row.get::<_, u32>(0)? as usize].push(row.get(1)?);
    }
    Ok(result)
}

pub fn digest(conn: &Connection, today: &str) -> Result<Digest> {
    let tx = conn.unchecked_transaction()?;
    let (week, mut missing) = habits::last_week_with_missing(&tx, today)?;
    let mut report = habits::weekly_categories(&tx, &week.from, &week.to, today)?;
    let next_end = (time::parse_date(today)? + Duration::days(6)).to_string();
    missing.extend(report.missing_rates);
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
    let (alerts, truncated) = checks::week(&tx, &week.to)?;
    let groups: Vec<Vec<_>> = alerts
        .iter()
        .map(|check| {
            std::iter::once(check.transaction_id.clone())
                .chain(check.second_id.clone())
                .collect()
        })
        .collect();
    let parts = expand_groups(&tx, &groups.iter().map(Vec::as_slice).collect::<Vec<_>>())?;
    let unusual = alerts
        .into_iter()
        .zip(parts)
        .map(|(check, payment_ids)| Alert { check, payment_ids })
        .collect();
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
