//! В расходах учитываются доли и возвраты на отчётную дату. Для частоты,
//! среднего чека и мелких трат нужна сама покупка на дату списания, один раз.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Duration;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::error::invalid;
use crate::{budgets, checks, currencies, reports, subscriptions, time, Result};

pub mod goal;
mod insights;
pub use insights::{CalendarReview, ChangeEffect, EffectKind, LinkedPlan, RepeatStatus};

#[cfg(test)]
mod tests;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitsReport {
    pub base_currency: String,
    pub minor_units: u32,
    pub from: String,
    pub to: String,
    pub prev_from: String,
    pub prev_to: String,
    pub has_history: bool,
    pub statement_gaps: usize,
    pub missing_rates: Vec<String>,
    /// Общая разница только когда оба периода содержат расходы и известны курсы.
    pub change: Option<i64>,
    pub categories: Vec<HabitCategory>,
    pub merchants: Vec<MerchantRise>,
    pub small_limit: i64,
    pub small: PurchaseSample,
    pub payday: Option<Payday>,
    pub subscriptions: Vec<subscriptions::Subscription>,
    pub calendar: Vec<CalendarReview>,
    pub price_rises: Vec<subscriptions::PriceRise>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitCategory {
    pub category_id: String,
    pub name: String,
    pub previous: Spending,
    pub current: Spending,
    pub diff: i64,
    pub frequency_effect: Option<i64>,
    pub check_effect: Option<i64>,
    pub other_effect: i64,
    pub effects: Vec<ChangeEffect>,
    pub saving: Option<i64>,
    pub annual_saving: Option<i64>,
}

#[derive(Debug, Default, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spending {
    pub total: i64,
    pub count: i64,
    pub purchases: i64,
    pub average: Option<i64>,
    pub refunds: i64,
    pub interest: i64,
    /// Доли, учтённые в периоде, за вычетом полных сумм этих покупок на дату оплаты.
    pub allocation_adjustment: i64,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseSample {
    pub count: i64,
    pub amount: i64,
    pub days: usize,
    pub payment_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Payday {
    pub dates: Vec<String>,
    pub purchases: PurchaseSample,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MerchantRise {
    pub payee: String,
    pub currency_code: String,
    pub previous: i64,
    pub current: i64,
    pub previous_count: i64,
    pub current_count: i64,
    pub payment_ids: Vec<String>,
}

// Суммы уходят в интерфейс как целые числа JavaScript. Промежуточные
// произведения считаем шире, округляем один раз до минимальной единицы.
fn money(value: i128) -> Result<i64> {
    if value.abs() > 9_007_199_254_740_991 {
        return invalid("Сумма слишком велика для отчёта. Выберите более короткий период.");
    }
    Ok(value as i64)
}

fn add(value: &mut i64, part: i64) -> Result<()> {
    *value = money(i128::from(*value) + i128::from(part))?;
    Ok(())
}

fn share(amount: i64, n: i64, count: i64) -> Result<i64> {
    let v = i128::from(amount) * i128::from(n);
    let d = i128::from(count);
    money((v + v.signum() * (d / 2)) / d)
}

fn previous_period(
    conn: &Connection,
    kind: &str,
    from: &str,
    to: &str,
    today: &str,
) -> Result<(String, String)> {
    let start = time::parse_date(from)?;
    let end = time::parse_date(to)?;
    let now = time::parse_date(today)?;
    if end < start {
        return invalid("Конец периода раньше начала.");
    }
    if start > now {
        return invalid("Выбранный период ещё не начался.");
    }
    let elapsed = end.min(now) - start;
    if kind == "custom" {
        let last = start - Duration::days(1);
        let first = (last - elapsed).to_string();
        time::check_date(&first)?;
        return Ok((first, last.to_string()));
    }
    let step = match kind {
        "month" => 1,
        "quarter" => 3,
        "year" => 12,
        _ => return invalid("Неизвестный период отчёта."),
    };
    let month = budgets::month_of(conn, from)?.month;
    let selected = reports::period_of(conn, kind, &month)?;
    if selected.start != from || selected.end != to {
        return invalid("Даты не соответствуют периоду отчёта. Выберите период заново.");
    }
    let prev = reports::period_of(conn, kind, &budgets::shift_month(&month, -step)?)?;
    let last = if now < end {
        (time::parse_date(&prev.start)? + elapsed)
            .to_string()
            .min(prev.end)
    } else {
        prev.end
    };
    Ok((prev.start, last))
}

#[derive(Default)]
struct Category {
    name: String,
    spending: Spending,
    receipts: BTreeSet<String>,
    spread: bool,
    // В расчёте цели тот же алгоритм собирает группы по дням, чтобы
    // не перечитывать журнал для каждой промежуточной даты.
    accounts: BTreeSet<String>,
    missing: BTreeSet<String>,
    payment_ids: BTreeSet<String>,
}

#[derive(Default)]
struct Receipt {
    date: String,
    payee: String,
    currency: String,
    original: i64,
    amount: i64,
    ids: Vec<String>,
}

#[derive(Default)]
struct PeriodData {
    categories: BTreeMap<String, Category>,
    receipts: BTreeMap<String, Receipt>,
    accounts: BTreeSet<String>,
    direct: HashMap<String, i64>,
}

enum SampleMode<'a> {
    Report,
    Categories,
    Comparison,
    Goal(goal::Filter<'a>),
}

fn collect(
    conn: &Connection,
    from: &str,
    to: &str,
    base: &str,
    missing: &mut BTreeSet<String>,
    mode: SampleMode<'_>,
) -> Result<PeriodData> {
    let goal = match &mode {
        SampleMode::Goal(filter) => Some(filter),
        _ => None,
    };
    // У обычной покупки и первой доли part = 0, дата равна дате списания.
    // Исходная сумма из transactions нужна лишь для этого первого появления.
    let condition = match goal {
        Some(filter) => filter.scope.condition(conn)?,
        None => "?3 IS NULL".to_owned(),
    };
    let key = goal.map(|filter| filter.scope.key());
    let mut stmt = conn.prepare(&format!(
        "SELECT t.date, t.amount, a.currency_code, COALESCE(c.parent_id, c.id),
                COALESCE(p.name, c.name), t.id, t.split_id, t.payee, t.part,
                t.spread_months IS NOT NULL, t.debt_id IS NOT NULL, tx.refund, tx.amount, t.account_id,
                t.category_id
           FROM txn_by_month t JOIN transactions tx ON tx.id = t.id
           JOIN accounts a ON a.id = t.account_id
           JOIN categories c ON c.id = t.category_id
           LEFT JOIN categories p ON p.id = c.parent_id
          WHERE t.status = 'cleared' AND t.type = 'expense' AND t.date BETWEEN ?1 AND ?2
            AND {condition}",
    ))?;
    let mut rows = stmt.query(params![from, to, key])?;
    let mut data = PeriodData::default();
    let mut rates = currencies::PeriodRates::new(base);
    while let Some(row) = rows.next()? {
        let date: String = row.get(0)?;
        if matches!(mode, SampleMode::Report) {
            data.accounts.insert(row.get(13)?);
        }
        let group = if let Some(filter) = goal {
            if filter.dates.binary_search(&date).is_err() {
                continue;
            }
            let day = data.categories.entry(date.clone()).or_default();
            day.accounts.insert(row.get(13)?);
            if filter.include_ids {
                day.payment_ids.insert(row.get(5)?);
            }
            date.clone()
        } else {
            row.get(3)?
        };
        let amount: i64 = row.get(1)?;
        let currency: String = row.get(2)?;
        let Some(value) = rates.convert(conn, amount, &currency, &date)? else {
            if let Some(day) = data.categories.get_mut(&group).filter(|_| goal.is_some()) {
                day.missing.insert(currency.clone());
            }
            missing.insert(currency);
            continue;
        };
        if matches!(mode, SampleMode::Comparison) {
            add(data.direct.entry(row.get(14)?).or_default(), value)?;
        }
        let cat = data.categories.entry(group).or_default();
        if goal.is_none() {
            cat.name = row.get(4)?;
        }
        let s = &mut cat.spending;
        add(&mut s.total, value)?;
        if row.get::<_, bool>(11)? {
            add(&mut s.refunds, -value)?;
            continue;
        }
        if row.get::<_, bool>(10)? {
            add(&mut s.interest, value)?;
            continue;
        }
        let spread: bool = row.get(9)?;
        cat.spread |= spread;
        if row.get::<_, i64>(8)? != 0 {
            continue;
        }
        let original: i64 = row.get(12)?;
        let paid = if spread {
            let Some(v) = rates.convert(conn, original, &currency, &date)? else {
                cat.missing.insert(currency.clone());
                missing.insert(currency);
                continue;
            };
            v
        } else {
            value
        };
        add(&mut s.purchases, paid)?;
        // В сравнении для обычной покупки достаточно счётчика. Храним
        // только ключи разбитых чеков, чтобы не считать их дважды.
        if matches!(mode, SampleMode::Comparison) {
            if let Some(split) = row.get::<_, Option<String>>(6)? {
                cat.receipts.insert(split);
            } else {
                s.count += 1;
            }
            continue;
        }
        let id: String = row.get(5)?;
        let key = row
            .get::<_, Option<String>>(6)?
            .map_or_else(|| id.clone(), |split| format!("split:{split}"));
        cat.receipts.insert(key.clone());
        if !matches!(mode, SampleMode::Report) {
            continue;
        }
        let entry = data.receipts.entry(key).or_default();
        entry.date = date;
        entry.payee = row
            .get::<_, Option<String>>(7)?
            .unwrap_or_default()
            .trim()
            .into();
        entry.currency = currency;
        entry.ids.push(id);
        add(&mut entry.amount, paid)?;
        add(&mut entry.original, original)?;
    }
    for cat in data.categories.values_mut() {
        let s = &mut cat.spending;
        s.count += cat.receipts.len() as i64;
        s.average = (s.count > 0)
            .then(|| share(s.purchases, 1, s.count))
            .transpose()?;
        s.allocation_adjustment =
            money(i128::from(s.total - s.purchases + s.refunds - s.interest))?;
    }
    Ok(data)
}

/// Произвольные отрезки из «Сравнения». Не сдвигаем даты и не загружаем
/// календарь, подписки и детализацию всех платежей из «Привычек».
pub(crate) fn compare_categories(
    conn: &Connection,
    a: (&str, &str),
    b: (&str, &str),
) -> Result<(
    reports::CategoryReport,
    reports::CategoryReport,
    Vec<HabitCategory>,
)> {
    let base = currencies::base_currency(conn)?;
    let period = |(from, to)| {
        let mut missing = BTreeSet::new();
        let mut data = collect(conn, from, to, &base, &mut missing, SampleMode::Comparison)?;
        let report = reports::group_categories(
            conn,
            "expense",
            base.clone(),
            std::mem::take(&mut data.direct),
            missing.into_iter().collect(),
        )?;
        Ok::<_, crate::Error>((report, data))
    };
    let (first, previous) = period(a)?;
    let (second, current) = period(b)?;
    let details = if first.missing_rates.is_empty() && second.missing_rates.is_empty() {
        category_diffs(previous, current, 1, false, true)?
    } else {
        Vec::new()
    };
    Ok((first, second, details))
}

fn category_row(
    category_id: String,
    before: Category,
    after: Category,
    fewer: i64,
    monthly: bool,
    complete_rates: bool,
) -> Result<HabitCategory> {
    let previous = before.spending;
    let current = after.spending;
    let diff = money(i128::from(current.total - previous.total))?;
    let purchase_diff = current.purchases - previous.purchases;
    // Сколько стоило бы изменение числа чеков при прежнем среднем.
    // Остаток относится к величине чека, без расхождения из-за округления.
    let frequency_effect = (previous.count > 0 && complete_rates)
        .then(|| {
            share(
                previous.purchases,
                current.count - previous.count,
                previous.count,
            )
        })
        .transpose()?;
    let check_effect = frequency_effect
        .map(|v| money(i128::from(purchase_diff - v)))
        .transpose()?;
    let estimate = current.count >= fewer
        && current.count > 1
        && current.refunds == 0
        && !after.spread
        && complete_rates;
    let saving = estimate
        .then(|| share(current.purchases, fewer, current.count))
        .transpose()?;
    let annual_saving = (estimate && monthly)
        .then(|| share(current.purchases, fewer * 12, current.count))
        .transpose()?;
    let effects = if complete_rates {
        insights::effects(&previous, &current, frequency_effect, check_effect)?
    } else {
        Vec::new()
    };
    Ok(HabitCategory {
        category_id,
        name: if after.name.is_empty() {
            before.name
        } else {
            after.name
        },
        previous,
        current,
        diff,
        frequency_effect,
        check_effect,
        other_effect: money(i128::from(diff - purchase_diff))?,
        effects,
        saving,
        annual_saving,
    })
}

fn sample<'a>(receipts: impl Iterator<Item = &'a Receipt>) -> Result<PurchaseSample> {
    let mut out = PurchaseSample::default();
    let mut days = BTreeSet::new();
    for r in receipts {
        days.insert(&r.date);
        out.count += 1;
        add(&mut out.amount, r.amount)?;
        out.payment_ids.extend(r.ids.iter().cloned());
    }
    out.days = days.len();
    Ok(out)
}

fn payday(conn: &Connection, from: &str, to: &str, data: &PeriodData) -> Result<Option<Payday>> {
    // Учитываем также два дня до начала периода. Окна соседних выплат
    // объединяются, поэтому каждый чек попадает в выборку ровно один раз.
    let since = (time::parse_date(from)? - Duration::days(2)).to_string();
    let dates = crate::free_money::salary::dates(conn, &since, to)?;
    let mut days = BTreeSet::new();
    for date in &dates {
        let start = time::parse_date(date)?;
        days.extend((0..3).map(|d| (start + Duration::days(d)).to_string()));
    }
    if dates.is_empty() {
        return Ok(None);
    }
    Ok(Some(Payday {
        dates: dates.into_iter().collect(),
        purchases: sample(data.receipts.values().filter(|r| days.contains(&r.date)))?,
    }))
}

// Сопоставляем лишь чеки у одного получателя в одной исходной валюте.
// Так колебания курса не выглядят как изменение размера покупки.
fn merchant_rises(
    previous: &PeriodData,
    current: &PeriodData,
    regular: &BTreeSet<&str>,
) -> Result<Vec<MerchantRise>> {
    fn groups(data: &PeriodData) -> BTreeMap<(String, &str), Vec<&Receipt>> {
        let mut map: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for r in data.receipts.values().filter(|r| !r.payee.is_empty()) {
            map.entry((r.payee.to_lowercase(), r.currency.as_str()))
                .or_default()
                .push(r);
        }
        map
    }
    let past = groups(previous);
    let mut out = Vec::new();
    for (key, now) in groups(current) {
        let Some(before) = past.get(&key) else {
            continue;
        };
        if before.len() < 2
            || now.len() < 2
            || now
                .iter()
                .flat_map(|r| &r.ids)
                .any(|id| regular.contains(id.as_str()))
        {
            continue;
        }
        // Порог проверяем до округления, особенно для валют без дробной части.
        let past_sum: i128 = before.iter().map(|r| i128::from(r.original)).sum();
        let sum: i128 = now.iter().map(|r| i128::from(r.original)).sum();
        let old_count = before.len() as i128;
        let count = now.len() as i128;
        if sum * old_count * 100 <= past_sum * count * i128::from(100 + checks::PRICE_MIN_PERCENT) {
            continue;
        }
        let previous = money((past_sum + old_count / 2) / old_count)?;
        let current = money((sum + count / 2) / count)?;
        out.push(MerchantRise {
            payee: now[0].payee.clone(),
            currency_code: key.1.to_string(),
            previous,
            current,
            previous_count: before.len() as i64,
            current_count: now.len() as i64,
            payment_ids: now.iter().flat_map(|r| r.ids.iter().cloned()).collect(),
        });
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.current_count));
    Ok(out)
}

/// Сравнение с предыдущим бюджетным периодом или соседним отрезком той же
/// длины. Текущий период ограничен сегодняшней датой. Ничего не записывает.
pub fn report(
    conn: &Connection,
    kind: &str,
    from: &str,
    to: &str,
    today: &str,
    fewer_visits: i64,
    small_limit: Option<i64>,
) -> Result<HabitsReport> {
    let (prev_from, prev_to) = previous_period(conn, kind, from, to, today)?;
    let to = to.min(today);
    let base = currencies::base_currency(conn)?;
    let minor_units = currencies::get(conn, &base)?.minor_units;
    let limit = small_limit.unwrap_or(500 * 10_i64.pow(minor_units));
    if fewer_visits < 1 || limit < 1 {
        return invalid("Количество покупок и предел мелкой траты должны быть положительными.");
    }
    money(i128::from(limit))?;
    let mut missing = BTreeSet::new();
    let previous = collect(
        conn,
        &prev_from,
        &prev_to,
        &base,
        &mut missing,
        SampleMode::Report,
    )?;
    let current = collect(conn, from, to, &base, &mut missing, SampleMode::Report)?;
    let has_history = !previous.categories.is_empty();
    let comparable = has_history && !current.categories.is_empty() && missing.is_empty();
    let accounts = previous
        .accounts
        .union(&current.accounts)
        .cloned()
        .collect();
    let statement_gaps =
        goal::statement_gaps(conn, &accounts, &prev_from, &prev_to, from, to, today)?;
    let small = sample(current.receipts.values().filter(|r| r.amount <= limit))?;
    let payday = payday(conn, from, to, &current)?;

    // В прошлом показываем серии с покупкой в выбранном периоде. На сегодня
    // дополнительно проверяем ближайшие списания даже в начале месяца, когда
    // в текущем месяце ещё не было платежа. Подорожание не дублируем в серии.
    let ids: BTreeSet<_> = current
        .receipts
        .values()
        .filter(|r| r.ids.len() == 1)
        .map(|r| r.ids[0].as_str())
        .collect();
    let (mut price_rises, mut recurring) = if ids.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        subscriptions::habit_price_rises(conn, to, from, checks::PRICE_MIN_PERCENT)?
    };
    price_rises.retain(|p| ids.contains(p.transaction_id.as_str()));
    let changed: BTreeSet<_> = price_rises
        .iter()
        .map(|p| p.transaction_id.as_str())
        .collect();
    recurring.retain(|s| {
        s.payment_ids
            .last()
            .is_some_and(|id| changed.contains(id.as_str()))
    });
    if !ids.is_empty() || to == today {
        recurring.extend(
            subscriptions::list(conn, to)?
                .items
                .into_iter()
                .filter(|s| s.state == "active" && !s.hidden)
                .filter(|s| {
                    s.payment_ids.last().is_some_and(|id| {
                        (ids.contains(id.as_str()) || (to == today && s.last_date.as_str() < from))
                            && !changed.contains(id.as_str())
                    })
                }),
        );
    }
    let calendar = if to == today {
        insights::calendar(conn, &recurring, today)?
    } else {
        Vec::new()
    };
    let regular: BTreeSet<_> = recurring
        .iter()
        .flat_map(|s| s.payment_ids.iter().map(String::as_str))
        .collect();
    let mut merchants = merchant_rises(&previous, &current, &regular)?;
    merchants.retain(|m| !missing.contains(&m.currency_code));
    let categories = category_diffs(
        previous,
        current,
        fewer_visits,
        kind == "month",
        missing.is_empty(),
    )?;
    let change = comparable
        .then(|| {
            money(
                categories
                    .iter()
                    .map(|category| i128::from(category.diff))
                    .sum(),
            )
        })
        .transpose()?;
    Ok(HabitsReport {
        base_currency: base,
        minor_units,
        from: from.to_string(),
        to: to.to_string(),
        prev_from,
        prev_to,
        has_history,
        statement_gaps,
        missing_rates: missing.into_iter().collect(),
        change,
        categories,
        merchants,
        small_limit: limit,
        small,
        payday,
        subscriptions: recurring,
        calendar,
        price_rises,
    })
}

fn category_diffs(
    mut previous: PeriodData,
    mut current: PeriodData,
    fewer_visits: i64,
    monthly: bool,
    complete_rates: bool,
) -> Result<Vec<HabitCategory>> {
    let keys: BTreeSet<_> = current
        .categories
        .keys()
        .chain(previous.categories.keys())
        .cloned()
        .collect();
    let mut categories = Vec::with_capacity(keys.len());
    for key in keys {
        let before = previous.categories.remove(&key).unwrap_or_default();
        let after = current.categories.remove(&key).unwrap_or_default();
        categories.push(category_row(
            key,
            before,
            after,
            fewer_visits,
            monthly,
            complete_rates,
        )?);
    }
    categories.sort_by(|a, b| b.diff.cmp(&a.diff).then_with(|| a.name.cmp(&b.name)));
    Ok(categories)
}

pub(crate) struct WeekCategories {
    pub base_currency: String,
    pub prev_from: String,
    pub has_history: bool,
    pub missing_rates: Vec<String>,
    pub categories: Vec<HabitCategory>,
}

/// Для недельной сводки не строим подборки магазинов, подписок и дат выплат.
/// Правила группировки, пересчёта и сравнения совпадают с отчётом «Привычки».
pub(crate) fn weekly_categories(
    conn: &Connection,
    from: &str,
    to: &str,
    today: &str,
) -> Result<WeekCategories> {
    let (prev_from, prev_to) = previous_period(conn, "custom", from, to, today)?;
    let base_currency = currencies::base_currency(conn)?;
    let mut missing = BTreeSet::new();
    let previous = collect(
        conn,
        &prev_from,
        &prev_to,
        &base_currency,
        &mut missing,
        SampleMode::Categories,
    )?;
    let current = collect(
        conn,
        from,
        to.min(today),
        &base_currency,
        &mut missing,
        SampleMode::Categories,
    )?;
    let has_history = !previous.categories.is_empty();
    let categories = category_diffs(previous, current, 1, false, missing.is_empty())?;
    Ok(WeekCategories {
        base_currency,
        prev_from,
        has_history,
        missing_rates: missing.into_iter().collect(),
        categories,
    })
}
