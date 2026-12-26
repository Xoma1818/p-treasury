//! Один снимок бюджета и сравнение по дням. Все изменения применяем только
//! к расписаниям в памяти. Остатки карт считаются в их собственной валюте.

use chrono::Duration;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::by_account::{AccountLine, DayBalance};
use super::purchase::{self, exact, DailyImpact, Timeline};
use super::{salary, AccountForecast, Horizon, Plan, LOOK_AHEAD_DAYS};
use crate::{error::invalid, forecast::ScheduledItem, goals, time, Error, Result};

mod advice;
pub use advice::Advice;
mod transfers;
pub use transfers::TransferPlan;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Basket,
    Scenario,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SimulationInput {
    pub mode: Mode,
    pub today: String,
    pub base_currency: String,
    pub until: Option<String>,
    #[serde(default)]
    pub purchases: Vec<Charge>,
    /// Индекс во включённых покупках, в том числе при одинаковых суммах.
    pub advice_index: Option<usize>,
    #[serde(default)]
    pub delay_days: u8,
    #[serde(default)]
    pub income_cut_pct: u8,
    pub salary: Option<Replacement>,
    pub payment: Option<Replacement>,
    pub savings: Option<Deposit>,
    pub target_account_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Charge {
    pub date: String,
    pub account_id: String,
    pub amount: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Payment {
    pub date: String,
    pub title: String,
    pub account_id: Option<String>,
    pub amount: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Replacement {
    pub original: Payment,
    pub amount: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Deposit {
    pub change: Charge,
    /// Для замены будущего взноса сверяем прежнюю сумму. Без неё
    /// моделируем дополнительный взнос, в том числе сегодня.
    pub original: Option<PlannedDeposit>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlannedDeposit {
    pub goal_id: String,
    pub title: String,
    pub account_id: String,
    pub date: String,
    pub amount: i64,
    /// Часть взноса, без которой не хватит на дальнейшее изъятие из этой цели.
    pub minimum: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Simulation {
    pub forecast: AccountForecast,
    pub salary_date: Option<String>,
    pub salaries: Vec<Payment>,
    pub shifted_date: Option<String>,
    pub payments: Vec<Payment>,
    pub deposits: Vec<PlannedDeposit>,
    pub purchase_total: i64,
    pub advice: Option<Advice>,
    pub daily_impact: Option<DailyImpact>,
    pub before: Outlook,
    pub after: Outlook,
    /// При переносе отдельно проверяем срок до прежней зарплаты и дни задержки.
    pub delay: Option<SalaryDelay>,
    pub transfers: Option<TransferPlan>,
}

#[derive(Debug, Serialize)]
pub struct SalaryDelay {
    pub main: DelayPeriod,
    pub extra: DelayPeriod,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DelayPeriod {
    pub before: Outlook,
    pub after: Outlook,
    pub purchase_total: i64,
}

impl DelayPeriod {
    fn new(before: Outlook, after: Outlook, purchases: &[Charge]) -> Result<Self> {
        let purchase_total = match (after.days.first(), after.days.last()) {
            (Some(from), Some(to)) => exact(
                purchases
                    .iter()
                    .filter(|p| from.date <= p.date && p.date <= to.date)
                    .map(|p| i128::from(p.amount))
                    .sum(),
            )?,
            _ => 0,
        };
        Ok(Self {
            before,
            after,
            purchase_total,
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outlook {
    pub days: Vec<Day>,
    pub first_gap: Option<Gap>,
    pub accounts: Vec<Card>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub date: String,
    /// К концу дня после запланированных движений и резервов.
    pub free: i64,
    /// Можно потратить разово, сохранив платежи и резервы до конца срока.
    pub available: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: String,
    pub closing: i64,
    pub free: i64,
    pub first_gap: Option<Gap>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gap {
    pub date: String,
    pub amount: i64,
    pub before_inflows: bool,
}

struct Series {
    days: Vec<DayBalance>,
    available: Vec<i64>,
}

impl Series {
    fn new(days: Vec<DayBalance>) -> Self {
        let available = Self::available_for(&days);
        Self { days, available }
    }

    fn available_for(days: &[DayBalance]) -> Vec<i64> {
        // Деньги, необходимые позже, недоступны сегодня. Приход завтра
        // увеличит возможный перевод только в день его зачисления.
        let mut available = vec![0; days.len()];
        let mut minimum = i64::MAX;
        for (i, day) in days.iter().enumerate().rev() {
            minimum = minimum.min(day.spendable);
            available[i] = minimum.max(0);
        }
        available
    }

    fn gap(&self) -> Option<Gap> {
        Self::first_gap(&self.days)
    }

    fn first_gap(days: &[DayBalance]) -> Option<Gap> {
        days.iter().find(|d| d.spendable < 0).map(|d| Gap {
            date: d.date.clone(),
            amount: -d.spendable,
            before_inflows: d.spendable < d.free,
        })
    }
}

struct Projection {
    full: Outlook,
    periods: Option<(Outlook, Outlook)>,
    cards: Vec<Series>,
}

fn project(timeline: &Timeline, delay: Option<(&str, &str)>) -> Result<Projection> {
    let free = &timeline.free;
    let total = timeline
        .total
        .balances(free, i128::from(free.liquid), timeline.reserved)?;
    let mut cards = Vec::new();
    for a in &timeline.book.forecast.accounts {
        let card = Series::new(timeline.book.schedules[&a.id].balances(
            free,
            i128::from(a.before.start),
            i128::from(a.reserved),
        )?);
        cards.push(card);
    }
    // Остатки и резервы рассчитаны непрерывно с сегодняшнего дня. Разделяем
    // только оценку нехватки и доступного минимума: платёж в дни задержки
    // не уменьшает сумму, доступную до прежней даты зарплаты.
    let outlook = |range: std::ops::Range<usize>| {
        let days = &total[range.clone()];
        let accounts = timeline
            .book
            .forecast
            .accounts
            .iter()
            .zip(&cards)
            .filter_map(|(account, card)| {
                let part = &card.days[range.clone()];
                let last = part.last()?;
                Some(Card {
                    id: account.id.clone(),
                    closing: last.closing,
                    free: last.free,
                    first_gap: Series::first_gap(part),
                })
            })
            .collect();
        Outlook {
            first_gap: Series::first_gap(days),
            days: days
                .iter()
                .zip(Series::available_for(days))
                .map(|(d, available)| Day {
                    date: d.date.clone(),
                    free: d.free,
                    available,
                })
                .collect(),
            accounts,
        }
    };
    let periods = delay.map(|(payday, shifted)| {
        let start = total.partition_point(|day| day.date.as_str() < payday);
        let end = total.partition_point(|day| day.date.as_str() < shifted);
        (outlook(0..start), outlook(start..end))
    });
    Ok(Projection {
        full: outlook(0..total.len()),
        periods,
        cards,
    })
}

fn eligible(item: &ScheduledItem, base: &str) -> bool {
    item.can_replace_payment() && item.currency == base
}

fn payment(item: &ScheduledItem) -> Result<Payment> {
    Ok(Payment {
        date: item.date.clone(),
        title: item.title.clone(),
        account_id: item.account_id.clone(),
        amount: exact(-i128::from(item.amount))?,
    })
}

struct Basis {
    original: Timeline,
    changed: Option<Timeline>,
    credits: transfers::Credits,
    salary_date: Option<String>,
    salaries: Vec<Payment>,
    shifted_date: Option<String>,
    payments: Vec<Payment>,
}

fn prepare(conn: &Connection, mut plan: Plan<'_>, input: &SimulationInput) -> Result<Basis> {
    if input.delay_days > 31 || input.income_cut_pct > 100 {
        return invalid("Выберите задержку до 31 дня и снижение дохода от 0 до 100 %");
    }
    let edit_schedule = input.delay_days != 0
        || input.income_cut_pct != 0
        || input.payment.is_some()
        || input.salary.is_some();
    if input.mode == Mode::Basket {
        if edit_schedule || input.savings.is_some() {
            return invalid("Для изменений платежей и доходов откройте сценарий по дням");
        }
        let (original, schedule, salary) = purchase::before_salary(conn, plan, None)?;
        let salary_date = salary.map(|_| original.free.until.clone());
        return Ok(Basis {
            original,
            changed: None,
            credits: transfers::credits(&schedule),
            salary_date,
            salaries: vec![],
            shifted_date: None,
            payments: vec![],
        });
    }

    // Одинаковая граница обеих колонок с запасом на самый поздний перенос.
    let last_payday = plan.last.clone();
    let end = time::parse_date(plan.today)? + Duration::days(LOOK_AHEAD_DAYS + 31);
    plan.last = end.to_string();
    let until = (end + Duration::days(1)).to_string();
    let (mut schedule, payday) = salary::with_payday(conn, &plan, true)?;
    let salary_date = payday
        .first()
        .map(|&i| schedule[i].date.clone())
        .filter(|date| date <= &last_payday);
    let shifted_date = if input.delay_days > 0 {
        let Some(date) = &salary_date else {
            return invalid("В прогнозе нет ближайшей зарплаты для переноса");
        };
        Some((time::parse_date(date)? + Duration::days(input.delay_days.into())).to_string())
    } else {
        None
    };
    let payments = schedule
        .iter()
        .filter(|i| eligible(i, &plan.base))
        .map(payment)
        .collect::<Result<Vec<_>>>()?;
    // Разные части зарплаты могут приходить на разные карты. Сумму меняем
    // только у выбранного поступления в основной валюте, переносим все части.
    let mut salaries = Vec::new();
    let mut salary_index = None;
    for &index in &payday {
        let item = &schedule[index];
        if salary_date.is_none() || item.currency != plan.base {
            continue;
        }
        let salary = Payment {
            date: item.date.clone(),
            title: item.title.clone(),
            account_id: item.account_id.clone(),
            amount: exact(i128::from(item.amount))?,
        };
        if input.salary.as_ref().is_some_and(|s| s.original == salary) {
            salary_index.get_or_insert(index);
        }
        salaries.push(salary);
    }
    let original = purchase::timeline(conn, plan.clone(), until.clone(), None, &schedule, None)?;
    let changed = if edit_schedule {
        if let Some(replacement) = &input.payment {
            if replacement.amount < 0 {
                return invalid("Введите неотрицательную сумму платежа");
            }
            let mut found = false;
            for item in &mut schedule {
                if eligible(item, &plan.base) && payment(item)? == replacement.original {
                    item.amount = exact(-i128::from(replacement.amount))?;
                    found = true;
                    break;
                }
            }
            if !found {
                return invalid("Платёж изменился. Выберите его заново.");
            }
        }
        if let Some(date) = &shifted_date {
            for i in payday {
                schedule[i].date.clone_from(date);
            }
        }
        if input.income_cut_pct > 0 {
            for item in schedule.iter_mut().filter(|item| item.ordinary_income) {
                let remaining = 100 - i128::from(input.income_cut_pct);
                item.amount = exact((i128::from(item.amount) * remaining + 50) / 100)?;
            }
        }
        // Точная сумма уже учитывает изменение дохода. К ней процентное
        // снижение повторно не применяем.
        if let Some(replacement) = &input.salary {
            let Some(index) = salary_index else {
                return invalid("Поступление изменилось. Выберите зарплату заново.");
            };
            if replacement.amount < 0 {
                return invalid("Сумма зарплаты не может быть отрицательной");
            }
            schedule[index].amount = exact(i128::from(replacement.amount))?;
        }
        Some(purchase::timeline(
            conn, plan, until, None, &schedule, None,
        )?)
    } else {
        None
    };
    Ok(Basis {
        original,
        changed,
        credits: transfers::credits(&schedule),
        salary_date,
        salaries,
        shifted_date,
        payments,
    })
}

fn account_for<'a>(
    plan: &'a AccountForecast,
    charge: &Charge,
    mode: Mode,
) -> Result<&'a AccountLine> {
    if charge.date < plan.today
        || charge.date >= plan.until
        || !time::parse_date(&charge.date).is_ok_and(|d| d.to_string() == charge.date)
    {
        return invalid("Выберите дату в пределах расчёта");
    }
    exact(i128::from(charge.amount))?;
    plan.accounts
        .iter()
        .find(|a| {
            a.id == charge.account_id
                && a.open
                && a.currency_code == plan.base_currency
                && (mode == Mode::Scenario || a.can_pay)
        })
        .ok_or_else(|| Error::Validation("Проверьте счёт и валюту в прогнозе".into()))
}

fn deposits(conn: &Connection, timeline: &Timeline) -> Result<Vec<PlannedDeposit>> {
    let mut goals = goals::reserve_schedules(conn, &timeline.free.today, &timeline.free.until)?;
    let mut result = Vec::new();
    for a in &timeline.book.forecast.accounts {
        if !a.open || a.currency_code != timeline.free.base_currency {
            continue;
        }
        // Остаток одной цели не может покрывать будущее изъятие из другой.
        // Взносы за сегодня уже входят в начальный защищённый остаток.
        for goal in goals.remove(&a.id).into_iter().flatten() {
            let mut minimum = i64::MAX;
            for (index, (date, saved)) in goal.balances.iter().enumerate().rev() {
                minimum = minimum.min(*saved);
                let previous = if index == 0 {
                    0
                } else {
                    goal.balances[index - 1].1
                };
                if *saved <= previous || date == &timeline.free.today {
                    continue;
                }
                let amount = exact(i128::from(*saved - previous))?;
                result.push(PlannedDeposit {
                    goal_id: goal.id.clone(),
                    title: goal.name.clone(),
                    account_id: a.id.clone(),
                    date: date.clone(),
                    amount,
                    minimum: (amount - minimum).max(0),
                });
            }
        }
    }
    result.sort_by(|a, b| a.date.cmp(&b.date));
    Ok(result)
}

fn apply_savings(
    timeline: &mut Timeline,
    savings: &Deposit,
    options: &[PlannedDeposit],
) -> Result<()> {
    let change = &savings.change;
    account_for(&timeline.book.forecast, change, Mode::Scenario)?;
    if change.amount < 0 || (savings.original.is_none() && change.amount == 0) {
        return invalid("Проверьте сумму взноса");
    }
    if let Some(original) = &savings.original {
        if original.account_id != change.account_id
            || original.date != change.date
            || !options.contains(original)
        {
            return invalid("Взнос изменился. Выберите его заново.");
        }
        if change.amount < original.minimum {
            return invalid("Позже в этой цели не хватит денег на снятие. Увеличьте взнос.");
        }
    }
    let delta =
        i128::from(change.amount) - i128::from(savings.original.as_ref().map_or(0, |d| d.amount));
    timeline.total.change_reserve(&change.date, delta);
    timeline
        .book
        .schedules
        .get_mut(&change.account_id)
        .expect("счёт проверен")
        .change_reserve(&change.date, delta);
    Ok(())
}

pub fn simulate(conn: &Connection, today: &str, input: &SimulationInput) -> Result<Simulation> {
    let tx = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let plan = Plan::new(conn, today, Horizon::Salary)?;
    if today != input.today || plan.base != input.base_currency {
        return invalid("Дата или основная валюта изменилась. Обновите прогноз.");
    }
    if input
        .advice_index
        .is_some_and(|i| input.mode != Mode::Basket || i >= input.purchases.len())
    {
        return invalid("Выберите включённую покупку в корзине");
    }
    let Basis {
        original,
        changed,
        credits,
        salary_date,
        salaries,
        shifted_date,
        payments,
    } = prepare(conn, plan, input)?;
    if input
        .until
        .as_ref()
        .is_some_and(|date| date != &original.free.until)
    {
        return invalid("Период изменился. Обновите прогноз.");
    }
    let split = salary_date.as_deref().zip(shifted_date.as_deref());
    let Projection {
        full: before,
        periods: earlier,
        ..
    } = project(&original, split)?;
    let deposits = if input.mode == Mode::Scenario {
        deposits(conn, &original)?
    } else {
        vec![]
    };
    let forecast = original.book.forecast.clone();
    let mut total = 0i128;
    let mut now = 0i128;
    for charge in &input.purchases {
        account_for(&forecast, charge, input.mode)?;
        if charge.amount <= 0 {
            return invalid("Введите цену покупки больше нуля");
        }
        total += i128::from(charge.amount);
        if charge.date == today {
            now += i128::from(charge.amount);
        }
    }
    let purchase_total = exact(total)?;
    let daily_plan = if input.mode == Mode::Basket && purchase_total > 0 {
        original
            .total
            .daily_plan(conn, &original.free, original.reserved, &forecast)?
    } else {
        None
    };
    let mut trial = changed.unwrap_or(original);
    for (i, charge) in input.purchases.iter().enumerate() {
        if Some(i) != input.advice_index {
            apply_purchase(&mut trial, charge)?;
        }
    }
    let advice = if let Some(index) = input.advice_index {
        let selected = &input.purchases[index];
        let advice = advice::suggest(&trial, selected, &credits)?;
        apply_purchase(&mut trial, selected)?;
        advice
    } else {
        None
    };
    if let Some(savings) = &input.savings {
        apply_savings(&mut trial, savings, &deposits)?;
    }
    let Projection {
        full: after,
        periods: later,
        cards,
    } = project(&trial, split)?;
    let delay = match earlier.zip(later) {
        Some(((before_main, before_extra), (after_main, after_extra))) => Some(SalaryDelay {
            main: DelayPeriod::new(before_main, after_main, &input.purchases)?,
            extra: DelayPeriod::new(before_extra, after_extra, &input.purchases)?,
        }),
        None => None,
    };
    let pending = after
        .first_gap
        .as_ref()
        .filter(|gap| gap.before_inflows)
        .map_or(0, |gap| gap.amount);
    let daily_impact = daily_plan
        .map(|day| day.impact(today, today, now, pending))
        .transpose()?;
    let transfers = transfers::plan(
        &forecast,
        &cards,
        &credits,
        input.target_account_id.as_deref(),
    )?;
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(Simulation {
        forecast,
        salary_date,
        salaries,
        shifted_date,
        payments,
        deposits,
        purchase_total,
        advice,
        daily_impact,
        before,
        after,
        delay,
        transfers,
    })
}

fn apply_purchase(trial: &mut Timeline, charge: &Charge) -> Result<()> {
    trial.total.add(&charge.date, "Покупка", -charge.amount)?;
    trial
        .book
        .schedules
        .get_mut(&charge.account_id)
        .expect("счёт проверен")
        .add(&charge.date, "Покупка", -charge.amount)
}
