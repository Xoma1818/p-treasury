//! Поступления учитываются со своей даты. С каждого источника можно взять
//! не больше минимума свободных денег от даты перевода до конца расчёта.

use std::collections::HashMap;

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

/// Сначала снимаем все ожидаемые входящие переводы. Засчитываем их по
/// цепочке, только когда у отправителя уже достаточно денег с учётом
/// обязательств. Непокрытый перевод не появляется у получателя и позже.
pub(super) fn reliable_balances(
    forecast: &AccountForecast,
    cards: &[Series],
    credits: &Credits,
    purchasing: Option<usize>,
) -> Result<(Vec<Series>, bool)> {
    let ids: HashMap<_, _> = forecast
        .accounts
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id.as_str(), i))
        .collect();
    let mut held = vec![0i128; cards.len()];
    let mut results: Vec<_> = cards.iter().map(|_| Vec::new()).collect();
    let mut blocked = false;
    for (day, row) in cards[0].days.iter().enumerate() {
        let mut pending = Vec::new();
        let start = held.clone();
        let mut purchase_limit = None;
        if let Some(transfers) = credits.get(&row.date) {
            for (sender, receivers) in transfers {
                for (id, amount) in receivers {
                    if let Some(&j) = ids.get(id.as_str()) {
                        held[j] += i128::from(*amount);
                        if let Some(&i) = ids.get(sender.as_str()) {
                            pending.push((i, j, *amount));
                        }
                    }
                }
            }
            // Сначала зачисляем всё, что не зависит от переводов с карты
            // покупки. При цикле А → Б → А на А должна остаться сумма,
            // позволяющая запустить первый перевод без денег от Б.
            let mut defer = purchasing;
            loop {
                let before = pending.len();
                pending.retain(|&(i, j, amount)| {
                    if Some(i) == defer || i128::from(cards[i].days[day].free) < held[i] {
                        return true;
                    }
                    held[j] -= i128::from(amount);
                    false
                });
                if before == pending.len() {
                    if let Some(i) = defer.take() {
                        if pending.iter().any(|&(from, _, _)| from == i) {
                            purchase_limit =
                                Some(exact(i128::from(cards[i].days[day].free) - held[i])?);
                            continue;
                        }
                    }
                    break;
                }
            }
        }
        for (i, card) in cards.iter().enumerate() {
            let d = &card.days[day];
            let free = exact(i128::from(d.free) - held[i])?;
            blocked |= held[i] > 0;
            let mut spendable = exact(i128::from(d.spendable) - start[i])?.min(free);
            if purchasing == Some(i) {
                spendable = spendable.min(purchase_limit.unwrap_or(spendable));
            }
            results[i].push(super::DayBalance {
                date: d.date.clone(),
                free,
                closing: exact(i128::from(d.closing) - held[i])?,
                spendable,
            });
        }
    }
    Ok((results.into_iter().map(Series::new).collect(), blocked))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPlan {
    pub target_account_id: String,
    pub needed: i64,
    pub blocked_credits: bool,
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
    if accounts.is_empty() || forecast.incomplete() {
        return Ok(None);
    }
    let adjusted;
    let (cards, blocked_credits) = if credits.is_empty() {
        (cards, false)
    } else {
        adjusted = reliable_balances(forecast, cards, credits, None)?;
        (adjusted.0.as_slice(), adjusted.1)
    };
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
        for &i in &sources {
            let donor = &cards[i];
            let source = &donor.days[day];
            let amount = missing.min(donor.available[day] - sent[i]);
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
        blocked_credits,
        uncovered,
        uncovered_date,
        steps,
        target_closing: exact(i128::from(closing.closing) + i128::from(received))?,
        target_free: exact(i128::from(closing.free) + i128::from(received))?,
    }))
}
