//! Ожидаемые повторы показываются отдельно. Совпавшее с календарём
//! списание нельзя ещё раз включить в примерку даже прямым вызовом команды.

use super::{purchase::exact, AccountForecast};
use crate::{currencies, forecast::ScheduledItem, reminders, subscriptions, time, Error, Result};
use chrono::{Duration, Months, NaiveDate};
use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};

pub(crate) const NEAR_DAYS: i64 = 3;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Possible {
    pub id: String,
    pub payee: String,
    pub date: String,
    pub period: String,
    /// Предполагаем тот же счёт, что у последнего фактического списания.
    pub account_id: String,
    pub amount: i64,
    pub base_amount: Option<i64>,
    pub scheduled: bool,
    pub paid_on: Option<String>,
    pub paid_account: Option<String>,
    pub similar: Option<Similar>,
    pub repeat_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Similar {
    pub date: String,
    pub title: String,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
    pub amount: i64,
}

pub(crate) struct Actual {
    id: String,
    pub(crate) date: NaiveDate,
    currency: String,
    pub(crate) payment: Similar,
}

/// В остатке есть и исключённые из аналитики расходы. Получатель и валюта
/// определяют серию даже при смене карты. Даты раньше срока нужны для
/// предупреждения о возможном совпадении, а не для повторного вычитания.
pub(crate) fn paid(conn: &Connection, today: NaiveDate) -> Result<Vec<Actual>> {
    let mut stmt = conn.prepare(
        "SELECT coalesce(t.split_id,t.id), t.date, sum(t.amount), trim(t.payee), t.account_id, a.name, a.currency_code
         FROM transactions t JOIN accounts a ON a.id = t.account_id
         WHERE t.type = 'expense' AND t.status = 'cleared' AND t.unpaired_own_transfer = 0
           AND t.date BETWEEN ?1 AND ?2 AND trim(coalesce(t.payee, '')) <> ''
         GROUP BY coalesce(t.split_id,t.id),t.date,t.account_id,trim(t.payee)
         ORDER BY t.date DESC, coalesce(t.split_id,t.id)",
    )?;
    let mut rows = stmt.query([
        (today - Duration::days(NEAR_DAYS)).to_string(),
        today.to_string(),
    ])?;
    let mut result = Vec::new();
    while let Some(r) = rows.next()? {
        let date: String = r.get(1)?;
        result.push(Actual {
            id: r.get(0)?,
            date: time::parse_date(&date)?,
            currency: r.get(6)?,
            payment: Similar {
                date,
                title: r.get(3)?,
                amount: r.get(2)?,
                account_id: r.get(4)?,
                account_name: r.get(5)?,
            },
        });
    }
    Ok(result)
}

/// Для 31-го числа сохраняем исходный день при переходе через февраль.
pub(crate) fn dates(
    s: &subscriptions::Subscription,
    today: &str,
    until: &str,
) -> Result<Vec<NaiveDate>> {
    let start = time::parse_date(today)?;
    let end = time::parse_date(until)?;
    let last = time::parse_date(&s.last_date)?;
    let mut next = time::parse_date(&s.next_date)?;
    let mut count = 1;
    let mut dates = vec![];
    while next < end {
        if next >= start {
            dates.push(next);
        }
        count += 1;
        // У активной серии ближайшее ожидаемое списание могло уже пройти.
        next = match s.period.as_str() {
            "week" => next + Duration::weeks(1),
            "quarter" => next + Duration::days(91),
            "month" => last.checked_add_months(Months::new(count)).unwrap_or(end),
            _ => break,
        };
    }
    Ok(dates)
}

pub(crate) fn calendar_match(
    s: &subscriptions::Subscription,
    account: &str,
    date: NaiveDate,
    schedule: &[ScheduledItem],
) -> Result<(bool, Option<Similar>)> {
    let mut similar = None;
    let mut nearest = i64::MAX;
    for item in schedule {
        if item.credit.is_some() || item.amount >= 0 || item.currency != s.currency_code {
            continue;
        }
        let days = (time::parse_date(&item.date)? - date).num_days().abs();
        let same_title = item.title.trim().to_lowercase() == s.key;
        let same_card = item.account_id.as_deref() == Some(account);
        let same_amount = item.amount == -s.amount;
        if days == 0 && same_title && same_card && same_amount {
            return Ok((true, None));
        }
        // Сдвиг выходного, изменение цены или подписи не доказывают совпадение.
        if days <= NEAR_DAYS
            && days < nearest
            && (same_title || same_amount && (same_card || item.account_id.is_none()))
        {
            nearest = days;
            similar = Some(Similar {
                date: item.date.clone(),
                title: item.title.clone(),
                account_id: item.account_id.clone(),
                account_name: None,
                amount: exact(-i128::from(item.amount))?,
            });
        }
    }
    Ok((false, similar))
}

pub(crate) fn actual_match<'a>(
    s: &subscriptions::Subscription,
    account: &str,
    date: NaiveDate,
    actuals: &'a [Actual],
) -> Option<&'a Actual> {
    actuals
        .iter()
        .filter(|a| {
            a.currency == s.currency_code
                && (date - a.date).num_days().abs() <= NEAR_DAYS
                && a.payment.title.to_lowercase() == s.key
        })
        .min_by_key(|a| {
            (
                a.date != date,
                a.payment.amount != s.amount,
                a.payment.account_id.as_deref() != Some(account),
            )
        })
}

pub(super) fn find(
    conn: &Connection,
    plan: &AccountForecast,
    schedule: &[ScheduledItem],
) -> Result<Vec<Possible>> {
    let mut result = Vec::new();
    let now = time::parse_date(&plan.today)?.and_time(chrono::NaiveTime::MIN);
    let actuals = paid(conn, now.date())?;
    for s in subscriptions::list(conn, &plan.today)?
        .items
        .into_iter()
        .filter(|s| !s.hidden && s.state == "active")
    {
        let dates = dates(&s, &plan.today, &plan.until)?;
        if dates.is_empty() {
            continue;
        }
        let Some(last) = s.payment_ids.last() else {
            continue;
        };
        let account: String = conn.query_row(
            "SELECT account_id FROM transactions WHERE id = ?1",
            [last],
            |row| row.get(0),
        )?;
        if !plan.accounts.iter().any(|a| a.id == account && a.open) {
            continue;
        }
        let amount = exact(s.amount.into())?;
        let base_amount = currencies::convert(
            conn,
            amount,
            &s.currency_code,
            &plan.base_currency,
            &plan.today,
        )?
        .map(|v| exact(v.into()))
        .transpose()?;
        let can_repeat = match reminders::get_repeat_plan(conn, last, now) {
            Ok(None) => matches!(s.period.as_str(), "week" | "month"),
            Ok(Some(_)) | Err(Error::Validation(_)) => false,
            Err(error) => return Err(error),
        };
        let mut pending = Vec::new();
        for date in dates {
            let (scheduled, mut similar) = calendar_match(&s, &account, date, schedule)?;
            let actual = actual_match(&s, &account, date, &actuals);
            let paid = actual.filter(|a| a.date == date && a.payment.amount == amount);
            if paid.is_some() {
                similar = None;
            } else if let Some(a) = actual.filter(|_| !scheduled) {
                exact(a.payment.amount.into())?;
                similar = Some(a.payment.clone());
            }
            let day = date.to_string();
            // При новом импорте, смене суммы или появлении совпадения
            // решение пользователя для старого варианта теряет силу.
            let key = serde_json::json!([
                last,
                account,
                day,
                amount,
                s.currency_code,
                s.payee,
                actual.map(|a| &a.id),
                similar
            ]);
            pending.push(Possible {
                id: format!("{:x}", Sha256::digest(key.to_string())),
                payee: s.payee.clone(),
                date: day,
                period: s.period.clone(),
                account_id: account.clone(),
                amount,
                base_amount,
                scheduled,
                paid_on: paid.map(|a| a.payment.date.clone()),
                paid_account: paid.and_then(|a| a.payment.account_name.clone()),
                similar,
                repeat_source: None,
            });
        }
        if can_repeat
            && pending
                .iter()
                .all(|p| !p.scheduled && p.paid_on.is_none() && p.similar.is_none())
        {
            if let Some(p) = pending.iter_mut().find(|p| p.date > plan.today) {
                p.repeat_source = Some(last.clone());
            }
        }
        result.extend(pending);
    }
    result.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.payee.cmp(&b.payee)));
    Ok(result)
}
