//! На Главной горизонт задаёт только зарплата. Сценарий покупки ничего не
//! сохраняет и использует один набор остатков и будущих платежей для сравнения.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use serde::Serialize;

use super::{
    after_month, by_account, summarize, AccountForecast, FreeMoney, Horizon, Plan, TransferTrial,
};
use crate::error::invalid;
use crate::forecast::{self, Item, ScheduleScope};
use crate::Result;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchasePreview {
    pub before: FreeMoney,
    pub account_forecast: AccountForecast,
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

static SALARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(зарплата|заработная\s+плата|з\s*/\s*п|зп|salary|payroll)\b").unwrap()
});

fn salary_categories(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT c.id, c.name, p.name FROM categories c
         LEFT JOIN categories p ON p.id = c.parent_id WHERE c.kind = 'income'",
    )?;
    let mut ids = HashSet::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        let parent: Option<String> = row.get(2)?;
        if SALARY.is_match(&name) || parent.is_some_and(|s| SALARY.is_match(&s)) {
            ids.insert(row.get(0)?);
        }
    }
    Ok(ids)
}

/// Проверяем и средства прямо сейчас, до сегодняшних ожидаемых поступлений,
/// и остаток каждого дня. Приход в конце недели не закрывает вчерашний платёж.
fn minimum<'a>(
    before: &'a FreeMoney,
    inflows: &'a [Item],
    reserve_changes: &'a BTreeMap<String, i128>,
) -> (i128, &'a str) {
    let mut days = BTreeMap::<&str, i128>::new();
    for payment in &before.payments {
        *days.entry(&payment.date).or_default() -= i128::from(payment.amount);
    }
    for inflow in inflows {
        *days.entry(&inflow.date).or_default() += i128::from(inflow.amount);
    }
    let mut balance = i128::from(before.liquid);
    for (date, change) in reserve_changes {
        if date == &before.today {
            balance -= change;
        } else {
            *days.entry(date).or_default() -= change;
        }
    }
    let mut lowest = (balance, before.today.as_str());
    for (date, delta) in days {
        balance += delta;
        if balance < lowest.0 {
            lowest = (balance, date);
        }
    }
    lowest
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
    evaluate(conn, today, amount, base_currency, None)
}

/// Та же выборка, что на Главной. Перевод только для расчёта, без проводок.
pub fn account_forecast(
    conn: &Connection,
    today: &str,
    trial: Option<&TransferTrial>,
) -> Result<AccountForecast> {
    Ok(evaluate(conn, today, None, None, trial)?.account_forecast)
}

fn evaluate(
    conn: &Connection,
    today: &str,
    amount: Option<i64>,
    base_currency: Option<&str>,
    trial: Option<&TransferTrial>,
) -> Result<PurchasePreview> {
    let mut plan = Plan::new(conn, today, Horizon::Salary)?;
    if amount.is_some_and(|value| value <= 0) {
        return invalid("Введите цену покупки больше нуля");
    }
    if (amount.is_some() || base_currency.is_some()) && base_currency != Some(plan.base.as_str()) {
        return invalid("Проверьте основную валюту и введите цену заново");
    }
    let price = i128::from(amount.unwrap_or_default());
    exact(price)?;
    let categories = salary_categories(conn)?;
    let available = plan.accounts.iter().map(|a| a.id.as_str()).collect();
    let mut schedule =
        forecast::scheduled_items(conn, today, &plan.last, ScheduleScope::Purchase(&available))?;
    // В historical_balance уже есть начальные суммы открытых счетов.
    // Остальные появятся в обоих прогнозах только в день открытия.
    for account in &plan.accounts {
        if account.opening_date.as_str() > today
            && account.opening_date <= plan.last
            && account.opening_balance != 0
        {
            schedule.push(forecast::ScheduledItem::opening(account));
        }
    }
    schedule.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.title.cmp(&b.title)));
    let salary = schedule.iter().position(|i| {
        i.ordinary_income
            && i.date.as_str() > today
            && i.date <= plan.last
            && (SALARY.is_match(&i.title)
                || i.category_id
                    .as_ref()
                    .is_some_and(|id| categories.contains(id)))
    });
    let (until, salary_title, income) = match salary {
        Some(index) => {
            let item = schedule.remove(index);
            let date = item.date.clone();
            let title = item.title.clone();
            let converted = item.convert(conn, &plan.base, today, &mut plan.missing)?;
            (date, Some(title), converted)
        }
        None => (after_month(conn, today)?, None, None),
    };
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

    let (lowest, date) = minimum(&before, &inflows, &summary.reserve_changes);
    let after_free = exact(i128::from(before.free) - price)?;
    Ok(PurchasePreview {
        amount,
        salary_title,
        account_forecast: by_account::calculate(
            conn,
            &before,
            summary.snapshots,
            &schedule,
            trial,
        )?,
        after_free,
        after_per_day: after_free.max(0) / before.days,
        shortfall: exact((price - lowest).max(0))?,
        shortfall_date: (lowest < price).then(|| date.to_owned()),
        before_shortfall: exact((-lowest).max(0))?,
        before_shortfall_date: (lowest < 0).then(|| date.to_owned()),
        before,
        inflows,
    })
}
