//! Временный сценарий темпа. Одиночная покупка и разделённый чек выбираются
//! целиком, суммы возвратов пересчитаны по курсу на дату каждого зачисления.
use super::{exact, Pace, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Receipt {
    pub date: String,
    pub account: String,
    pub title: String,
    pub paid: i128,
    pub returned: i128,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub id: String,
    pub date: String,
    pub account: String,
    pub title: String,
    pub amount: i64,
    pub returned: i64,
    pub suggested: bool,
}

#[derive(Serialize, Debug)]
pub struct Comparison {
    pub pace: Option<Pace>,
    pub reason: Option<&'static str>,
    pub removed: i64,
}

pub(super) fn candidates(receipts: BTreeMap<String, Receipt>) -> Result<Vec<Candidate>> {
    let mut list = Vec::new();
    for (id, r) in receipts {
        // Возврат по покупке до начала периода снижает исходный темп.
        // Самостоятельно исключить его как покупку нельзя.
        if r.paid <= r.returned {
            continue;
        }
        list.push(Candidate {
            id,
            date: r.date,
            account: r.account,
            title: r.title,
            amount: exact(r.paid - r.returned)?,
            returned: exact(r.returned)?,
            suggested: false,
        });
    }
    list.sort_unstable_by(|a, b| {
        b.amount
            .cmp(&a.amount)
            .then_with(|| b.date.cmp(&a.date))
            .then_with(|| a.id.cmp(&b.id))
    });
    if !list.is_empty() {
        // Удваиваем сравниваемые суммы, чтобы не округлять половину копейки.
        let n = list.len();
        let twice_median = i128::from(list[n / 2].amount) + i128::from(list[(n - 1) / 2].amount);
        for item in &mut list {
            item.suggested = i128::from(item.amount) * 2 > 3 * twice_median;
        }
    }
    Ok(list)
}

pub(super) fn compare(
    candidates: &[Candidate],
    selected: &BTreeSet<&str>,
    days: usize,
    sum: i128,
    project: impl FnOnce(i128) -> Result<Pace>,
) -> Result<Comparison> {
    let mut removed = 0i128;
    let mut matches = 0;
    for receipt in candidates
        .iter()
        .filter(|r| selected.contains(r.id.as_str()))
    {
        removed += i128::from(receipt.amount);
        matches += 1;
    }
    let reason = if matches != selected.len() {
        Some("Список покупок изменился. Сбросьте выбор и отметьте чеки заново.")
    } else if days < 4 || removed >= sum {
        Some("Для сравнения оставьте покупки хотя бы в четырёх разных днях и положительную сумму трат.")
    } else {
        None
    };
    Ok(Comparison {
        pace: if reason.is_none() {
            Some(project(sum - removed)?)
        } else {
            None
        },
        reason,
        removed: exact(removed)?,
    })
}
