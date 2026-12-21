//! Поступления учитываются со своей даты. С каждого источника можно взять
//! не больше минимума свободных денег от даты перевода до конца расчёта.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::{exact, AccountForecast, Series};
use crate::{error::invalid, forecast::ScheduledItem, Result};

// Дата → отправитель → получатели и суммы в валюте каждого получателя.
pub(super) type Credits = HashMap<String, HashMap<String, Vec<(String, i64)>>>;

pub(super) fn credits(schedule: &[ScheduledItem]) -> Credits {
    let mut result = Credits::new();
    for item in schedule {
        if let (Some(source), Some(credit)) = (&item.account_id, &item.credit) {
            result
                .entry(item.date.clone())
                .or_default()
                .entry(source.clone())
                .or_default()
                .push((credit.account_id.clone(), credit.amount));
        }
    }
    result
}

/// Деньги должны дойти до получателя до того, как он сможет отправить
/// свой перевод. Исключаем и возврат через цепочку карт в тот же день.
fn dependent_credits<'a>(
    credits: &'a Credits,
    date: &str,
    target: &'a str,
) -> HashMap<&'a str, i128> {
    let mut amounts = HashMap::new();
    let Some(transfers) = credits.get(date) else {
        return amounts;
    };
    let mut seen = HashSet::new();
    let mut pending = vec![target];
    while let Some(source) = pending.pop() {
        if !seen.insert(source) {
            continue;
        }
        for (destination, amount) in transfers.get(source).into_iter().flatten() {
            *amounts.entry(destination.as_str()).or_default() += i128::from(*amount);
            pending.push(destination.as_str());
        }
    }
    amounts
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPlan {
    pub target_account_id: String,
    pub needed: i64,
    pub uncovered: i64,
    pub uncovered_date: Option<String>,
    pub steps: Vec<Step>,
    pub target_closing: i64,
    pub target_free: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub date: String,
    pub source_account_id: String,
    pub amount: i64,
    /// Остаток к концу дня после всех предложенных на этот день переводов.
    pub source_closing: i64,
    pub source_free: i64,
    pub target_closing: i64,
    pub target_free: i64,
}

pub(super) fn plan(
    forecast: &AccountForecast,
    cards: &[Series],
    credits: &Credits,
    requested: Option<&str>,
) -> Result<Option<TransferPlan>> {
    let accounts = &forecast.accounts;
    let index = if let Some(id) = requested {
        let Some(i) = accounts.iter().position(|a| a.id == id && a.open) else {
            return invalid("Выберите открытый счёт для пополнения");
        };
        i
    } else {
        let Some((i, _)) = cards
            .iter()
            .enumerate()
            .filter_map(|(i, card)| card.gap().map(|gap| (i, gap.date)))
            .min_by(|a, b| a.1.cmp(&b.1))
        else {
            return Ok(None);
        };
        i
    };
    if forecast.incomplete() {
        return Ok(None);
    }
    let target = &cards[index];
    let sources: Vec<_> = accounts
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            *i != index
                && a.open
                && a.currency_code == accounts[index].currency_code
                && cards[*i].gap().is_none()
        })
        .map(|(i, _)| i)
        .collect();
    let mut sent = vec![0i64; cards.len()];
    let mut received = 0;
    let mut uncovered = 0;
    let mut uncovered_date = None;
    let mut steps = Vec::new();
    for (day, balance) in target.days.iter().enumerate() {
        // Недостающую часть предыдущего дня уже придётся найти отдельно.
        // Более поздний перевод не может задним числом закрыть ту нехватку.
        let mut missing = (-balance.spendable - received - uncovered).max(0);
        if missing == 0 {
            continue;
        }
        let start = steps.len();
        let dependent = dependent_credits(credits, &balance.date, &accounts[index].id);
        for &i in &sources {
            let donor = &cards[i];
            let source = &donor.days[day];
            // Лимит по будущим обязательствам и реально доступные деньги
            // до встречного перевода проверяем независимо.
            let incoming = dependent
                .get(accounts[i].id.as_str())
                .copied()
                .unwrap_or_default();
            let independent = exact((i128::from(source.free) - incoming).max(0))?;
            let amount = missing.min(donor.available[day].min(independent) - sent[i]);
            if amount <= 0 {
                continue;
            }
            sent[i] += amount;
            received += amount;
            missing -= amount;
            steps.push(Step {
                date: balance.date.clone(),
                source_account_id: accounts[i].id.clone(),
                amount,
                source_closing: source.closing - sent[i],
                source_free: source.free - sent[i],
                target_closing: 0,
                target_free: 0,
            });
            if missing == 0 {
                break;
            }
        }
        for step in &mut steps[start..] {
            step.target_closing = exact(i128::from(balance.closing) + i128::from(received))?;
            step.target_free = exact(i128::from(balance.free) + i128::from(received))?;
        }
        if missing > 0 {
            uncovered_date.get_or_insert_with(|| balance.date.clone());
            uncovered += missing;
        }
    }
    let closing = target.days.last().expect("в прогнозе есть сегодня");
    Ok(Some(TransferPlan {
        target_account_id: accounts[index].id.clone(),
        needed: received + uncovered,
        uncovered,
        uncovered_date,
        steps,
        target_closing: exact(i128::from(closing.closing) + i128::from(received))?,
        target_free: exact(i128::from(closing.free) + i128::from(received))?,
    }))
}
