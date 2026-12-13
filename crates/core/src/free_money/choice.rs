//! Покупка сейчас, при желании после перевода. Расписание и остатки общие
//! для вариантов. Возможные списания не меняют исходный план.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use super::by_account::{Book, Projection, Schedule};
use super::{purchase::exact, series, TransferTrial};
use crate::{error::invalid, forecast::ScheduledItem, Result};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseOptions {
    /// При отсутствии подходящей карты можно проверить общий остаток.
    pub account_id: Option<String>,
    pub transfer: Option<TransferTrial>,
    /// Идентификаторы конкретных ожидаемых списаний. Суммы читает ядро.
    #[serde(default)]
    pub include_series: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseChoice {
    pub account_id: Option<String>,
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

pub(super) struct Totals {
    pub total: Schedule,
    pub reserved: i128,
    pub baseline: Projection,
    pub after: Projection,
    pub price: i128,
    pub days: i64,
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

fn project(book: &Book, opts: &PurchaseOptions, totals: &Totals) -> Result<Scenario> {
    let plan = &book.forecast;
    let mut accounts = Vec::new();
    let mut alternatives = Vec::new();
    let mut sources = Vec::new();
    for a in &plan.accounts {
        let days = &book.schedules[&a.id];
        let start = i128::from(a.before.start);
        let reserve = i128::from(a.reserved);
        let before = days.project(&plan.today, start, reserve)?;
        let mut delta = if Some(&a.id) == opts.account_id.as_ref() {
            -totals.price
        } else {
            0
        };
        if let Some(t) = &opts.transfer {
            if a.id == t.from_account_id {
                delta -= i128::from(t.amount);
            } else if a.id == t.to_account_id {
                delta += i128::from(t.amount);
            }
        }
        let after = days.project(&plan.today, start + delta, reserve)?;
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
        totals.after.needed == 0
            && plan.unassigned.is_empty()
            && plan.missing_rates.is_empty()
            && plan
                .accounts
                .iter()
                .all(|a| a.open && !a.reconciliation_stale)
            && accounts
                .iter()
                .all(|line| Some(&line.id) == opts.account_id.as_ref() || line.before.needed == 0)
    }) {
        for (a, line) in plan.accounts.iter().zip(&accounts) {
            if a.id == target.id || a.currency_code != plan.base_currency {
                continue;
            }
            if a.can_pay
                && target.before.needed == 0
                && i128::from(line.before.available) >= totals.price
            {
                alternatives.push(a.id.clone());
            }
            if opts.transfer.is_none()
                && target.after.needed > 0
                && line.before.available >= target.after.needed
            {
                sources.push(a.id.clone());
            }
        }
    }
    Ok(Scenario {
        before: totals.baseline.clone(),
        after: totals.after.clone(),
        after_per_day: totals.after.free_closing.max(0) / totals.days,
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
    mut totals: Totals,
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
        totals.after = totals
            .total
            .project(today, start - totals.price, totals.reserved)?;
        Some(project(book, opts, &totals)?)
    };
    Ok(PurchaseChoice {
        account_id: opts.account_id.clone(),
        transfer: opts.transfer.clone(),
        possible,
        included: opts.include_series.clone(),
        planned,
        with_series,
    })
}
