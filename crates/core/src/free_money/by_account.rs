//! Остатки на конец дня в валюте каждого счёта. Перевод между своими счетами
//! часто равен нулю для общей суммы, но у каждого счёта своя сторона перевода.

use std::collections::{BTreeMap, HashMap};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{purchase::exact, FreeMoney};
use crate::error::invalid;
use crate::forecast::ScheduledItem;
use crate::{accounts::Account, currencies, Result};

pub(super) struct Snapshot {
    pub account: Account,
    pub balance: i64,
    pub reserved: i128,
    pub future: BTreeMap<String, i128>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferTrial {
    pub from_account_id: String,
    pub to_account_id: String,
    pub currency_code: String,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountForecast {
    pub today: String,
    /// Зарплата или первый день после бюджетного месяца. Сама дата не входит.
    pub until: String,
    pub base_currency: String,
    /// Итог общей примерки с учётом платежей без счёта и резервов.
    pub free: i64,
    pub accounts: Vec<AccountLine>,
    pub unassigned: Vec<Unassigned>,
    pub missing_rates: Vec<String>,
    pub trial: Option<TrialResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountLine {
    pub id: String,
    pub name: String,
    pub currency_code: String,
    pub symbol: String,
    pub minor_units: u32,
    pub open: bool,
    pub reserved: i64,
    pub before: Projection,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialResult {
    pub from: Projection,
    pub to: Projection,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Projection {
    pub start: i64,
    pub closing: i64,
    pub minimum: i64,
    pub minimum_date: String,
    /// Достаточно, чтобы весь срок не затронуть резерв и не уйти в минус.
    pub needed: i64,
    /// Сколько можно снять сегодня без нехватки на этом счёте до конца срока.
    pub available: i64,
    pub shortfall: Option<Risk>,
    pub reserve_risk: Option<Risk>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Risk {
    pub date: String,
    pub gap: i64,
    /// Все расходы этого дня, поскольку внутри дня порядок неизвестен.
    pub payments: Vec<Payment>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Payment {
    pub title: String,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unassigned {
    pub date: String,
    pub title: String,
    pub amount: i64,
    pub currency_code: String,
}

#[derive(Default)]
struct Day {
    delta: i128,
    reserve_change: i128,
    payments: Vec<Payment>,
}

#[derive(Default)]
struct Schedule {
    days: BTreeMap<String, Day>,
}

impl Schedule {
    fn add(&mut self, item: &ScheduledItem, amount: i64) -> Result<()> {
        let day = self.days.entry(item.date.clone()).or_default();
        day.delta += i128::from(amount);
        if amount < 0 {
            day.payments.push(Payment {
                title: item.title.clone(),
                amount: exact(-i128::from(amount))?,
            });
        }
        Ok(())
    }

    fn project(&self, today: &str, start: i128, mut reserve: i128) -> Result<Projection> {
        let mut p = Projection {
            start: exact(start)?,
            closing: exact(start)?,
            minimum: exact(start)?,
            minimum_date: today.into(),
            needed: 0,
            available: 0,
            shortfall: None,
            reserve_risk: None,
        };
        // Перевод примеряем сейчас, до будущих поступлений за сегодня.
        let mut balance = start;
        let mut margin = start - reserve;
        let now = Day::default();
        let later = self.days.iter().map(|(date, day)| (date.as_str(), day));
        for (date, day) in std::iter::once((today, &now)).chain(later) {
            balance += day.delta;
            reserve += day.reserve_change;
            margin = margin.min(balance - reserve);
            p.closing = exact(balance)?;
            if p.closing < p.minimum {
                p.minimum = p.closing;
                p.minimum_date = date.into();
            }
            let risk = |gap| -> Result<Risk> {
                Ok(Risk {
                    date: date.into(),
                    gap: exact(gap)?,
                    payments: day.payments.clone(),
                })
            };
            if balance < 0 && p.shortfall.is_none() {
                p.shortfall = Some(risk(-balance)?);
            }
            if reserve > 0 && balance < reserve && p.reserve_risk.is_none() {
                p.reserve_risk = Some(risk(reserve - balance.max(0))?);
            }
        }
        p.needed = exact((-margin).max(0))?;
        p.available = exact(margin.max(0))?;
        Ok(p)
    }
}

pub(super) fn calculate(
    conn: &Connection,
    free: &FreeMoney,
    snapshots: Vec<Snapshot>,
    items: &[ScheduledItem],
    trial: Option<&TransferTrial>,
) -> Result<AccountForecast> {
    let mut result = AccountForecast {
        today: free.today.clone(),
        until: free.until.clone(),
        free: free.free,
        base_currency: free.base_currency.clone(),
        accounts: Vec::new(),
        unassigned: Vec::new(),
        missing_rates: free.missing_rates.clone(),
        trial: None,
    };
    let mut schedules: HashMap<_, _> = snapshots
        .iter()
        .map(|s| {
            let mut schedule = Schedule::default();
            for (date, change) in &s.future {
                schedule
                    .days
                    .entry(date.clone())
                    .or_default()
                    .reserve_change = *change;
            }
            (
                s.account.id.as_str(),
                (s.account.currency_code.as_str(), schedule),
            )
        })
        .collect();
    for item in items {
        let Some(id) = item.account_id.as_deref() else {
            result.unassigned.push(Unassigned {
                date: item.date.clone(),
                title: item.title.clone(),
                amount: exact(i128::from(item.amount))?,
                currency_code: item.currency.clone(),
            });
            continue;
        };
        let Some((currency, schedule)) = schedules.get_mut(id) else {
            return invalid("Счёт платежа недоступен. Обновите прогноз.");
        };
        // Сумма напоминания может быть задана в другой валюте.
        if let Some(value) =
            currencies::convert(conn, item.amount, &item.currency, currency, &free.today)?
        {
            schedule.add(item, value)?;
        } else {
            let pair = format!("{} → {currency}", item.currency);
            if !result.missing_rates.contains(&pair) {
                result.missing_rates.push(pair);
            }
        }
        if let Some(credit) = &item.credit {
            let Some((_, destination)) = schedules.get_mut(credit.account_id.as_str()) else {
                return invalid("Счёт перевода недоступен. Обновите прогноз.");
            };
            destination.add(item, credit.amount)?;
        }
    }
    for s in &snapshots {
        let a = &s.account;
        let before =
            schedules[a.id.as_str()]
                .1
                .project(&free.today, i128::from(s.balance), s.reserved)?;
        result.accounts.push(AccountLine {
            id: a.id.clone(),
            name: a.name.clone(),
            currency_code: a.currency_code.clone(),
            symbol: a.currency_symbol.clone(),
            minor_units: a.minor_units,
            open: a.opening_date <= free.today,
            reserved: exact(s.reserved)?,
            before,
        });
    }
    if let Some(t) = trial {
        if t.from_account_id == t.to_account_id || t.amount <= 0 {
            return invalid("Выберите два разных счёта и положительную сумму перевода");
        }
        exact(i128::from(t.amount))?;
        let simulate = |id: &str, delta: i128| {
            let Some(a) = result.accounts.iter().find(|a| a.id == id && a.open) else {
                return invalid("Выберите действующий счёт, включённый в прогноз");
            };
            if a.currency_code != t.currency_code {
                return invalid("Для примерки нужны два счёта в одной валюте");
            }
            schedules[id].1.project(
                &free.today,
                i128::from(a.before.start) + delta,
                i128::from(a.reserved),
            )
        };
        result.trial = Some(TrialResult {
            from: simulate(&t.from_account_id, -i128::from(t.amount))?,
            to: simulate(&t.to_account_id, i128::from(t.amount))?,
        });
    }
    Ok(result)
}
