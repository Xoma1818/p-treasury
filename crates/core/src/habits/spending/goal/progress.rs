use super::super::{add, collect, money, share, PeriodData, SampleMode, Spending};
use super::{coverage, Checkpoint, Filter, HabitGoal, Plan, Scope, DAYS};
use crate::error::invalid;
use crate::{currencies, time, Result};
use chrono::Duration;
use rusqlite::Connection;
use std::collections::BTreeSet;

#[derive(Default)]
struct Window {
    spending: Spending,
    accounts: BTreeSet<String>,
    missing: BTreeSet<String>,
}

/// Группы уже отобраны по датам активных дней, без пауз. Чек имеет
/// одну дату оплаты, поэтому сумма числа чеков по дням не задвоит его.
fn window(data: &PeriodData, through: &str) -> Result<Window> {
    let mut result = Window::default();
    let s = &mut result.spending;
    for (_, day) in data
        .categories
        .iter()
        .take_while(|(d, _)| d.as_str() <= through)
    {
        result.accounts.extend(day.accounts.iter().cloned());
        result.missing.extend(day.missing.iter().cloned());
        let v = &day.spending;
        add(&mut s.count, v.count)?;
        add(&mut s.total, v.total)?;
        add(&mut s.purchases, v.purchases)?;
        add(&mut s.interest, v.interest)?;
        add(&mut s.refunds, v.refunds)?;
        add(&mut s.allocation_adjustment, v.allocation_adjustment)?;
    }
    s.average = (s.count > 0)
        .then(|| share(s.purchases, 1, s.count))
        .transpose()?;
    Ok(result)
}

fn load(
    conn: &Connection,
    scope: &Scope,
    dates: &[String],
    base: &str,
    include_ids: bool,
) -> Result<PeriodData> {
    let (Some(first), Some(last)) = (dates.first(), dates.last()) else {
        return Ok(PeriodData::default());
    };
    collect(
        conn,
        first,
        last,
        base,
        &mut BTreeSet::new(),
        SampleMode::Goal(Filter {
            scope,
            dates,
            include_ids,
        }),
    )
}

fn payment_ids(data: PeriodData) -> Vec<String> {
    data.categories
        .into_values()
        .flat_map(|day| day.payment_ids)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[derive(Default)]
struct Effects {
    expense: Option<i64>,
    purchases: Option<i64>,
    frequency: Option<i64>,
    average: Option<i64>,
}

fn effects(previous: &Spending, current: &Spending, complete: bool) -> Result<Effects> {
    if !complete {
        return Ok(Effects::default());
    }
    let purchases = money(i128::from(current.purchases - previous.purchases))?;
    let expense = money(i128::from(current.total - previous.total))?;
    // Как и у цели схемы 44, округляем стоимость текущего числа чеков
    // по прежнему среднему один раз, до минимальной единицы.
    let at_previous_average = (previous.count > 0)
        .then(|| share(previous.purchases, current.count, previous.count))
        .transpose()?;
    let frequency = at_previous_average
        .map(|v| money(i128::from(v - previous.purchases)))
        .transpose()?;
    let average = at_previous_average
        .map(|v| money(i128::from(current.purchases - v)))
        .transpose()?;
    Ok(Effects {
        expense: Some(expense),
        purchases: Some(purchases),
        frequency,
        average,
    })
}

pub(super) fn calculate(conn: &Connection, plan: Plan, today: &str) -> Result<HabitGoal> {
    let name = plan.scope.name(conn)?;
    let available = name.is_some();
    if !available && plan.id.is_none() {
        return invalid("Проверьте категорию, тег или название магазина.");
    }
    let start = time::parse_date(&plan.from)?;
    let previous_dates: Vec<_> = (1..=DAYS)
        .rev()
        .map(|d| (start - Duration::days(d)).to_string())
        .collect();
    let prev_from = previous_dates[0].clone();
    let prev_to = previous_dates[DAYS as usize - 1].clone();
    time::check_date(&prev_from)?;
    let mut dates = plan.dates(today)?;
    let to = dates[DAYS as usize - 1].clone();
    let state = plan.state(today, &to);
    let cutoff = plan.stopped.as_deref().unwrap_or(&to).min(today);
    dates.retain(|d| plan.id.is_some() && d.as_str() <= cutoff);
    let through = dates.last().cloned();
    let last = through.as_deref().unwrap_or(&plan.from);
    let base = currencies::base_currency(conn)?;
    let exact_previous = matches!(plan.scope, Scope::Payee(_));
    let exact_current = exact_previous || !plan.pauses.is_empty();

    let (before, after) = if available && today >= plan.from.as_str() {
        (
            load(conn, &plan.scope, &previous_dates, &base, exact_previous)?,
            load(conn, &plan.scope, &dates, &base, exact_current)?,
        )
    } else {
        (PeriodData::default(), PeriodData::default())
    };
    let a = window(&before, &prev_to)?;
    let b = window(&after, last)?;
    let mut accounts = &a.accounts | &b.accounts;
    // При повторе после нуля покупок счетов по условию цели может не быть.
    // Проверяем выписку тех же счетов, на которых подтверждён прошлый итог.
    if a.spending.count == 0 {
        accounts.extend(plan.repeat_accounts.iter().cloned());
    }
    let sources = coverage::activity(conn, &accounts, &prev_from, &plan.from, &dates, today)?;
    let coverage = coverage::for_window(&sources, &accounts, &prev_from, &prev_to, last);
    let missing = &a.missing | &b.missing;
    let previous = a.spending;
    let current = b.spending;
    let usable = available && missing.is_empty() && previous.count > 0;
    let expected = match plan.target {
        Some(target) if usable => Some(share(previous.purchases, target, previous.count)?),
        _ => None,
    };
    let complete = state == "finished"
        && available
        && missing.is_empty()
        && (previous.count > 0 || !plan.repeat_accounts.is_empty())
        && coverage::covered(&coverage);
    let result = effects(&previous, &current, complete)?;
    let mut checkpoints = vec![];
    for n in [7, 14, 21] {
        let Some(end) = dates.get(n - 1).filter(|d| d.as_str() < today) else {
            break;
        };
        let prev_end = &previous_dates[n - 1];
        let old = window(&before, prev_end)?;
        let new = window(&after, end)?;
        let mut window_accounts = &old.accounts | &new.accounts;
        if previous.count == 0 {
            window_accounts.extend(plan.repeat_accounts.iter().cloned());
        }
        let covered = coverage::covered(&coverage::for_window(
            &sources,
            &window_accounts,
            &prev_from,
            prev_end,
            end,
        ));
        let rates = &old.missing | &new.missing;
        let change = effects(&old.spending, &new.spending, covered && rates.is_empty())?;
        checkpoints.push(Checkpoint {
            days: n as i64,
            prev_to: prev_end.clone(),
            through: end.clone(),
            previous: old.spending,
            current: new.spending,
            covered,
            missing_rates: rates.into_iter().collect(),
            frequency_effect: change.frequency,
            average_effect: change.average,
            expense_change: change.expense,
        });
    }
    // Берём последний полный недельный срез. Расписания и ещё не
    // проведённые платежи сюда не попадают даже в качестве поправки.
    let pace = checkpoints
        .last()
        .filter(|m| state == "active" && m.expense_change.is_some());
    let projected_count = pace
        .map(|m| share(m.current.count, DAYS, m.days))
        .transpose()?;
    let projected_purchases = pace
        .map(|m| share(m.current.purchases, DAYS, m.days))
        .transpose()?;
    Ok(HabitGoal {
        id: plan.id,
        category_id: match &plan.scope {
            Scope::Category(id) if !id.is_empty() => Some(id.clone()),
            _ => None,
        },
        category_name: name.unwrap_or(plan.name),
        scope: plan.scope,
        available,
        base_currency: base,
        state,
        from: plan.from,
        to,
        through,
        prev_from,
        prev_to,
        days: dates.len() as i64,
        target: plan.target,
        repeat_target: None,
        coverage,
        remaining: plan
            .target
            .filter(|_| available && b.missing.is_empty())
            .map(|t| (t - current.count).max(0)),
        missing_rates: missing.into_iter().collect(),
        expected,
        expected_saving: expected.map(|v| previous.purchases - v),
        met: plan.target.filter(|_| complete).map(|t| current.count <= t),
        purchase_change: result.purchases,
        expense_change: result.expense,
        frequency_effect: result.frequency,
        average_effect: result.average,
        previous,
        current,
        projected_count,
        projected_purchases,
        checkpoints,
        counted_dates: (!plan.pauses.is_empty()).then_some(dates),
        pauses: plan.pauses,
        previous_payment_ids: exact_previous.then(|| payment_ids(before)),
        current_payment_ids: exact_current.then(|| payment_ids(after)),
    })
}
