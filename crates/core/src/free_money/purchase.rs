//! На Главной горизонт задаёт только зарплата. Сценарий покупки ничего не
//! сохраняет и использует один набор остатков и будущих платежей для сравнения.

use rusqlite::Connection;
use serde::Serialize;

use super::{
    after_month, by_account, choice, salary, summarize, AccountForecast, DailyPlan, FreeMoney,
    Horizon, Plan, PurchaseOptions, TransferTrial,
};
use crate::error::invalid;
use crate::forecast::{Item, ScheduledItem};
use crate::Result;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchasePreview {
    pub before: FreeMoney,
    /// Общий минимум с вычетом резервов и сегодняшних платежей до зачислений.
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
    /// Возможная нехватка на сегодняшние платежи до прихода ожидаемых денег.
    pub pending_gap: i64,
}

impl DailyPlan {
    /// Сравниваем только траты сегодняшнего дня с исходным ориентиром.
    /// Будущую покупку учитываем в прогнозе платежей в выбранную дату.
    pub(super) fn impact(
        &self,
        today: &str,
        purchase_date: &str,
        price: i128,
        pending_gap: i64,
    ) -> Result<DailyImpact> {
        let spent = i128::from(self.spent);
        let cap = i128::from(self.amount);
        let today_price = if purchase_date == today { price } else { 0 };
        let available = cap - spent - today_price;
        Ok(DailyImpact {
            remaining_before: self.remaining,
            remaining_after: exact(available.max(0))?,
            excess_before: exact((spent - cap).max(0))?,
            excess_after: exact((-available).max(0))?,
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

pub(super) struct Timeline {
    pub free: FreeMoney,
    pub inflows: Vec<Item>,
    pub total: by_account::Schedule,
    pub reserved: i128,
    pub book: by_account::Book,
}

/// Срок, валюты, резервы и движения общие для Главной, корзины и перевода.
pub(super) fn before_salary(
    conn: &Connection,
    mut plan: Plan<'_>,
    trial: Option<&TransferTrial>,
) -> Result<(Timeline, Vec<ScheduledItem>, Option<String>)> {
    let today = plan.today;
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
    schedule.truncate(schedule.partition_point(|i| i.date < until));
    let timeline = timeline(conn, plan, until, income, &schedule, trial)?;
    Ok((timeline, schedule, salary_title))
}

pub(super) fn timeline(
    conn: &Connection,
    mut plan: Plan<'_>,
    until: String,
    income: Option<Item>,
    schedule: &[ScheduledItem],
    trial: Option<&TransferTrial>,
) -> Result<Timeline> {
    let today = plan.today;
    let mut items = Vec::new();
    for entry in schedule {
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
    let book = by_account::calculate(conn, &before, summary.snapshots, schedule, trial)?;
    Ok(Timeline {
        free: before,
        inflows,
        total,
        reserved,
        book,
    })
}

fn evaluate(
    conn: &Connection,
    today: &str,
    amount: Option<i64>,
    base_currency: Option<&str>,
    options: Option<&PurchaseOptions>,
    trial: Option<&TransferTrial>,
) -> Result<PurchasePreview> {
    let plan = Plan::new(conn, today, Horizon::Salary)?;
    if amount.is_some_and(|value| value <= 0) || (amount.is_none() && options.is_some()) {
        return invalid("Введите цену покупки больше нуля");
    }
    if (amount.is_some() || base_currency.is_some()) && base_currency != Some(plan.base.as_str()) {
        return invalid("Проверьте основную валюту и введите цену заново");
    }
    let price = i128::from(amount.unwrap_or_default());
    exact(price)?;
    let (basis, schedule, salary_title) = before_salary(conn, plan, trial)?;
    let Timeline {
        free: before,
        inflows,
        total,
        reserved,
        mut book,
    } = basis;
    let purchase_date = options
        .and_then(|opts| opts.purchase_date.as_deref())
        .unwrap_or(today);
    if purchase_date < today
        || purchase_date >= before.until.as_str()
        || !crate::time::parse_date(purchase_date).is_ok_and(|d| d.to_string() == purchase_date)
    {
        return invalid("Выберите дату покупки в пределах расчёта");
    }
    let baseline = total.project(today, i128::from(before.liquid), reserved)?;
    let after = total.with_purchase(
        today,
        i128::from(before.liquid),
        reserved,
        purchase_date,
        price,
    )?;
    let today_available = (!book.forecast.incomplete()).then_some(baseline.available);
    let daily_plan = total.daily_plan(conn, &before, reserved, &book.forecast)?;
    let daily_impact = daily_plan
        .as_ref()
        .filter(|_| amount.is_some())
        .map(|day| day.impact(today, purchase_date, price, after.pending_gap))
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
