//! Рекомендация для одной позиции. Прочие покупки уже внесены в расписание.

use serde::Serialize;

use super::{project, transfers, Charge, Gap, Timeline};
use crate::Result;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Advice {
    pub max_price: i64,
    pub limiting_date: String,
    pub affordable_date: Option<String>,
    pub existing_gap: Option<Gap>,
    pub gap_account_id: Option<String>,
}

pub(super) fn suggest(
    trial: &Timeline,
    selected: &Charge,
    credits: &transfers::Credits,
) -> Result<Option<Advice>> {
    let plan = &trial.book.forecast;
    if plan.incomplete() {
        return Ok(None);
    }
    let index = plan
        .accounts
        .iter()
        .position(|a| a.id == selected.account_id)
        .expect("карта покупки проверена");
    let super::Projection {
        full: total,
        mut cards,
        ..
    } = project(trial, None)?;
    if !credits.is_empty() {
        cards = transfers::reliable_balances(plan, &cards, credits, Some(index))?.0;
    }

    // Удаление позиции не поможет при нехватке на любом счёте, даже если
    // общая сумма положительна. Указываем первый такой день и валюту счёта.
    let gap = cards
        .iter()
        .enumerate()
        .filter_map(|(i, card)| card.gap().map(|gap| (Some(&plan.accounts[i].id), gap)))
        .chain(total.first_gap.map(|gap| (None, gap)))
        .min_by(|a, b| a.1.date.cmp(&b.1.date));
    if let Some((id, gap)) = gap {
        return Ok(Some(Advice {
            max_price: 0,
            limiting_date: gap.date.clone(),
            affordable_date: None,
            existing_gap: Some(gap),
            gap_account_id: id.cloned(),
        }));
    }

    // Покупка уменьшает все дальнейшие остатки на одну и ту же сумму.
    // Идём от конца срока, сохраняя минимум и первую дату его достижения.
    // Для общей суммы available уже содержит минимум до конца срока.
    let card = &cards[index];
    let mut max_price = i64::MAX;
    let mut limiting_date = &selected.date;
    let mut affordable_date = None;
    for (day, all) in card.days.iter().zip(&total.days).rev() {
        if day.date < selected.date {
            break;
        }
        let ceiling = day.spendable.min(all.available);
        if ceiling < max_price || (day.spendable == max_price && ceiling == max_price) {
            max_price = ceiling;
            limiting_date = &day.date;
        }
        if max_price >= selected.amount {
            affordable_date = Some(day.date.clone());
        }
    }
    Ok(Some(Advice {
        max_price,
        limiting_date: limiting_date.clone(),
        affordable_date,
        existing_gap: None,
        gap_account_id: None,
    }))
}
