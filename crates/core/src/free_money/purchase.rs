//! На Главной горизонт задаёт только зарплата. Сценарий покупки ничего не
//! сохраняет и использует один набор остатков и будущих платежей для сравнения.

use rusqlite::Connection;
use serde::Serialize;

use super::{
    after_month, by_account, choice, salary, summarize, AccountForecast, DailyPlan, FreeMoney,
    Horizon, Plan, PurchaseOptions, TransferTrial,
};
use crate::error::invalid;
use crate::forecast::Item;
use crate::Result;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchasePreview {
    pub before: FreeMoney,
    /// Общий минимум до конца срока с вычетом резервов, до пробной покупки.
    /// На конкретной карте может быть доступно меньше этой суммы.
    pub today_available: Option<i64>,
    /// Равномерные ежедневные траты в исходном плане до примерки покупки.
    pub daily_plan: Option<DailyPlan>,
    pub daily_impact: Option<DailyImpact>,
    pub account_forecast: AccountForecast,
    pub choice: Option<choice::PurchaseChoice>,
    /// Название сохраняется даже без курса зарплаты. Сама зарплата не входит в итог.
    pub salary_title: Option<String>,
    pub inflows: Vec<Item>,
    pub amount: Option<i64>,
    pub after_free: i64,
    pub after_per_day: i64,
    /// Максимальная нехватка денег за период и первая дата этого минимума.
    pub shortfall: i64,
    pub shortfall_date: Option<String>,
    pub before_shortfall: i64,
    pub before_shortfall_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyImpact {
    pub remaining_before: i64,
    pub remaining_after: i64,
    pub excess_before: i64,
    pub excess_after: i64,
    pub tomorrow_before: Option<i64>,
    pub tomorrow_after: Option<i64>,
    /// Возможная нехватка на сегодняшние платежи до прихода ожидаемых денег.
    pub pending_gap: i64,
}

impl DailyPlan {
    /// Сегодняшняя покупка расходует уже известный ориентир. Будущая
    /// уменьшает доступный бюджет только начиная с даты покупки.
    /// Со следующего дня распределяем то, что останется, если сегодня
    /// больше не покупать. День зарплаты в free_by_day не входит.
    pub(super) fn impact(
        &self,
        today: &str,
        purchase_date: &str,
        price: i128,
    ) -> Result<DailyImpact> {
        let offset = (crate::time::parse_date(purchase_date)? - crate::time::parse_date(today)?)
            .num_days() as usize;
        let spent = i128::from(self.spent);
        let cap = i128::from(self.amount);
        let mut after = cap;
        let today_price = if offset == 0 { price } else { 0 };
        let mut tomorrow_before = None;
        let mut tomorrow_after = None;
        for (i, &free) in self.free_by_day.iter().enumerate().skip(1) {
            let balance = i128::from(free);
            let net = if i >= offset {
                balance - price
            } else {
                balance
            };
            if offset > 0 && i >= offset {
                after = after.min((net + spent).max(0) / (i as i128 + 1));
            }
            let per_day = |amount: i128| amount.max(0) / i as i128;
            tomorrow_before = Some(per_day(balance).min(tomorrow_before.unwrap_or(i128::MAX)));
            tomorrow_after = Some(per_day(net).min(tomorrow_after.unwrap_or(i128::MAX)));
        }
        let available = after - spent - today_price;
        let pending_gap = if self
            .free_by_day
            .first()
            .is_some_and(|end| *end > self.before_inflows)
        {
            exact((today_price - i128::from(self.before_inflows)).max(0))?
        } else {
            0
        };
        Ok(DailyImpact {
            remaining_before: self.remaining,
            remaining_after: exact(available.max(0))?,
            excess_before: exact((spent - cap).max(0))?,
            excess_after: exact((-available).max(0))?,
            tomorrow_before: tomorrow_before.map(exact).transpose()?,
            tomorrow_after: tomorrow_after.map(exact).transpose()?,
            pending_gap,
        })
    }
}

// Суммы уходят через JSON в Number. Проверяем также разность двух допустимых сумм.
const MAX_EXACT: i128 = (1 << 53) - 1;

pub(super) fn exact(value: i128) -> Result<i64> {
    if !(-MAX_EXACT..=MAX_EXACT).contains(&value) {
        return invalid("Сумма слишком велика для точного расчёта");
    }
    Ok(value as i64)
}

/// Без цены — обычная карточка Главной. При вводе цены клиент подтверждает
/// валюту, в минимальных единицах которой введено число.
pub fn preview_purchase(
    conn: &Connection,
    today: &str,
    amount: Option<i64>,
    base_currency: Option<&str>,
) -> Result<PurchasePreview> {
    preview_card_purchase(conn, today, amount, base_currency, None)
}

/// Выбор карты и перевод существуют только в этом расчёте. История и
/// расписания читаются из одного снимка даже при параллельном импорте.
pub fn preview_card_purchase(
    conn: &Connection,
    today: &str,
    amount: Option<i64>,
    base_currency: Option<&str>,
    options: Option<&PurchaseOptions>,
) -> Result<PurchasePreview> {
    let tx = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let result = evaluate(conn, today, amount, base_currency, options, None)?;
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(result)
}

/// Та же выборка, что на Главной. Перевод только для расчёта, без проводок.
pub fn account_forecast(
    conn: &Connection,
    today: &str,
    trial: Option<&TransferTrial>,
) -> Result<AccountForecast> {
    Ok(evaluate(conn, today, None, None, None, trial)?.account_forecast)
}

fn evaluate(
    conn: &Connection,
    today: &str,
    amount: Option<i64>,
    base_currency: Option<&str>,
    options: Option<&PurchaseOptions>,
    trial: Option<&TransferTrial>,
) -> Result<PurchasePreview> {
    let mut plan = Plan::new(conn, today, Horizon::Salary)?;
    if amount.is_some_and(|value| value <= 0) || (amount.is_none() && options.is_some()) {
        return invalid("Введите цену покупки больше нуля");
    }
    if (amount.is_some() || base_currency.is_some()) && base_currency != Some(plan.base.as_str()) {
        return invalid("Проверьте основную валюту и введите цену заново");
    }
    let price = i128::from(amount.unwrap_or_default());
    exact(price)?;
    let (mut schedule, salary) = salary::schedule(conn, &plan)?;
    let (until, salary_title, income) = match salary {
        Some(item) => {
            let date = item.date.clone();
            let title = item.title.clone();
            let converted = item.convert(conn, &plan.base, today, &mut plan.missing)?;
            (date, Some(title), converted)
        }
        None => (after_month(conn, today)?, None, None),
    };
    let purchase_date = options
        .and_then(|opts| opts.purchase_date.as_deref())
        .unwrap_or(today);
    if purchase_date < today
        || purchase_date >= until.as_str()
        || !crate::time::parse_date(purchase_date).is_ok_and(|d| d.to_string() == purchase_date)
    {
        return invalid("Выберите дату покупки в пределах расчёта");
    }
    let mut items = Vec::new();
    schedule.truncate(schedule.partition_point(|i| i.date < until));
    for entry in &schedule {
        if let Some(item) = entry.convert(conn, &plan.base, today, &mut plan.missing)? {
            items.push(item);
        }
    }
    let summary = summarize(conn, plan, until, income, items)?;
    let before = summary.free;
    let inflows = summary.inflows;
    for value in [
        before.liquid,
        before.inflow_total,
        before.payments_total,
        before.reserved_total,
        before.free,
        before.income.as_ref().map_or(0, |i| i.amount),
    ] {
        exact(i128::from(value))?;
    }

    let total = by_account::Schedule::total(&before, &inflows, &summary.reserve_changes)?;
    let reserved = summary
        .reserve_changes
        .get(today)
        .copied()
        .unwrap_or_default();
    let baseline = total.project(today, i128::from(before.liquid), reserved)?;
    let after = total.with_purchase(
        today,
        i128::from(before.liquid),
        reserved,
        purchase_date,
        price,
    )?;
    let mut book = by_account::calculate(conn, &before, summary.snapshots, &schedule, trial)?;
    let today_available = (!book.forecast.incomplete()).then_some(baseline.available);
    let daily_plan = total.daily_plan(conn, &before, reserved, &book.forecast)?;
    let daily_impact = daily_plan
        .as_ref()
        .filter(|_| amount.is_some())
        .map(|day| day.impact(today, purchase_date, price))
        .transpose()?;
    let choice = options
        .map(|opts| {
            choice::compare(
                conn,
                opts,
                &mut book,
                &schedule,
                choice::Totals {
                    purchase_date: purchase_date.into(),
                    total,
                    reserved,
                    baseline: baseline.clone(),
                    after: after.clone(),
                    price,
                    free: &before,
                    spent: daily_plan.as_ref().map(|plan| plan.spent),
                    daily_impact: daily_impact.clone(),
                },
            )
        })
        .transpose()?;
    let after_free = after.free_closing;
    Ok(PurchasePreview {
        amount,
        salary_title,
        today_available,
        daily_plan,
        daily_impact,
        account_forecast: book.forecast,
        choice,
        after_free,
        after_per_day: after_free.max(0) / before.days,
        shortfall: after.needed,
        shortfall_date: (after.needed > 0).then_some(after.free_minimum_date),
        before_shortfall: baseline.needed,
        before_shortfall_date: (baseline.needed > 0).then_some(baseline.free_minimum_date),
        before,
        inflows,
    })
}
