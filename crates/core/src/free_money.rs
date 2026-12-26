//! «Свободно до дохода» (0.27): сколько денег можно тратить до ближайшего
//! известного прихода. Деньги сегодня на быстрых счетах прогноза минус
//! известные платежи до прихода (напоминания, займы, запланированные) и минус
//! резервы, отложенные внутри этих счетов. Делится на дни до прихода.

use std::collections::{BTreeMap, HashSet};

use rusqlite::Connection;
use serde::Serialize;

use crate::forecast::{self, Item};
use crate::{accounts, currencies, goals, time, Error, Result};

mod by_account;
mod choice;
mod purchase;
pub(crate) mod salary;
pub(crate) mod series;
pub mod simulation;
pub use by_account::{AccountForecast, DailyPlan, TransferTrial};
pub use choice::PurchaseOptions;
pub use purchase::{account_forecast, preview_card_purchase, preview_purchase, PurchasePreview};

/// Дальше этого ближайший доход не ищем: без него считаем до конца месяца.
pub const LOOK_AHEAD_DAYS: i64 = 62;

/// Резерв внутри счёта, в основной валюте.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReservePart {
    pub goal_id: String,
    pub name: String,
    pub account: String,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FreeMoney {
    pub base_currency: String,
    pub today: String,
    /// До какого дня (не включая его) считается: дата дохода или день после
    /// конца месяца.
    pub until: String,
    /// Ближайший известный доход; `None` — дохода в ближайшие два месяца нет,
    /// считается до конца месяца.
    pub income: Option<Item>,
    /// Дней до `until`, не меньше 1.
    pub days: i64,
    /// Деньги сегодня на счетах прогноза.
    pub liquid: i64,
    /// Известные платежи до дохода (суммы положительные).
    pub payments: Vec<Item>,
    pub payments_total: i64,
    /// Известные приходы до дохода, кроме него самого (возвраты долгов и т. п.).
    pub inflow_total: i64,
    /// Цели с учётом всех отметок до `until`, включая будущие.
    pub reserves: Vec<ReservePart>,
    pub reserved_total: i64,
    /// liquid − payments_total + inflow_total − reserved_total.
    pub free: i64,
    /// В день, округлено вниз; 0, если свободных денег нет.
    pub per_day: i64,
    pub missing_rates: Vec<String>,
}

/// Первый день после конца бюджетного месяца, в котором `today`.
fn after_month(conn: &rusqlite::Connection, today: &str) -> Result<String> {
    let p = crate::budgets::month_of(conn, today)?;
    Ok((time::parse_date(&p.end)? + chrono::Duration::days(1)).to_string())
}

pub fn until_income(conn: &rusqlite::Connection, today: &str) -> Result<FreeMoney> {
    let mut plan = Plan::new(conn, today, Horizon::Income)?;
    let items = forecast::known_items(
        conn,
        &plan.base,
        today,
        &plan.last,
        &plan.skip,
        &mut plan.missing,
    )?;
    // Доход сегодня уже не ждём: его либо получили, либо он в балансе завтра.
    let income = items
        .iter()
        .find(|i| i.amount > 0 && i.date.as_str() > today && i.kind != "debt")
        .cloned();
    let until = match &income {
        Some(i) => i.date.clone(),
        None => after_month(conn, today)?,
    };
    Ok(summarize(conn, plan, until, income, items)?.free)
}

#[derive(Clone, Copy)]
enum Horizon {
    Income,
    Salary,
}

#[derive(Clone)]
struct Plan<'a> {
    today: &'a str,
    last: String,
    base: String,
    skip: HashSet<String>,
    missing: Vec<String>,
    horizon: Horizon,
    accounts: Vec<forecast::LiquidAccount>,
}

impl<'a> Plan<'a> {
    fn new(conn: &Connection, today: &'a str, horizon: Horizon) -> Result<Self> {
        let last = time::parse_date(today)? + chrono::Duration::days(LOOK_AHEAD_DAYS);
        let skip = forecast::excluded_accounts(conn)?;
        let accounts = forecast::liquid_accounts(conn)?
            .into_iter()
            .filter(|a| !skip.contains(&a.id))
            .collect();
        Ok(Self {
            today,
            last: last.to_string(),
            base: currencies::base_currency(conn)?,
            skip,
            missing: Vec::new(),
            horizon,
            accounts,
        })
    }
}

fn amount(value: i128) -> Result<i64> {
    i64::try_from(value).map_err(|_| Error::Validation("Сумма вне допустимого диапазона".into()))
}

struct Summary {
    free: FreeMoney,
    inflows: Vec<Item>,
    snapshots: Vec<by_account::Snapshot>,
    /// Резерв сегодня и последующие изменения в основной валюте.
    reserve_changes: BTreeMap<String, i128>,
}

/// Одинаковые счета, резервы и правила для обоих горизонтов. Крупные суммы
/// складываем с запасом, чтобы переполнение не изменило знак остатка.
fn summarize(
    conn: &Connection,
    plan: Plan<'_>,
    until: String,
    income: Option<Item>,
    items: Vec<Item>,
) -> Result<Summary> {
    let Plan {
        today,
        base,
        accounts,
        horizon,
        mut missing,
        ..
    } = plan;
    let mut payments = Vec::new();
    let mut inflows = Vec::new();
    for i in items.into_iter().filter(|i| i.date < until) {
        if i.amount < 0 {
            payments.push(Item {
                amount: amount(-i128::from(i.amount))?,
                ..i
            });
        } else {
            inflows.push(i);
        }
    }
    let total = |items: &[Item]| amount(items.iter().map(|i| i128::from(i.amount)).sum());
    let payments_total = total(&payments)?;
    let inflow_total = total(&inflows)?;

    let mut liquid = 0i128;
    let mut reserves = Vec::new();
    let mut reserved_total = 0i128;
    let mut snapshots = Vec::new();
    let mut reserve_changes = BTreeMap::<String, i128>::new();
    let mut goals = goals::reserve_schedules(conn, today, &until)?;
    let mut rates = currencies::PeriodRates::new(&base);
    for a in accounts {
        let mut conv = |v: i64| rates.convert(conn, v, &a.currency_code, today);
        let balance = match horizon {
            Horizon::Income => accounts::balance(conn, &a.id, Some(today))?,
            Horizon::Salary => accounts::historical_balance(conn, &a.id, today)?,
        };
        // Пустой счёт за границей прогноза не требует курса. Платежи
        // конвертируются отдельно, а для резерва курс по-прежнему нужен.
        let bal = if matches!(horizon, Horizon::Salary)
            && balance == 0
            && a.opening_date >= until
            && !goals.contains_key(&a.id)
        {
            Some(0)
        } else {
            conv(balance)?
        };
        if let Some(bal) = bal {
            liquid += i128::from(bal);
        } else if !missing.contains(&a.currency_code) {
            missing.push(a.currency_code.clone());
        }
        let mut reserved = 0i128;
        let mut future = BTreeMap::<String, i128>::new();
        for g in goals.remove(&a.id).into_iter().flatten() {
            let mut previous = 0i128;
            let mut converted = 0i64;
            for (day, saved) in g.balances {
                if day == today {
                    reserved += i128::from(saved);
                } else {
                    *future.entry(day.clone()).or_default() += i128::from(saved) - previous;
                }
                previous = i128::from(saved);
                // Конвертируем накопленное целиком. Округление каждого взноса
                // отдельно может дать расхождение с итогом цели.
                if let Some(value) = conv(saved)? {
                    *reserve_changes.entry(day).or_default() +=
                        i128::from(value) - i128::from(converted);
                    converted = value;
                }
            }
            if previous > 0 && bal.is_some() {
                reserved_total += i128::from(converted);
                reserves.push(ReservePart {
                    goal_id: g.id,
                    name: g.name,
                    account: a.name.clone(),
                    amount: purchase::exact(converted.into())?,
                });
            }
        }
        // Даже без курса к основной валюте остаток в валюте счёта известен.
        if matches!(horizon, Horizon::Salary) {
            snapshots.push(by_account::Snapshot {
                account: a,
                balance,
                reserved,
                future,
            });
        }
    }
    let free =
        amount(liquid - i128::from(payments_total) + i128::from(inflow_total) - reserved_total)?;
    let days = (time::parse_date(&until)? - time::parse_date(today)?)
        .num_days()
        .max(1);
    let summary = FreeMoney {
        base_currency: base,
        today: today.to_string(),
        until,
        income,
        days,
        liquid: amount(liquid)?,
        payments,
        payments_total,
        inflow_total,
        reserves,
        reserved_total: amount(reserved_total)?,
        free,
        per_day: if free > 0 { free / days } else { 0 },
        missing_rates: missing,
    };
    Ok(Summary {
        free: summary,
        inflows,
        snapshots,
        reserve_changes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{create, AccountInput};
    use crate::goals::GoalInput;
    use crate::storage::Storage;
    use crate::transactions::{self, TxnInput};

    mod choice_tests;
    mod simulation_tests;

    fn acc(c: &rusqlite::Connection, name: &str, kind: &str, balance: i64) -> String {
        create(
            c,
            &AccountInput {
                name: name.into(),
                kind: kind.into(),
                currency_code: "RUB".into(),
                opening_balance: balance,
                opening_date: "2026-01-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap()
    }

    fn cleared(c: &Connection, kind: &str, date: &str, account: &str, amount: i64) -> String {
        let cat: String = c
            .query_row(
                "SELECT id FROM categories WHERE kind = ?1 LIMIT 1",
                [kind],
                |r| r.get(0),
            )
            .unwrap();
        transactions::create(
            c,
            &TxnInput {
                kind: kind.into(),
                date: date.into(),
                account_id: account.into(),
                amount,
                category_id: Some(cat),
                to_account_id: None,
                to_amount: None,
                payee: Some(
                    if kind == "income" {
                        "Заработная плата"
                    } else {
                        "Аренда"
                    }
                    .into(),
                ),
                note: None,
            },
        )
        .unwrap()
    }

    fn planned(c: &Connection, kind: &str, date: &str, account: &str, amount: i64) {
        let id = cleared(c, kind, date, account, amount);
        c.execute(
            "UPDATE transactions SET status = 'planned' WHERE id = ?1",
            [id],
        )
        .unwrap();
    }

    fn line<'a>(plan: &'a AccountForecast, id: &str) -> &'a by_account::AccountLine {
        plan.accounts.iter().find(|a| a.id == id).unwrap()
    }

    fn trial(from: &str, to: &str, amount: i64) -> TransferTrial {
        TransferTrial {
            from_account_id: from.into(),
            to_account_id: to.into(),
            currency_code: "RUB".into(),
            amount,
        }
    }

    #[test]
    fn trial_can_resolve_a_card_gap_or_move_it_to_the_source() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let a = acc(c, "Карта А", "debit", 200_000);
        let b = acc(c, "Карта Б", "debit", 800_000);
        planned(c, "expense", "2026-11-02", &a, 350_000);
        planned(c, "income", "2026-11-05", &a, 1_000_000);
        planned(c, "expense", "2026-11-05", &b, 9_000_000);
        let day = "2026-11-01";
        let changes = c.total_changes();
        let p = preview_purchase(c, day, None, None).unwrap();
        assert_eq!(p.account_forecast, account_forecast(c, day, None).unwrap());
        assert_eq!((p.before_shortfall, p.before.free), (0, 650_000));
        let check = |amount| account_forecast(c, day, Some(&trial(&b, &a, amount))).unwrap();
        let plan = check(150_000);
        assert_eq!(plan.until, "2026-11-05");
        let first = line(&plan, &a).before.shortfall.as_ref().unwrap();
        assert_eq!((first.date.as_str(), first.gap), ("2026-11-02", 150_000));
        assert_eq!(first.payments[0].title, "Аренда");
        assert_eq!(first.payments[0].amount, 350_000);
        let after = plan.trial.unwrap();
        assert_eq!((after.to.minimum, after.from.minimum), (0, 650_000));
        assert_eq!(after.to.closing + after.from.closing, plan.free);
        assert_eq!(check(149_999).trial.unwrap().to.needed, 1);
        assert_eq!(c.total_changes(), changes);

        planned(c, "expense", "2026-11-03", &b, 700_000);
        let plan = check(150_000);
        assert_eq!(line(&plan, &b).before.available, 100_000);
        let after = plan.trial.unwrap();
        assert!(after.to.shortfall.is_none());
        let moved = after.from.shortfall.unwrap();
        assert_eq!((moved.date.as_str(), moved.gap), ("2026-11-03", 50_000));
    }

    #[test]
    fn reserve_uses_each_days_balance_and_releases_only_on_the_marked_date() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let a = acc(c, "Карта", "debit", 100_000);
        let b = acc(c, "Другая", "debit", 0);
        let goal = goals::create(
            c,
            &GoalInput {
                name: "Отпуск".into(),
                target: 100_000,
                currency_code: "RUB".into(),
                account_id: Some(a.clone()),
                deadline: None,
                reserve: true,
            },
        )
        .unwrap();
        goals::deposit(c, &goal, "2026-10-31", 10_000).unwrap();
        goals::deposit(c, &goal, "2026-11-01", 10_000).unwrap();
        goals::deposit(c, &goal, "2026-11-02", 50_000).unwrap();
        goals::deposit(c, &goal, "2026-11-03", -40_000).unwrap();
        goals::deposit(c, &goal, "2026-11-05", 20_000).unwrap();
        planned(c, "expense", "2026-11-04", &a, 20_000);
        planned(c, "income", "2026-11-05", &a, 200_000);
        let changes = c.total_changes();
        let today = "2026-11-01";
        let p = preview_purchase(c, today, Some(40_000), Some("RUB")).unwrap();
        assert_eq!(p.before.until, "2026-11-05");
        assert_eq!(
            (p.before.reserved_total, p.before.reserves[0].amount),
            (30_000, 30_000)
        );
        assert_eq!((p.before.free, p.after_free), (50_000, 10_000));
        assert_eq!(until_income(c, today).unwrap().free, 50_000);
        assert_eq!(p.shortfall, 10_000);
        assert_eq!(p.shortfall_date.as_deref(), Some("2026-11-02"));
        let account = line(&p.account_forecast, &a);
        assert_eq!(account.reserved, 20_000);
        assert_eq!(
            (account.before.available, account.before.minimum),
            (30_000, 80_000)
        );
        let check = |day| {
            account_forecast(c, day, Some(&trial(&a, &b, 40_000)))
                .unwrap()
                .trial
                .unwrap()
                .from
        };
        let projected = check(today);
        assert_eq!((projected.closing, projected.needed), (40_000, 10_000));
        assert!(projected.shortfall.is_none());
        let risk = projected.reserve_risk.unwrap();
        assert_eq!((risk.date.as_str(), risk.gap), ("2026-11-02", 10_000));
        assert!(risk.payments.is_empty());
        assert_eq!(check("2026-11-02").needed, 10_000);
        assert_eq!(check("2026-11-03").needed, 0);
        assert_eq!(c.total_changes(), changes);
    }

    #[test]
    fn future_reserve_uses_the_cumulative_fx_value_and_stops_before_next_month() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card =
            accounts::create(c, &accounts::tests::input("Карта", "debit", "USD", 100)).unwrap();
        let goal = goals::create(
            c,
            &GoalInput {
                name: "Отпуск".into(),
                target: 100,
                currency_code: "USD".into(),
                account_id: Some(card.clone()),
                deadline: None,
                reserve: true,
            },
        )
        .unwrap();
        for day in ["2026-11-28", "2026-11-29", "2026-11-30", "2026-12-01"] {
            goals::deposit(c, &goal, day, 1).unwrap();
        }
        let today = "2026-11-28";
        let incomplete = account_forecast(c, today, None).unwrap();
        assert_eq!(incomplete.missing_rates, ["USD"]);
        assert_eq!(line(&incomplete, &card).before.available, 97);
        currencies::set_rate(c, today, "USD", "RUB", "90.4").unwrap();
        // Три цента по 90,4 ₽ за доллар дают вместе 271 копейку, по одному — 270.
        let p = preview_purchase(c, today, Some(8770), Some("RUB")).unwrap();
        assert_eq!(p.before.until, "2026-12-01");
        assert_eq!((p.before.liquid, p.before.reserved_total), (9040, 271));
        assert_eq!((p.after_free, p.shortfall), (-1, 1));
        assert_eq!(p.shortfall_date.as_deref(), Some("2026-11-30"));
    }

    #[test]
    fn reserves_first_shortfall_and_lowest_balance_are_distinct() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let a = acc(c, "Карта", "debit", 100_000);
        let goal = goals::create(
            c,
            &GoalInput {
                name: "Резерв".into(),
                target: 200_000,
                currency_code: "RUB".into(),
                account_id: Some(a.clone()),
                deadline: None,
                reserve: true,
            },
        )
        .unwrap();
        goals::deposit(c, &goal, "2026-10-31", 20_000).unwrap();
        planned(c, "expense", "2026-11-02", &a, 90_000);
        planned(c, "expense", "2026-11-03", &a, 8_000);
        planned(c, "expense", "2026-11-03", &a, 4_000);
        planned(c, "expense", "2026-11-04", &a, 3_000);
        let plan = account_forecast(c, "2026-11-01", None).unwrap();
        let before = &line(&plan, &a).before;
        let reserve = before.reserve_risk.as_ref().unwrap();
        let first = before.shortfall.as_ref().unwrap();
        assert_eq!((reserve.date.as_str(), reserve.gap), ("2026-11-02", 10_000));
        assert_eq!((first.date.as_str(), first.gap), ("2026-11-03", 2_000));
        assert_eq!(first.payments.len(), 2);
        assert_eq!(before.minimum_date, "2026-11-04");
        assert_eq!((before.minimum, before.needed), (-5_000, 25_000));
    }

    #[test]
    fn unassigned_payment_stays_separate_and_snoozed_payment_moves_to_its_day() {
        use crate::reminders::{self, Key, ReminderInput};
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let a = acc(c, "Карта", "debit", 40_000);
        let remind = |account_id, start: &str, amount| {
            let input = ReminderInput {
                title: "Занятия".into(),
                start_at: start.into(),
                repeat: "once".into(),
                amount: Some(amount),
                account_id,
                ..Default::default()
            };
            Key {
                source: "reminder".into(),
                ref_id: reminders::create(c, &input).unwrap(),
                scheduled_at: input.start_at,
            }
        };
        remind(None, "2026-11-02T09:00", 9_000);
        let key = remind(Some(a.clone()), "2026-10-27T09:00", 42_000);
        reminders::snooze(c, &key, "2026-11-03T11:00").unwrap();
        let plan = account_forecast(c, "2026-11-01", None).unwrap();
        assert_eq!(plan.unassigned.len(), 1);
        assert_eq!(plan.unassigned[0].amount, -9_000);
        let before = &line(&plan, &a).before;
        assert_eq!(before.shortfall.as_ref().unwrap().date, "2026-11-03");
        assert_eq!((before.closing, plan.free), (-2_000, -11_000));
        reminders::complete(c, &key, None).unwrap();
        let after = account_forecast(c, "2026-11-01", None).unwrap();
        assert_eq!(line(&after, &a).before.closing, 40_000);
    }

    #[test]
    fn snoozed_payment_moved_to_an_earlier_day_stays_in_both_forecasts_once() {
        use crate::reminders::{self, Key, ReminderInput};
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = acc(c, "Карта", "debit", 10_000);
        let input = ReminderInput {
            title: "Занятия".into(),
            start_at: "2026-11-10T09:00".into(),
            repeat: "once".into(),
            amount: Some(15_000),
            account_id: Some(card.clone()),
            ..Default::default()
        };
        let key = Key {
            source: "reminder".into(),
            ref_id: reminders::create(c, &input).unwrap(),
            scheduled_at: input.start_at,
        };
        reminders::edit_occurrence(c, &key, None, Some("2026-11-08T09:00")).unwrap();
        reminders::snooze(c, &key, "2026-11-12T11:00").unwrap();
        for day in ["2026-11-09", "2026-11-11", "2026-11-12"] {
            let p = preview_purchase(c, day, None, None).unwrap();
            assert_eq!(p.before.payments.len(), 1);
            assert_eq!(p.before_shortfall_date.as_deref(), Some("2026-11-12"));
            let before = &line(&p.account_forecast, &card).before;
            let risk = before.shortfall.as_ref().unwrap();
            assert_eq!((risk.date.as_str(), risk.gap), ("2026-11-12", 5_000));
            assert_eq!((p.before.free, before.closing), (-5_000, -5_000));
            assert_eq!(until_income(c, day).unwrap().free, -5_000);
        }
        reminders::complete(c, &key, None).unwrap();
        let after = account_forecast(c, "2026-11-12", None).unwrap();
        assert_eq!(line(&after, &card).before.closing, 10_000);
    }

    #[test]
    fn trial_requires_distinct_included_accounts_in_the_declared_currency() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let a = acc(c, "Карта", "debit", 100_000);
        let b = acc(c, "Вклад", "savings", 100_000);
        let check = |t| account_forecast(c, "2026-11-01", Some(&t));
        assert!(check(trial(&a, &b, 1)).is_ok());
        assert!(check(trial(&a, &a, 1)).is_err());
        assert!(check(trial(&a, &b, 0)).is_err());
        assert!(check(trial(&a, &b, 1 << 53)).is_err());
        assert!(check(trial(&a, "missing", 1)).is_err());
        forecast::set_excluded_accounts(c, std::slice::from_ref(&b)).unwrap();
        assert!(check(trial(&a, &b, 1)).is_err());
        forecast::set_excluded_accounts(c, &[]).unwrap();
        c.execute("UPDATE accounts SET currency_code='USD' WHERE id=?1", [&b])
            .unwrap();
        assert!(check(trial(&a, &b, 1)).is_err());
        let plan = account_forecast(c, "2026-11-01", None).unwrap();
        assert_eq!(plan.missing_rates, ["USD"]);
        assert_eq!(line(&plan, &b).before.start, 100_000);
    }

    #[test]
    fn reminders_outside_available_accounts_do_not_fund_a_purchase_or_set_the_payday() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = acc(c, "Карта", "debit", 100_000);
        let outside = acc(c, "Отдельный", "debit", 1_000_000);
        planned(c, "expense", "2026-11-03", &card, 90_000);
        let remind = |title: &str| {
            crate::reminders::create(
                c,
                &crate::reminders::ReminderInput {
                    title: title.into(),
                    start_at: "2026-11-02T10:00".into(),
                    repeat: "once".into(),
                    amount: Some(100_000),
                    txn_type: Some("income".into()),
                    account_id: Some(outside.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
        };
        let check = || {
            let p = preview_purchase(c, "2026-11-01", Some(50_000), Some("RUB")).unwrap();
            assert_eq!(p.before.liquid, 100_000);
            assert_eq!(p.before.inflow_total, 0);
            assert_eq!(p.before.until, "2026-12-01");
            assert_eq!(p.shortfall, 40_000);
            assert_eq!(p.shortfall_date.as_deref(), Some("2026-11-03"));
        };
        c.execute(
            "UPDATE accounts SET include_in_total = 0 WHERE id = ?1",
            [&outside],
        )
        .unwrap();
        remind("Подарок");
        check();
        remind("Зарплата");
        check();
        c.execute(
            "UPDATE accounts SET include_in_total = 1 WHERE id = ?1",
            [&outside],
        )
        .unwrap();
        accounts::set_archived(c, &outside, true).unwrap();
        check();
        accounts::set_archived(c, &outside, false).unwrap();
        forecast::set_excluded_accounts(c, std::slice::from_ref(&outside)).unwrap();
        check();
    }

    #[test]
    fn opening_amount_is_available_on_its_date_only_in_the_purchase_preview() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = acc(c, "Карта", "debit", 100_000);
        c.execute("UPDATE accounts SET opening_date = '2026-11-02'", [])
            .unwrap();
        let preview = |day| preview_purchase(c, day, Some(50_000), Some("RUB")).unwrap();
        let now = preview("2026-11-01");
        assert_eq!((now.before.liquid, now.shortfall), (0, 50_000));
        let tomorrow = preview("2026-11-02");
        assert_eq!((tomorrow.before.liquid, tomorrow.shortfall), (100_000, 0));
        assert_eq!(until_income(c, "2026-11-01").unwrap().liquid, 100_000);
        assert_eq!(
            accounts::balance(c, &card, Some("2026-11-01")).unwrap(),
            100_000
        );
    }

    #[test]
    fn future_opening_funds_later_payments_once_but_not_a_transfer_today() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = acc(c, "Зарплата", "debit", 100_000);
        c.execute("UPDATE accounts SET opening_date = '2026-11-02'", [])
            .unwrap();
        let other = acc(c, "Другая карта", "debit", 0);
        cleared(c, "expense", "2026-11-03", &card, 40_000);
        let changes = c.total_changes();
        let now = preview_purchase(c, "2026-11-01", None, None).unwrap();
        let a = line(&now.account_forecast, &card);
        assert!(!a.open);
        assert_eq!(now.before.until, "2026-12-01");
        assert_eq!(now.inflows.len(), 1);
        assert_eq!(now.inflows[0].kind, "opening");
        assert_eq!(now.inflows[0].date, "2026-11-02");
        assert_eq!((a.before.start, a.before.available), (0, 0));
        assert!(a.before.shortfall.is_none());
        assert_eq!((a.before.closing, now.before.free), (60_000, 60_000));
        assert_eq!(now.before_shortfall, 0);
        assert_eq!(
            a.before.closing,
            accounts::historical_balance(c, &card, "2026-11-03").unwrap()
        );
        let transfer = trial(&card, &other, 1);
        assert!(account_forecast(c, "2026-11-01", Some(&transfer)).is_err());
        let later = preview_purchase(c, "2026-11-02", None, None).unwrap();
        assert!(later.inflows.is_empty());
        assert_eq!(later.before.free, 60_000);
        assert_eq!(line(&later.account_forecast, &card).before.closing, 60_000);
        assert_eq!(c.total_changes(), changes);

        // День зарплаты уже вне окна прогноза, включая открытие счёта в этот день.
        planned(c, "income", "2026-11-02", &other, 300_000);
        let short = account_forecast(c, "2026-11-01", None).unwrap();
        assert_eq!(short.until, "2026-11-02");
        assert_eq!((short.free, line(&short, &card).before.closing), (0, 0));
    }

    #[test]
    fn future_cleared_payment_and_salary_are_counted_once_without_changing_forecast() {
        use crate::reminders::{self, Key, ReminderInput};
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = acc(c, "Карта", "debit", 100_000);
        let bill = cleared(c, "expense", "2026-11-02", &card, 90_000);
        transactions::set_spread(c, &bill, Some(3)).unwrap();
        cleared(c, "income", "2026-11-05", &card, 450_000);
        let check = || {
            let p = preview_purchase(c, "2026-11-01", Some(50_000), Some("RUB")).unwrap();
            assert_eq!(p.before.until, "2026-11-05");
            assert_eq!(p.before.liquid, 100_000);
            assert_eq!(p.before.payments.len(), 1);
            assert_eq!(p.before.payments[0].kind, "cleared");
            assert_eq!(p.before.payments_total, 90_000);
            assert_eq!(p.account_forecast.accounts[0].before.closing, 10_000);
            assert_eq!((p.after_free, p.shortfall), (-40_000, 40_000));
            assert_eq!(p.shortfall_date.as_deref(), Some("2026-11-02"));
        };
        check();
        let input = ReminderInput {
            title: "Аренда".into(),
            start_at: "2026-11-02T09:00".into(),
            repeat: "once".into(),
            amount: Some(90_000),
            account_id: Some(card),
            ..Default::default()
        };
        let key = Key {
            source: "reminder".into(),
            ref_id: reminders::create(c, &input).unwrap(),
            scheduled_at: input.start_at,
        };
        reminders::complete(c, &key, Some(&bill)).unwrap();
        check();
        let old = until_income(c, "2026-11-01").unwrap();
        assert_eq!((old.free, old.until.as_str()), (100_000, "2026-12-01"));
        let next = preview_purchase(c, "2026-11-02", None, None).unwrap();
        assert_eq!(
            (next.before.liquid, next.before.payments_total),
            (10_000, 0)
        );
    }

    #[test]
    fn future_transfers_only_change_liquidity_across_the_forecast_boundary() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = acc(c, "Карта", "debit", 100_000);
        let cash = acc(c, "Наличные", "cash", 0);
        let transfer = |from: &str, to: &str, value| {
            transactions::create(
                c,
                &TxnInput {
                    kind: "transfer".into(),
                    date: "2026-11-02".into(),
                    account_id: from.into(),
                    amount: value,
                    category_id: None,
                    to_account_id: Some(to.into()),
                    to_amount: None,
                    payee: Some("Зарплата".into()),
                    note: None,
                },
            )
            .unwrap();
        };
        transfer(&card, &cash, 80_000);
        transfer(&cash, &card, 10_000);
        let preview = || preview_purchase(c, "2026-11-01", Some(50_000), Some("RUB")).unwrap();
        let internal = preview();
        assert_eq!((internal.before.free, internal.shortfall), (100_000, 0));
        assert!(internal.inflows.is_empty() && internal.before.payments.is_empty());
        assert_eq!(
            line(&internal.account_forecast, &card).before.closing,
            30_000
        );
        assert_eq!(
            line(&internal.account_forecast, &cash).before.closing,
            70_000
        );
        forecast::set_excluded_accounts(c, &[cash]).unwrap();
        let outside = preview();
        assert!(outside.salary_title.is_none());
        assert_eq!((outside.before.free, outside.shortfall), (30_000, 20_000));
    }

    #[test]
    fn free_until_salary_minus_payments_and_reserves() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = acc(c, "Карта", "debit", 8_000_000);
        acc(c, "Наличные", "cash", 1_000_000);
        planned(c, "expense", "2026-11-03", &card, 3_000_000);
        planned(c, "income", "2026-11-10", &card, 10_000_000);
        // После дохода — не входит.
        planned(c, "expense", "2026-11-12", &card, 500_000);

        let vacation = goals::create(
            c,
            &GoalInput {
                name: "Отпуск".into(),
                target: 5_000_000,
                currency_code: "RUB".into(),
                account_id: Some(card.clone()),
                deadline: None,
                reserve: true,
            },
        )
        .unwrap();
        goals::deposit(c, &vacation, "2026-10-31", 2_000_000).unwrap();

        let f = until_income(c, "2026-10-31").unwrap();
        assert_eq!(f.until, "2026-11-10");
        assert_eq!(f.income.as_ref().unwrap().amount, 10_000_000);
        assert_eq!(f.days, 10);
        assert_eq!(f.liquid, 9_000_000);
        assert_eq!(f.payments_total, 3_000_000);
        assert_eq!(f.reserved_total, 2_000_000);
        assert_eq!(f.free, 4_000_000);
        assert_eq!(f.per_day, 400_000);
        assert_eq!(f.reserves[0].name, "Отпуск");

        let changes = c.total_changes();
        let preview = |price| preview_purchase(c, "2026-10-31", Some(price), Some("RUB"));
        let initial = preview_purchase(c, "2026-10-31", None, None).unwrap();
        assert_eq!(initial.before, f);
        assert_eq!(initial.after_free, f.free);
        let check = preview(1_000_001).unwrap();
        assert_eq!(check.before, f);
        assert_eq!(
            (check.after_free, check.after_per_day),
            (2_999_999, 299_999)
        );
        assert_eq!(check.shortfall, 0);
        assert_eq!(preview(1_000_001).unwrap(), check);
        let exact = preview(4_000_000).unwrap();
        assert_eq!((exact.after_free, exact.shortfall_date), (0, None));
        let over = preview(4_000_001).unwrap();
        assert_eq!(
            (over.after_free, over.after_per_day, over.shortfall),
            (-1, 0, 1)
        );
        assert_eq!(over.shortfall_date.as_deref(), Some("2026-11-03"));
        for price in [0, -1, i64::MAX] {
            assert!(preview(price).is_err());
        }
        for code in [None, Some("USD")] {
            assert!(preview_purchase(c, "2026-10-31", Some(100), code).is_err());
        }
        assert_eq!(c.total_changes(), changes);
        assert_eq!(accounts::balance(c, &card, None).unwrap(), 8_000_000);
        assert_eq!(goals::reserved_on(c, &card).unwrap(), 2_000_000);
        assert_eq!(
            preview_purchase(c, "2026-10-31", None, None).unwrap(),
            initial
        );

        // Резерв не больше свободного на счёте и не уходит в минус.
        assert!(goals::deposit(c, &vacation, "2026-10-31", 7_000_000).is_err());
        assert!(goals::deposit(c, &vacation, "2026-10-31", -2_500_000).is_err());
        let g = goals::list(c, "2026-10-31").unwrap();
        assert_eq!((g[0].saved, g[0].percent), (2_000_000, 40));
    }

    #[test]
    fn purchase_finds_salary_by_category_and_checks_each_day() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = acc(c, "Карта", "debit", 100_000);
        planned(c, "income", "2026-11-10", &card, 400_000);
        c.execute(
            "UPDATE transactions SET payee = 'Работодатель',
                category_id = (SELECT id FROM categories WHERE name = 'Заработная плата')",
            [],
        )
        .unwrap();
        planned(c, "expense", "2026-11-03", &card, 80_000);
        planned(c, "expense", "2026-11-10", &card, 130_000);
        crate::reminders::create(
            c,
            &crate::reminders::ReminderInput {
                title: "Подарок".into(),
                start_at: "2026-11-07T10:00".into(),
                repeat: "once".into(),
                amount: Some(50_000),
                txn_type: Some("income".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let changes = c.total_changes();
        assert_eq!(until_income(c, "2026-11-01").unwrap().until, "2026-11-07");
        let p = preview_purchase(c, "2026-11-01", Some(30_000), Some("RUB")).unwrap();
        assert_eq!(p.salary_title.as_deref(), Some("Работодатель"));
        assert_eq!(p.before.until, "2026-11-10");
        assert_eq!(p.before.payments_total, 80_000);
        assert_eq!(p.inflows[0].title, "Подарок");
        assert_eq!((p.before.free, p.after_free), (70_000, 40_000));
        assert_eq!(p.before_shortfall, 0);
        // Подарок получим только 7-го, а платёж уже 3-го.
        assert_eq!(p.shortfall, 10_000);
        assert_eq!(p.shortfall_date.as_deref(), Some("2026-11-03"));
        assert_eq!(c.total_changes(), changes);
    }

    #[test]
    fn other_income_does_not_replace_salary_or_change_the_budget_month() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        crate::settings::set(c, "month_start_day", "15").unwrap();
        let card = acc(c, "Карта", "debit", 10_000);
        planned(c, "income", "2026-11-13", &card, 2_000);
        c.execute(
            "UPDATE transactions SET payee = 'Проценты',
                category_id = (SELECT id FROM categories WHERE name = 'Полученные подарки')",
            [],
        )
        .unwrap();
        planned(c, "expense", "2026-11-14", &card, 13_000);
        planned(c, "expense", "2026-11-15", &card, 65_000);
        let p = preview_purchase(c, "2026-11-12", Some(5_000), Some("RUB")).unwrap();
        assert!(p.salary_title.is_none());
        assert_eq!(p.before.until, "2026-11-15");
        assert_eq!(p.account_forecast.until, p.before.until);
        assert_eq!(p.account_forecast.accounts[0].before.closing, -1_000);
        let daily = p.daily_plan.unwrap();
        assert_eq!(daily.free_by_day, [10_000, 12_000, -1_000]);
        assert_eq!(daily.remaining, 0);
        assert_eq!(p.before.days, 3);
        assert_eq!((p.before.free, p.after_free), (-1_000, -6_000));
        assert_eq!((p.before.per_day, p.after_per_day), (0, 0));
        assert_eq!((p.before_shortfall, p.shortfall), (1_000, 6_000));
        assert_eq!(p.shortfall_date.as_deref(), Some("2026-11-14"));
    }

    #[test]
    fn purchase_warns_on_missing_rate_and_uses_todays_rate() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = acc(c, "Карта", "debit", 1_000);
        c.execute("UPDATE accounts SET currency_code = 'USD'", [])
            .unwrap();
        planned(c, "expense", "2026-11-02", &card, 300);
        planned(c, "income", "2026-11-05", &card, 4_000);
        currencies::set_rate(c, "2026-11-02", "USD", "RUB", "95").unwrap();
        let check = || preview_purchase(c, "2026-11-01", Some(3_000), Some("RUB")).unwrap();
        let partial = check();
        assert_eq!(partial.before.until, "2026-11-05");
        assert_eq!(partial.before.missing_rates, ["USD"]);
        assert!(partial.daily_plan.is_none());
        assert_eq!(partial.salary_title.as_deref(), Some("Заработная плата"));
        currencies::set_rate(c, "2026-11-01", "USD", "RUB", "90").unwrap();
        let full = check();
        assert!(full.before.missing_rates.is_empty());
        assert_eq!(full.before.liquid, 90_000);
        assert_eq!(full.before.payments_total, 27_000);
        assert_eq!((full.after_free, full.after_per_day), (60_000, 15_000));
        cleared(c, "expense", "2026-11-01", &card, 101);
        let daily = check().daily_plan.unwrap();
        assert_eq!(
            (daily.amount, daily.spent, daily.remaining),
            (15_750, 9_090, 6_660)
        );
    }

    #[test]
    fn without_income_counts_to_month_end() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        acc(c, "Карта", "debit", 1_000_000);
        let f = until_income(c, "2026-10-21").unwrap();
        assert!(f.income.is_none());
        assert_eq!(f.until, "2026-11-01");
        assert_eq!((f.days, f.free, f.per_day), (11, 1_000_000, 90_909));

        // Резерв без счёта или в чужой валюте не создаётся.
        let bad = |account: Option<String>, cur: &str| {
            goals::create(
                c,
                &GoalInput {
                    name: "Ремонт".into(),
                    target: 100,
                    currency_code: cur.into(),
                    account_id: account,
                    deadline: None,
                    reserve: true,
                },
            )
        };
        assert!(bad(None, "RUB").is_err());
        let card: String = c
            .query_row("SELECT id FROM accounts", [], |r| r.get(0))
            .unwrap();
        assert!(bad(Some(card.clone()), "USD").is_err());
        assert!(bad(Some(card), "RUB").is_ok());
    }

    #[test]
    fn changing_a_goal_keeps_reserves_honest() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = acc(c, "Карта", "debit", 1_000_000);
        let small = acc(c, "Копилка", "savings", 100_000);
        let input = |account: Option<&String>, reserve: bool| GoalInput {
            name: "Ремонт".into(),
            target: 2_000_000,
            currency_code: "RUB".into(),
            account_id: account.cloned(),
            deadline: None,
            reserve,
        };
        let held = goals::create(c, &input(Some(&card), true)).unwrap();
        goals::deposit(c, &held, "2026-10-31", 500_000).unwrap();
        let manual = goals::create(c, &input(None, false)).unwrap();
        goals::deposit(c, &manual, "2026-10-31", 600_000).unwrap();

        // а) обычная цель с отметками → резерв: не больше свободного на счёте.
        assert!(goals::update(c, &manual, &input(Some(&card), true)).is_err());
        goals::deposit(c, &manual, "2026-10-31", -200_000).unwrap();
        goals::update(c, &manual, &input(Some(&card), true)).unwrap();
        // в) перенос резерва на счёт, где столько нет.
        assert!(goals::update(c, &manual, &input(Some(&small), true)).is_err());
        // б) резерв → цель со счётом: отметки не пропадают молча.
        assert!(goals::update(c, &manual, &input(Some(&card), false)).is_err());
        goals::update(c, &manual, &input(None, false)).unwrap();
        let g = goals::list(c, "2026-10-31").unwrap();
        let m = g.iter().find(|g| g.id == manual).unwrap();
        assert_eq!((m.saved, m.reserve), (400_000, false));

        // Счёт резерва удалён: цель становится обычной и редактируется.
        c.execute("UPDATE goals SET account_id = NULL WHERE id = ?1", [&held])
            .unwrap();
        let g = goals::list(c, "2026-10-31").unwrap();
        let h = g.iter().find(|g| g.id == held).unwrap();
        assert_eq!((h.saved, h.reserve), (500_000, false));
        goals::update(c, &held, &input(None, false)).unwrap();
    }
}
