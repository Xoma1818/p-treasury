//! Раскладываем разницу расходов на непересекающиеся вклады. Ожидаемые
//! списания сверяем отдельно, они не меняют расходы и остатки.

use super::{money, Spending};
use crate::{
    forecast, free_money::series, reminders, subscriptions::Subscription, time, Error, Result,
};
use chrono::{Duration, NaiveTime};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EffectKind {
    Frequency,
    Average,
    Purchases,
    Refunds,
    Interest,
    Allocation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeEffect {
    pub kind: EffectKind,
    pub amount: i64,
}

pub(super) fn effects(
    before: &Spending,
    after: &Spending,
    frequency: Option<i64>,
    average: Option<i64>,
) -> Result<Vec<ChangeEffect>> {
    let mut result = Vec::new();
    let mut push = |kind, value: i64| -> Result<()> {
        if value != 0 {
            result.push(ChangeEffect {
                kind,
                amount: money(value.into())?,
            });
        }
        Ok(())
    };
    if let (Some(count), Some(check)) = (frequency, average) {
        push(EffectKind::Frequency, count)?;
        push(EffectKind::Average, check)?;
    } else {
        // Без прежнего среднего нельзя разнести изменение по двум причинам.
        push(EffectKind::Purchases, after.purchases - before.purchases)?;
    }
    push(EffectKind::Refunds, before.refunds - after.refunds)?;
    push(EffectKind::Interest, after.interest - before.interest)?;
    push(
        EffectKind::Allocation,
        after.allocation_adjustment - before.allocation_adjustment,
    )?;
    result.sort_by_key(|e| std::cmp::Reverse(e.amount.abs()));
    Ok(result)
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RepeatStatus {
    Missing,
    Similar,
    Scheduled,
    Paid,
    Linked,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedPlan {
    pub id: String,
    pub active: bool,
    pub next_at: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarReview {
    pub payment_id: String,
    pub status: RepeatStatus,
    /// День ожидаемого списания или день найденного похожего платежа.
    pub date: String,
    pub repeat_source: Option<String>,
    pub plan: Option<LinkedPlan>,
}

/// Сверяем только ближайший платёж. Перед предложением создать расписание
/// дополнительно проверяем следующие циклы, в том числе начало новой серии.
pub(super) fn calendar(
    conn: &Connection,
    items: &[Subscription],
    today: &str,
) -> Result<Vec<CalendarReview>> {
    let upcoming = items.iter().filter(|s| s.next_date.as_str() >= today);
    let Some(last) = upcoming.clone().map(|s| s.next_date.as_str()).max() else {
        return Ok(Vec::new());
    };
    let now = time::parse_date(today)?;
    let review_until = (now + Duration::days(70)).to_string();
    let through =
        time::parse_date(last.max(review_until.as_str()))? + Duration::days(series::NEAR_DAYS);
    // Отчёт охватывает все счета, включая исключённые из прогноза покупки.
    let accounts = conn
        .prepare("SELECT id FROM accounts")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let available: HashSet<_> = accounts.iter().map(String::as_str).collect();
    let schedule = forecast::scheduled_items(
        conn,
        today,
        &through.to_string(),
        forecast::ScheduleScope::Purchase(&available),
    )?;
    let actuals = series::paid(conn, now)?;
    let mut account_of = conn.prepare("SELECT account_id FROM transactions WHERE id = ?1")?;
    let mut reviews = Vec::new();
    for sub in upcoming {
        let Some(last) = sub.payment_ids.last() else {
            continue;
        };
        let account: String = account_of.query_row([last], |row| row.get(0))?;
        let date = time::parse_date(&sub.next_date)?;
        let (scheduled, similar) = series::calendar_match(sub, &account, date, &schedule)?;
        let actual = series::actual_match(sub, &account, date, &actuals);
        let mut review = CalendarReview {
            payment_id: last.clone(),
            status: RepeatStatus::Missing,
            date: sub.next_date.clone(),
            repeat_source: None,
            plan: None,
        };
        if actual.is_some_and(|p| p.date == date && p.payment.amount == sub.amount) {
            review.status = RepeatStatus::Paid;
        } else if scheduled {
            review.status = RepeatStatus::Scheduled;
        } else if let Some(other) = actual.map(|a| &a.payment).or(similar.as_ref()) {
            review.status = RepeatStatus::Similar;
            review.date.clone_from(&other.date);
        } else {
            match reminders::get_repeat_plan(conn, last, now.and_time(NaiveTime::MIN)) {
                Ok(Some(plan)) => {
                    // Связь с исходной операцией сохраняется и у завершённой
                    // или выключенной серии. В таком случае платежа в плане нет.
                    if plan.active
                        && plan
                            .next_at
                            .as_deref()
                            .is_some_and(|at| at.starts_with(&sub.next_date))
                    {
                        review.status = RepeatStatus::Linked;
                    }
                    review.plan = Some(LinkedPlan {
                        id: plan.id,
                        active: plan.active,
                        next_at: plan.next_at,
                    });
                }
                Ok(None) if date > now && matches!(sub.period.as_str(), "week" | "month") => {
                    review.repeat_source = Some(last.clone());
                    for later in series::dates(sub, today, &review_until)?
                        .into_iter()
                        .skip(1)
                    {
                        let (planned, similar) =
                            series::calendar_match(sub, &account, later, &schedule)?;
                        if planned || similar.is_some() {
                            review.repeat_source = None;
                            break;
                        }
                    }
                }
                Ok(None) | Err(Error::Validation(_)) => {}
                Err(e) => return Err(e),
            }
        }
        reviews.push(review);
    }
    Ok(reviews)
}
