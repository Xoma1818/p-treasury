//! Остатки на конец дня в валюте каждого счёта. Перевод между своими счетами
//! часто равен нулю для общей суммы, но у каждого счёта своя сторона перевода.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{purchase::exact, FreeMoney};
use crate::error::invalid;
use crate::forecast::{LiquidAccount, ScheduledItem};
use crate::{currencies, reconciliation, Result};

pub(super) struct Snapshot {
    pub account: LiquidAccount,
    pub balance: i64,
    pub reserved: i128,
    pub future: BTreeMap<String, i128>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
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

impl AccountForecast {
    /// Общая сумма известна не всегда, а для рекомендации по карте нужна
    /// ещё и привязка всех платежей к действующим счетам.
    pub(super) fn incomplete(&self) -> bool {
        !self.unassigned.is_empty()
            || !self.missing_rates.is_empty()
            || self
                .accounts
                .iter()
                .any(|a| (!a.open && !a.outside_period) || a.reconciliation_stale)
    }

    /// Расходы по дате списания на тех же счетах, что и начальный остаток.
    /// Весь чек входит один раз, независимо от распределения в бюджете.
    /// Возврат уменьшает расход, его излишек уже есть на счёте.
    fn spent_today(&self, conn: &Connection) -> Result<Option<(i64, Vec<DailyRow>)>> {
        let included: HashSet<_> = self.accounts.iter().map(|a| a.id.as_str()).collect();
        let mut stmt = conn.prepare_cached(
            "WITH excluded AS MATERIALIZED (SELECT id FROM analytics_excluded_transactions)
             SELECT t.id, t.account_id, a.name, a.currency_code, t.amount, t.refund,
                    coalesce(nullif(trim(t.payee), ''), c.name, ''), t.split_id IS NOT NULL,
                    t.type='transfer' OR t.unpaired_own_transfer,
                    t.id IN (SELECT id FROM excluded),
                    t.debt_id IS NOT NULL, coalesce(t.refund_of IN (SELECT id FROM excluded),0),
                    coalesce(c.spending_excluded,0) OR coalesce(parent.spending_excluded,0)
             FROM transactions t JOIN accounts a ON a.id = t.account_id
             LEFT JOIN categories c ON c.id=t.category_id
             LEFT JOIN categories parent ON parent.id=c.parent_id
             WHERE t.status='cleared' AND t.date=?1
               AND (t.type IN ('expense','transfer') OR t.refund OR t.unpaired_own_transfer)
             ORDER BY t.id DESC",
        )?;
        let mut rows = stmt.query([&self.today])?;
        let mut rates = currencies::PeriodRates::new(&self.base_currency);
        let mut spent = 0i128;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let currency: String = row.get(3)?;
            let amount = exact(i128::from(row.get::<_, i64>(4)?))?;
            let refund: bool = row.get(5)?;
            let reason = if row.get(8)? {
                Some(if row.get(10)? { "debt" } else { "transfer" })
            } else if !included.contains(row.get::<_, String>(1)?.as_str()) {
                Some("account")
            } else if row.get(9)? {
                Some(if row.get(12)? {
                    "category"
                } else if row.get(11)? {
                    "purchase"
                } else {
                    "excluded"
                })
            } else {
                None
            };
            let counted = if reason.is_none() {
                let signed = if refund { -amount } else { amount };
                let Some(value) = rates.convert(conn, signed, &currency, &self.today)? else {
                    return Ok(None);
                };
                spent += i128::from(value);
                Some(exact(i128::from(value))?)
            } else {
                None
            };
            entries.push(DailyRow {
                id: row.get(0)?,
                account: row.get(2)?,
                title: row.get(6)?,
                split: row.get(7)?,
                refund,
                currency,
                amount,
                counted,
                reason,
            });
        }
        Ok(Some((exact(spent.max(0))?, entries)))
    }
}

/// Строка движения, включая исключённые операции. Сумма учёта со знаком
/// в основной валюте, исходная — в валюте счёта. Части чека не суммируем
/// повторно, у каждой может быть собственная категория и отметка учёта.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DailyRow {
    pub id: String,
    pub account: String,
    pub title: String,
    pub split: bool,
    pub refund: bool,
    pub currency: String,
    pub amount: i64,
    pub counted: Option<i64>,
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyPlan {
    pub amount: i64,
    pub spent: i64,
    pub remaining: i64,
    pub limiting_date: String,
    pub rows: Vec<DailyRow>,
    /// Свободный остаток на конец каждого дня без условных ежедневных трат.
    /// Фактические списания за сегодня уже учтены в остатках.
    pub free_by_day: Vec<i64>,
    /// После резервов и обязательных платежей сегодня, до ожидаемых поступлений.
    pub(crate) before_inflows: i64,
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
    /// Счёт ещё не открыт и никак не участвует в расчётном периоде.
    pub outside_period: bool,
    pub can_pay: bool,
    pub reconciled_on: Option<String>,
    pub reconciliation_stale: bool,
    pub last_entry_on: Option<String>,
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
    /// После вычета резервов, включая уже назначенные на будущие даты.
    pub free_minimum: i64,
    pub free_minimum_date: String,
    pub free_closing: i64,
    pub first_gap: Option<Risk>,
    /// Возможная нехватка, если все сегодняшние списания пройдут раньше
    /// зачислений. Сумма в валюте этого прогноза, отдельно от first_gap.
    pub pending_gap: i64,
    /// Сколько не хватает на начало или на конец одного из дней.
    pub needed: i64,
    /// Сумма перевода, покрывающая также риск до зачислений сегодня.
    pub transfer_needed: i64,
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

#[derive(Clone, Default)]
struct Day {
    delta: i128,
    reserve_change: i128,
    payments: Vec<Payment>,
}

#[derive(Clone, Default)]
pub(super) struct Schedule {
    days: BTreeMap<String, Day>,
}

pub(super) struct DayBalance {
    pub date: String,
    pub closing: i64,
    pub free: i64,
    /// Сегодня не тратим ещё не поступившие деньги. Будущая покупка
    /// возможна после зачислений, запланированных на этот день.
    pub spendable: i64,
}

impl Schedule {
    pub(super) fn balances(
        &self,
        free: &FreeMoney,
        mut balance: i128,
        mut reserve: i128,
    ) -> Result<Vec<DayBalance>> {
        let today = crate::time::parse_date(&free.today)?;
        let mut result = Vec::new();
        for offset in 0..free.days {
            let date = (today + chrono::Duration::days(offset)).to_string();
            let opening = balance;
            if let Some(day) = self.days.get(&date) {
                balance += day.delta;
                reserve += day.reserve_change;
            }
            if reserve < 0 {
                return invalid("Проверьте взнос. Позже в резерве не хватит денег на снятие.");
            }
            let available = exact(balance - reserve)?;
            let spendable = if offset == 0 {
                exact(opening - self.due_today(&date) - reserve)?.min(available)
            } else {
                available
            };
            result.push(DayBalance {
                date,
                closing: exact(balance)?,
                free: available,
                spendable,
            });
        }
        Ok(result)
    }

    pub(super) fn change_reserve(&mut self, date: &str, change: i128) {
        self.days.entry(date.into()).or_default().reserve_change += change;
    }

    /// Поступления за сегодня ещё не получены. Сохраняем деньги на все
    /// списания, в том числе со счёта отправителя пробного перевода.
    fn due_today(&self, today: &str) -> i128 {
        self.days
            .get(today)
            .into_iter()
            .flat_map(|day| &day.payments)
            .map(|p| i128::from(p.amount))
            .sum()
    }

    /// Для одинаковой траты x каждый день к концу дня n нужно n * x.
    /// Уже списанное за сегодня возвращаем только для расчёта полного
    /// ориентира. Из остатка на счетах второй раз его не вычитаем.
    pub(super) fn daily_plan(
        &self,
        conn: &Connection,
        free: &FreeMoney,
        reserve: i128,
        forecast: &AccountForecast,
    ) -> Result<Option<DailyPlan>> {
        if forecast.incomplete() {
            return Ok(None);
        }
        let Some((spent, rows)) = forecast.spent_today(conn)? else {
            return Ok(None);
        };
        let mut plan = self.daily_budget(free, reserve, spent)?;
        plan.rows = rows;
        Ok(Some(plan))
    }

    /// Повторная примерка с дополнительными платежами меняет расписание,
    /// но использует те же фактические списания за сегодня.
    pub(super) fn daily_budget(
        &self,
        free: &FreeMoney,
        reserve: i128,
        spent: i64,
    ) -> Result<DailyPlan> {
        let balances = self.balances(free, i128::from(free.liquid), reserve)?;
        // Пока поступления за сегодня только ожидаются, оставляем деньги
        // на сегодняшние платежи. Завтра учитываем уже весь итог дня.
        let due = self.due_today(&free.today);
        let before_inflows = exact(i128::from(free.liquid) - reserve - due)?;
        let mut limit = (i128::from(before_inflows) + i128::from(spent)).max(0);
        let mut limiting_date = free.today.clone();
        let mut free_by_day = Vec::new();
        for (offset, day) in balances.into_iter().enumerate() {
            free_by_day.push(day.free);
            // Проверяем также дни без движений, особенно накануне прихода.
            let available =
                (i128::from(day.free) + i128::from(spent)).max(0) / (offset + 1) as i128;
            if available < limit {
                limit = available;
                limiting_date = day.date;
            }
        }
        let amount = exact(limit)?;
        Ok(DailyPlan {
            amount,
            spent,
            remaining: (amount - spent).max(0),
            limiting_date,
            rows: Vec::new(),
            free_by_day,
            before_inflows,
        })
    }

    pub(super) fn total(
        free: &FreeMoney,
        inflows: &[crate::forecast::Item],
        reserves: &BTreeMap<String, i128>,
    ) -> Result<Self> {
        let mut schedule = Self::default();
        for item in &free.payments {
            schedule.add(&item.date, &item.title, -item.amount)?;
        }
        for item in inflows {
            schedule.add(&item.date, &item.title, item.amount)?;
        }
        for (day, change) in reserves {
            // Сумма на сегодня вычитается ещё до ожидаемых поступлений.
            if day != &free.today {
                schedule.days.entry(day.clone()).or_default().reserve_change = *change;
            }
        }
        Ok(schedule)
    }

    pub(super) fn add(&mut self, date: &str, title: &str, amount: i64) -> Result<()> {
        let day = self.days.entry(date.into()).or_default();
        day.delta += i128::from(amount);
        if amount < 0 {
            day.payments.push(Payment {
                title: title.into(),
                amount: exact(-i128::from(amount))?,
            });
        }
        Ok(())
    }

    /// Сегодня платим сразу, даже если позже сегодня ожидаются поступления.
    /// Для будущего дня примеряем оплату после движений за этот день.
    pub(super) fn with_purchase(
        &self,
        today: &str,
        start: i128,
        reserve: i128,
        date: &str,
        price: i128,
    ) -> Result<Projection> {
        if date == today {
            return self.project(today, start - price, reserve);
        }
        let mut trial = self.clone();
        trial.add(date, "Покупка", exact(-price)?)?;
        trial.project(today, start, reserve)
    }

    /// Покупка уменьшает все последующие остатки на одну и ту же сумму.
    /// Нужна первая дата после последней нехватки цены с учётом резервов.
    /// Дефицит даже без покупки нельзя устранить переносом даты оплаты.
    pub(super) fn earliest(
        &self,
        today: &str,
        until: &str,
        start: i128,
        reserve: i128,
        price: i128,
    ) -> Result<Option<String>> {
        let mut free = start - reserve;
        let before_inflows = free - self.due_today(today);
        if before_inflows < 0 {
            return Ok(None);
        }
        let mut candidate = (before_inflows >= price).then(|| today.to_owned());
        for (date, day) in &self.days {
            free += day.delta - day.reserve_change;
            if free < 0 {
                return Ok(None);
            }
            if free < price {
                candidate = None;
            } else if candidate.is_none() {
                candidate = Some(if date == today {
                    // Доступность сейчас уже проверена без ожидаемых денег.
                    (crate::time::parse_date(today)? + chrono::Duration::days(1)).to_string()
                } else {
                    date.clone()
                });
            }
        }
        Ok(candidate.filter(|day| day.as_str() < until))
    }

    pub(super) fn project(
        &self,
        today: &str,
        start: i128,
        mut reserve: i128,
    ) -> Result<Projection> {
        let due = self.due_today(today);
        let before_inflows = start - reserve - due;
        // Если поступлений сегодня нет, обычный остаток на конец дня
        // уже показывает нехватку. Не дублируем её как условный риск.
        let pending_gap = if self.days.get(today).is_some_and(|day| day.delta + due > 0) {
            exact((-before_inflows).max(0))?
        } else {
            0
        };
        let mut p = Projection {
            start: exact(start)?,
            closing: exact(start)?,
            minimum: exact(start)?,
            minimum_date: today.into(),
            free_minimum: exact(start - reserve)?,
            free_minimum_date: today.into(),
            free_closing: exact(start - reserve)?,
            first_gap: None,
            pending_gap,
            needed: 0,
            transfer_needed: 0,
            available: 0,
            shortfall: None,
            reserve_risk: None,
        };
        // Перевод примеряем сейчас, до будущих поступлений за сегодня.
        let mut balance = start;
        let now = Day::default();
        let later = self.days.iter().map(|(date, day)| (date.as_str(), day));
        for (date, day) in std::iter::once((today, &now)).chain(later) {
            balance += day.delta;
            reserve += day.reserve_change;
            p.closing = exact(balance)?;
            p.free_closing = exact(balance - reserve)?;
            if p.free_closing < p.free_minimum {
                p.free_minimum = p.free_closing;
                p.free_minimum_date = date.into();
            }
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
            if balance < reserve && p.first_gap.is_none() {
                p.first_gap = Some(risk(reserve - balance)?);
            }
            if reserve > 0 && balance < reserve && p.reserve_risk.is_none() {
                p.reserve_risk = Some(risk(reserve - balance.max(0))?);
            }
        }
        p.needed = (-p.free_minimum).max(0);
        p.transfer_needed = p.needed.max(p.pending_gap);
        p.available = exact(i128::from(p.free_minimum).min(before_inflows).max(0))?;
        Ok(p)
    }
}

pub(super) struct Book {
    pub forecast: AccountForecast,
    pub schedules: HashMap<String, Schedule>,
}

pub(super) fn calculate(
    conn: &Connection,
    free: &FreeMoney,
    snapshots: Vec<Snapshot>,
    items: &[ScheduledItem],
    trial: Option<&TransferTrial>,
) -> Result<Book> {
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
            schedule.add(&item.date, &item.title, value)?;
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
            destination.add(&item.date, &item.title, credit.amount)?;
        }
    }
    let checks = reconciliation::latest(conn)?;
    let mut last_entry = conn.prepare_cached(
        "SELECT max(day) FROM (
            SELECT max(date) AS day FROM transactions
            WHERE account_id = ?1 AND status = 'cleared' AND date <= ?2
            UNION ALL
            SELECT max(date) AS day FROM transactions
            WHERE to_account_id = ?1 AND type = 'transfer' AND status = 'cleared' AND date <= ?2
        )",
    )?;
    for s in &snapshots {
        let a = &s.account;
        let check = checks.iter().find(|r| r.account_id == a.id);
        let open = a.opening_date <= free.today;
        let last_entry_on: Option<String> =
            last_entry.query_row([&a.id, &free.today], |r| r.get(0))?;
        let outside_period = a.opening_date >= free.until
            && s.balance == 0
            && s.reserved == 0
            && last_entry_on.is_none()
            && schedules[a.id.as_str()].1.days.is_empty();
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
            open,
            outside_period,
            can_pay: open && a.kind == "debit" && a.currency_code == free.base_currency,
            reconciled_on: check.map(|r| r.date.clone()),
            reconciliation_stale: check.is_some_and(|r| r.stale),
            last_entry_on,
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
    Ok(Book {
        forecast: result,
        schedules: schedules
            .into_iter()
            .map(|(id, (_, days))| (id.into(), days))
            .collect(),
    })
}
