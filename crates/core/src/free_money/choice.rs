//! Покупка в выбранный день, при желании после перевода сегодня. Расписание и остатки общие
//! для вариантов. Возможные списания не меняют исходный план.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use super::by_account::{Book, Projection, Schedule};
use super::{
    purchase::{exact, DailyImpact},
    series, FreeMoney, TransferTrial,
};
use crate::{error::invalid, forecast::ScheduledItem, Result};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseOptions {
    /// При отсутствии подходящей карты можно проверить общий остаток.
    pub account_id: Option<String>,
    /// Включая сегодня, но до даты зарплаты либо конца расчётного периода.
    pub purchase_date: Option<String>,
    pub transfer: Option<TransferTrial>,
    /// Идентификаторы конкретных ожидаемых списаний. Суммы читает ядро.
    #[serde(default)]
    pub include_series: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseChoice {
    pub account_id: Option<String>,
    pub purchase_date: String,
    pub transfer: Option<TransferTrial>,
    pub possible: Vec<series::Possible>,
    pub included: Vec<String>,
    pub planned: Scenario,
    pub with_series: Option<Scenario>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scenario {
    pub before: Projection,
    pub after: Projection,
    pub after_per_day: i64,
    pub daily_impact: Option<DailyImpact>,
    /// Ближайшая дата с сегодняшнего дня во всём исходном горизонте.
    pub earliest_date: Option<String>,
    pub date_incomplete: bool,
    pub accounts: Vec<Line>,
    /// Варианты без перевода и источники, которые покрывают весь дефицит
    /// без риска на других счетах, даже с будущими резервами.
    pub alternatives: Vec<String>,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub id: String,
    pub before: Projection,
    pub after: Projection,
}

pub(super) struct Totals<'a> {
    pub purchase_date: String,
    pub total: Schedule,
    pub reserved: i128,
    pub baseline: Projection,
    pub after: Projection,
    pub price: i128,
    pub free: &'a FreeMoney,
    pub spent: Option<i64>,
    pub daily_impact: Option<DailyImpact>,
}

fn validate(book: &Book, opts: &PurchaseOptions) -> Result<()> {
    let plan = &book.forecast;
    if let Some(id) = &opts.account_id {
        if !plan.accounts.iter().any(|a| a.id == *id && a.can_pay) {
            return invalid("Выберите открытую дебетовую карту в основной валюте из прогноза");
        }
    }
    if let Some(t) = &opts.transfer {
        exact(t.amount.into())?;
        if Some(&t.to_account_id) != opts.account_id.as_ref()
            || t.amount <= 0
            || t.from_account_id == t.to_account_id
            || t.currency_code != plan.base_currency
            || !plan
                .accounts
                .iter()
                .any(|a| a.id == t.from_account_id && a.open && a.currency_code == t.currency_code)
        {
            return invalid(
                "Примерьте перевод с другого открытого счёта в той же валюте на карту покупки",
            );
        }
    }
    Ok(())
}

fn project(book: &Book, opts: &PurchaseOptions, totals: &Totals<'_>) -> Result<Scenario> {
    let plan = &book.forecast;
    let date_incomplete = plan.incomplete();
    let mut earliest_date = if date_incomplete {
        None
    } else {
        totals.total.earliest(
            &plan.today,
            &plan.until,
            i128::from(totals.baseline.start),
            totals.reserved,
            totals.price,
        )?
    };
    let mut accounts = Vec::new();
    let mut alternatives = Vec::new();
    let mut sources = Vec::new();
    for a in &plan.accounts {
        let days = &book.schedules[&a.id];
        let start = i128::from(a.before.start);
        let reserve = i128::from(a.reserved);
        let before = days.project(&plan.today, start, reserve)?;
        let mut transferred = start;
        if let Some(t) = &opts.transfer {
            if a.id == t.from_account_id {
                transferred -= i128::from(t.amount);
            } else if a.id == t.to_account_id {
                transferred += i128::from(t.amount);
            }
        }
        let after = if Some(&a.id) == opts.account_id.as_ref() {
            // Перенос покупки на более позднюю дату не уменьшает минимумы.
            // Берём позднюю из двух границ — общей и на карте оплаты.
            if let Some(first) = earliest_date.take() {
                earliest_date = days
                    .earliest(&plan.today, &plan.until, transferred, reserve, totals.price)?
                    .map(|day| day.max(first));
            }
            days.with_purchase(
                &plan.today,
                transferred,
                reserve,
                &totals.purchase_date,
                totals.price,
            )?
        } else {
            let other = days.project(&plan.today, transferred, reserve)?;
            if other.transfer_needed > 0 {
                earliest_date = None;
            }
            other
        };
        accounts.push(Line {
            id: a.id.clone(),
            before,
            after,
        });
    }
    let target = accounts
        .iter()
        .find(|line| Some(&line.id) == opts.account_id.as_ref());
    if let Some(target) = target.filter(|_| {
        totals.after.transfer_needed == 0
            && !date_incomplete
            && accounts.iter().all(|line| {
                Some(&line.id) == opts.account_id.as_ref() || line.before.transfer_needed == 0
            })
    }) {
        for (a, line) in plan.accounts.iter().zip(&accounts) {
            if a.id == target.id || a.currency_code != plan.base_currency {
                continue;
            }
            if a.can_pay
                && target.before.transfer_needed == 0
                && book.schedules[&a.id]
                    .earliest(
                        &plan.today,
                        &plan.until,
                        i128::from(line.before.start),
                        i128::from(a.reserved),
                        totals.price,
                    )?
                    .is_some_and(|date| date <= totals.purchase_date)
            {
                alternatives.push(a.id.clone());
            }
            if opts.transfer.is_none()
                && target.after.transfer_needed > 0
                && line.before.available >= target.after.transfer_needed
            {
                sources.push(a.id.clone());
            }
        }
    }
    Ok(Scenario {
        earliest_date,
        date_incomplete,
        before: totals.baseline.clone(),
        after: totals.after.clone(),
        after_per_day: totals.after.free_closing.max(0) / totals.free.days,
        daily_impact: totals.daily_impact.clone(),
        accounts,
        alternatives,
        sources,
    })
}

pub(super) fn compare(
    conn: &Connection,
    opts: &PurchaseOptions,
    book: &mut Book,
    schedule: &[ScheduledItem],
    mut totals: Totals<'_>,
) -> Result<PurchaseChoice> {
    validate(book, opts)?;
    let possible = series::find(conn, &book.forecast, schedule)?;
    let planned = project(book, opts, &totals)?;
    let with_series = if opts.include_series.is_empty() {
        None
    } else {
        let mut requested: HashSet<_> = opts.include_series.iter().collect();
        if requested.len() != opts.include_series.len() {
            return invalid("Одно списание выбрано дважды");
        }
        for s in &possible {
            if s.scheduled || s.paid_on.is_some() || !requested.remove(&s.id) {
                continue;
            }
            let Some(amount) = s.base_amount else {
                return invalid("Добавьте курс для возможного списания и повторите проверку");
            };
            let Some(days) = book.schedules.get_mut(&s.account_id) else {
                return invalid("Счёт списания недоступен. Обновите прогноз");
            };
            days.add(&s.date, &s.payee, -s.amount)?;
            totals.total.add(&s.date, &s.payee, -amount)?;
        }
        if !requested.is_empty() {
            return invalid("Расписание или история платежей изменились. Проверьте покупку заново");
        }
        let start = i128::from(totals.baseline.start);
        let today = &book.forecast.today;
        totals.baseline = totals.total.project(today, start, totals.reserved)?;
        totals.after = totals.total.with_purchase(
            today,
            start,
            totals.reserved,
            &totals.purchase_date,
            totals.price,
        )?;
        if let Some(spent) = totals.spent {
            let daily = totals
                .total
                .daily_budget(totals.free, totals.reserved, spent)?;
            totals.daily_impact = Some(daily.impact(
                today,
                &totals.purchase_date,
                totals.price,
                totals.after.pending_gap,
            )?);
        }
        Some(project(book, opts, &totals)?)
    };
    Ok(PurchaseChoice {
        purchase_date: totals.purchase_date,
        account_id: opts.account_id.clone(),
        transfer: opts.transfer.clone(),
        possible,
        included: opts.include_series.clone(),
        planned,
        with_series,
    })
}
