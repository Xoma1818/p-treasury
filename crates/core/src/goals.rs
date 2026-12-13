//! Цели накоплений: «Отпуск 150 000 ₽ к июлю». Прогресс берётся с привязанного
//! счёта (копилка, вклад) или из ручных пополнений; по темпу последних
//! месяцев считается, когда цель будет достигнута.

use chrono::{Duration, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::invalid;
use crate::{accounts, currencies, ids, time, Error, Result};

/// За сколько последних дней считается темп накопления.
const PACE_DAYS: i64 = 90;
const DAYS_IN_MONTH: f64 = 30.44;
/// Дальше этого прогноз даты не показывается: «больше 100 лет».
const FORECAST_MAX_DAYS: i64 = 100 * 365;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalInput {
    pub name: String,
    /// Сколько накопить, в минимальных единицах валюты.
    pub target: i64,
    pub currency_code: String,
    /// Счёт, остаток которого и есть накопленное (копилка, вклад). Без счёта —
    /// ручные пополнения.
    pub account_id: Option<String>,
    /// К какой дате, `YYYY-MM-DD`.
    pub deadline: Option<String>,
    /// Резерв: деньги лежат на обычном счёте `account_id` вместе с остальными,
    /// отложенное отмечается вручную и не считается свободным.
    #[serde(default)]
    pub reserve: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum FundingInput {
    Off,
    Monthly { amount: i64 },
    Refill,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    pub id: String,
    pub name: String,
    pub target: i64,
    pub currency_code: String,
    pub currency_symbol: String,
    pub minor_units: u32,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
    pub deadline: Option<String>,
    /// Резерв внутри счёта `account_id`.
    pub reserve: bool,
    /// Накоплено сейчас (в валюте цели).
    pub saved: i64,
    /// 0–100.
    pub percent: u32,
    pub remaining: i64,
    /// Сколько в среднем прибавляется в месяц (за последние 3 месяца).
    pub pace_per_month: Option<i64>,
    /// Когда цель будет достигнута при нынешнем темпе.
    pub forecast_date: Option<String>,
    /// При нынешнем темпе цель достигается больше чем через 100 лет: даты нет.
    pub forecast_far: bool,
    /// Сколько откладывать в месяц, чтобы успеть к сроку.
    pub need_per_month: Option<i64>,
    /// Режим подсказки для ручной цели или резерва, если выбран.
    pub funding_mode: Option<String>,
    pub monthly_amount: Option<i64>,
    /// Сколько осталось отложить в этом бюджетном месяце или до суммы цели.
    pub need_this_period: Option<i64>,
    /// `reached`, `on_track` (успевает к сроку или срока нет), `behind`, `no_pace`.
    pub status: String,
    /// Нет курса валюты счёта к валюте цели: накопленное не посчитать.
    pub missing_rate: bool,
    /// Р26: место в очереди (1 — самая важная); 0 — не задано.
    pub priority: i64,
    /// Р26: доля свободных денег для цели, сотые процента; `None` — по очереди.
    pub share_bp: Option<i64>,
}

/// Р26: сколько из свободных денег положить в цель (подсказка, без переводов).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitPart {
    pub goal_id: String,
    pub name: String,
    /// В основной валюте.
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Split {
    pub base_currency: String,
    /// Что раскладываем.
    pub total: i64,
    /// «share» — по долям целей, «priority» — по очереди: сначала первая, пока не наберётся.
    pub mode: String,
    pub parts: Vec<SplitPart>,
    /// Что осталось нераспределённым.
    pub left: i64,
    /// Цели, у которых нет курса к основной валюте: их пропустили.
    pub skipped: Vec<String>,
}

fn check(conn: &Connection, input: &GoalInput) -> Result<(String, Option<String>, Option<String>)> {
    let name = input.name.trim();
    if name.is_empty() {
        return invalid("введите название цели, например «Отпуск»");
    }
    if input.target <= 0 {
        return invalid("сумма цели должна быть больше нуля");
    }
    currencies::get(conn, &input.currency_code)?;
    let account = input
        .account_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(a) = &account {
        accounts::head(conn, a)?;
    }
    if input.reserve {
        let Some(a) = &account else {
            return invalid("выберите счёт, на котором лежат деньги резерва");
        };
        let cur: String = conn.query_row(
            "SELECT currency_code FROM accounts WHERE id = ?1",
            [a],
            |r| r.get(0),
        )?;
        if cur != input.currency_code {
            return invalid("резерв ведётся в валюте своего счёта");
        }
    }
    let deadline = input
        .deadline
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(d) = &deadline {
        time::check_date(d)?;
    }
    Ok((name.to_string(), account, deadline))
}

pub fn create(conn: &Connection, input: &GoalInput) -> Result<String> {
    let (name, account, deadline) = check(conn, input)?;
    let id = ids::new_id();
    let now = time::now_utc();
    conn.execute(
        "INSERT INTO goals (id, name, target, currency_code, account_id, deadline, reserve, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        params![id, name, input.target, input.currency_code, account, deadline, input.reserve, now],
    )?;
    Ok(id)
}

pub fn update(conn: &Connection, id: &str, input: &GoalInput) -> Result<()> {
    update_fields(conn, id, input, false)
}

fn update_fields(
    conn: &Connection,
    id: &str,
    input: &GoalInput,
    replace_funding: bool,
) -> Result<()> {
    let (name, account, deadline) = check(conn, input)?;
    let old: Option<(Option<String>, bool, String, bool)> = conn
        .query_row(
            "SELECT account_id, reserve, currency_code, monthly_amount IS NOT NULL FROM goals WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((old_account, old_reserve, old_currency, monthly)) = old else {
        return Err(Error::NotFound("цель"));
    };
    if old_currency != input.currency_code {
        let history: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM goal_deposits WHERE goal_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if history {
            return invalid("у цели есть история пополнений, поэтому валюту изменить нельзя");
        }
        if monthly && !replace_funding && (account.is_none() || input.reserve) {
            return invalid("укажите сумму ежемесячного пополнения в новой валюте цели");
        }
    }
    // Резерв без счёта (счёт удалили) считается обычной целью с отметками.
    let old_reserve = old_reserve && old_account.is_some();
    if old_reserve && !input.reserve && account.is_some() && deposits_sum(conn, id)? != 0 {
        return invalid(
            "сначала возьмите отложенное из резерва: у цели со счётом отметок не бывает",
        );
    }
    if input.reserve && (!old_reserve || old_account != account) {
        if let Some(acc) = &account {
            check_reserve(conn, acc, id, None)?;
        }
    }
    let n = conn.execute(
        "UPDATE goals SET name = ?2, target = ?3, currency_code = ?4, account_id = ?5, deadline = ?6,
                reserve = ?7, updated_at = ?8,
                funding_mode = CASE WHEN ?5 IS NULL OR ?7 = 1 THEN funding_mode END,
                monthly_amount = CASE WHEN ?5 IS NULL OR ?7 = 1 THEN monthly_amount END
         WHERE id = ?1",
        params![id, name, input.target, input.currency_code, account, deadline, input.reserve, time::now_utc()],
    )?;
    if n == 0 {
        return Err(Error::NotFound("цель"));
    }
    Ok(())
}

pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    if conn.execute("DELETE FROM goals WHERE id = ?1", [id])? == 0 {
        return Err(Error::NotFound("цель"));
    }
    Ok(())
}

/// Ручное пополнение цели (с минусом — взяли из накопленного).
pub fn deposit(conn: &Connection, goal_id: &str, date: &str, amount: i64) -> Result<()> {
    time::check_date(date)?;
    if amount == 0 {
        return invalid("введите сумму пополнения");
    }
    let tx = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    add_deposit(conn, goal_id, date, amount)?;
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(())
}

fn add_deposit(conn: &Connection, goal_id: &str, date: &str, amount: i64) -> Result<()> {
    let row: Option<(Option<String>, bool)> = conn
        .query_row(
            "SELECT account_id, reserve FROM goals WHERE id = ?1",
            [goal_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match row {
        None => return Err(Error::NotFound("цель")),
        Some((Some(acc), true)) if amount > 0 => {
            check_reserve(conn, &acc, goal_id, Some((date, amount)))?;
        }
        Some((Some(_), false)) => {
            return invalid("цель привязана к счёту: пополняйте сам счёт переводом")
        }
        Some(_) if amount < 0 => {
            // Резерв и ручная цель подчиняются одному правилу. Задняя дата
            // не должна лишить покрытия и более позднее изъятие.
            let inserted = conn.execute(
                "WITH movements(day, delta) AS (
                     SELECT date, amount FROM goal_deposits WHERE goal_id = ?2
                     UNION ALL SELECT ?3, ?4
                 ), balances AS (
                     SELECT day, sum(sum(delta)) OVER (ORDER BY day) AS balance
                     FROM movements GROUP BY day
                 )
                 INSERT INTO goal_deposits (id, goal_id, date, amount, created_at)
                 SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS (
                     SELECT 1 FROM balances WHERE day >= ?3 AND balance < 0
                 )",
                params![ids::new_id(), goal_id, date, amount, time::now_utc()],
            )?;
            if inserted == 0 {
                return invalid("в цели недостаточно накоплений для изъятия на эту дату");
            }
            return Ok(());
        }
        Some(_) => {}
    }
    conn.execute(
        "INSERT INTO goal_deposits (id, goal_id, date, amount, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![ids::new_id(), goal_id, date, amount, time::now_utc()],
    )?;
    Ok(())
}

/// При пополнении добавляется одна отметка, при переносе цели — вся её история.
/// Сверяем конец каждого дня с движениями по счёту или резервам. Дни, на которые
/// правка не влияет, не блокируют её из-за прежнего дефицита на счёте.
fn check_reserve(
    conn: &Connection,
    account: &str,
    goal: &str,
    deposit: Option<(&str, i64)>,
) -> Result<()> {
    let opening: i64 = conn.query_row(
        "SELECT opening_balance FROM accounts WHERE id = ?1",
        [account],
        |r| r.get(0),
    )?;
    // Как в accounts::balance, начальный остаток учитывается и до даты открытия.
    let mut stmt = conn.prepare(
        "WITH changes(day, cash, held, added) AS (
             SELECT date, CASE WHEN type IN ('income','adjustment') THEN amount ELSE -amount END, 0, 0
             FROM transactions WHERE account_id = ?1 AND status = 'cleared'
             UNION ALL
             SELECT date, to_amount, 0, 0 FROM transactions
             WHERE to_account_id = ?1 AND type = 'transfer' AND status = 'cleared'
             UNION ALL
             SELECT d.date, 0, d.amount, 0 FROM goal_deposits d JOIN goals g ON g.id = d.goal_id
             WHERE g.account_id = ?1 AND g.reserve = 1 AND g.archived = 0
             UNION ALL
             SELECT date, 0, 0, amount FROM goal_deposits WHERE goal_id = ?2 AND ?3 IS NULL
             UNION ALL
             SELECT ?3, 0, 0, ?4 WHERE ?3 IS NOT NULL
         )
         SELECT day, sum(cash), sum(held), sum(added) FROM changes GROUP BY day ORDER BY day",
    )?;
    let mut rows = stmt.query(params![
        account,
        goal,
        deposit.map(|d| d.0),
        deposit.map(|d| d.1)
    ])?;
    let (mut free, mut added) = (i128::from(opening), 0i128);
    while let Some(row) = rows.next()? {
        free += i128::from(row.get::<_, i64>(1)?) - i128::from(row.get::<_, i64>(2)?);
        added += i128::from(row.get::<_, i64>(3)?);
        if added > 0 && added > free {
            let day: String = row.get(0)?;
            return invalid(format!(
                "к концу дня {day} на счёте не хватит денег для резерва"
            ));
        }
    }
    Ok(())
}

fn deposits_sum(conn: &Connection, goal_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(sum(amount), 0) FROM goal_deposits WHERE goal_id = ?1",
        [goal_id],
        |r| r.get(0),
    )?)
}

/// Сколько отложено в резервы на счёте к сегодняшней дате (в валюте счёта).
pub fn reserved_on(conn: &Connection, account_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(sum(d.amount), 0) FROM goal_deposits d JOIN goals g ON g.id = d.goal_id
         WHERE g.reserve = 1 AND g.archived = 0 AND g.account_id = ?1 AND d.date <= ?2",
        params![account_id, time::today_local()],
        |r| r.get(0),
    )?)
}

/// Резервы по счетам на сегодня в валюте каждого счёта.
pub fn reserves_by_account(conn: &Connection) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT g.account_id, COALESCE(sum(d.amount), 0) FROM goals g
         LEFT JOIN goal_deposits d ON d.goal_id = g.id AND d.date <= ?1
         WHERE g.reserve = 1 AND g.archived = 0 AND g.account_id IS NOT NULL
         GROUP BY g.account_id",
    )?;
    let rows = stmt.query_map([time::today_local()], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) struct ReserveSchedule {
    pub id: String,
    pub name: String,
    /// Зарезервировано к концу дня в валюте счёта. Сегодня включает всю историю.
    pub balances: Vec<(String, i64)>,
}

/// Движения внутри цели не записываются в журнал. Сводим их отдельно по дням,
/// сохраняя изъятия и пополнения только до границы прогноза.
pub(crate) fn reserve_schedules(
    conn: &Connection,
    today: &str,
    until: &str,
) -> Result<std::collections::HashMap<String, Vec<ReserveSchedule>>> {
    let mut stmt = conn.prepare(
        "WITH changes AS (
             SELECT g.id, g.name, g.account_id, g.deadline, g.created_at,
                    max(d.date, ?1) AS day, sum(d.amount) AS delta
             FROM goals g JOIN goal_deposits d ON d.goal_id = g.id
             WHERE g.reserve = 1 AND g.archived = 0 AND g.account_id IS NOT NULL AND d.date < ?2
             GROUP BY g.id, day
         )
         SELECT account_id, id, name, day, sum(delta) OVER (PARTITION BY id ORDER BY day)
         FROM changes ORDER BY deadline IS NULL, deadline, created_at, id, day",
    )?;
    let mut result = std::collections::HashMap::<String, Vec<ReserveSchedule>>::new();
    let mut rows = stmt.query(params![today, until])?;
    while let Some(row) = rows.next()? {
        let account = result.entry(row.get(0)?).or_default();
        let id: String = row.get(1)?;
        if account.last().is_none_or(|goal| goal.id != id) {
            account.push(ReserveSchedule {
                id,
                name: row.get(2)?,
                balances: Vec::new(),
            });
        }
        account
            .last_mut()
            .unwrap()
            .balances
            .push((row.get(3)?, row.get::<_, i64>(4)?.max(0)));
    }
    Ok(result)
}

/// Все цели с прогрессом и прогнозом на `today`.
pub fn list(conn: &Connection, today: &str) -> Result<Vec<Goal>> {
    let today_d = time::parse_date(today)?;
    let since = (today_d - Duration::days(PACE_DAYS)).to_string();
    let mut stmt = conn.prepare(
        "SELECT g.id, g.name, g.target, g.currency_code, c.symbol, c.minor_units, g.account_id, a.name,
                a.currency_code, g.deadline, substr(g.created_at, 1, 10), g.reserve
         FROM goals g JOIN currencies c ON c.code = g.currency_code
         LEFT JOIN accounts a ON a.id = g.account_id
         WHERE g.archived = 0 ORDER BY g.deadline IS NULL, g.deadline, g.created_at",
    )?;
    type Row = (
        String,
        String,
        i64,
        String,
        String,
        u32,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        bool,
    );
    let rows: Vec<Row> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
                r.get(11)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (
        id,
        name,
        target,
        currency,
        symbol,
        mu,
        account_id,
        account_name,
        account_cur,
        deadline,
        created,
        reserve,
    ) in rows
    {
        let reserve = reserve && account_id.is_some();
        let mut missing_rate = false;
        let (saved, gained, window) = match (&account_id, &account_cur) {
            (Some(acc), Some(cur)) if !reserve => {
                let now = accounts::balance(conn, acc, Some(today))?;
                let before = accounts::balance(conn, acc, Some(&since))?;
                let conv = |v: i64| currencies::convert(conn, v, cur, &currency, today);
                match (conv(now)?, conv(now - before)?) {
                    (Some(s), Some(g)) => (s, g, PACE_DAYS),
                    _ => {
                        missing_rate = true;
                        (0, 0, PACE_DAYS)
                    }
                }
            }
            _ => {
                let saved: i64 = conn.query_row(
                    "SELECT COALESCE(sum(amount), 0) FROM goal_deposits WHERE goal_id = ?1 AND date <= ?2",
                    params![id, today],
                    |r| r.get(0),
                )?;
                let gained: i64 = conn.query_row(
                    "SELECT COALESCE(sum(amount), 0) FROM goal_deposits WHERE goal_id = ?1 AND date > ?2 AND date <= ?3",
                    params![id, since, today],
                    |r| r.get(0),
                )?;
                // Молодая цель: темп считается с её создания, но не меньше чем за месяц.
                let age = time::parse_date(&created)
                    .map(|c| (today_d - c).num_days())
                    .unwrap_or(PACE_DAYS);
                (saved, gained, age.clamp(30, PACE_DAYS))
            }
        };
        let remaining = (target - saved).max(0);
        let percent = ((saved.max(0) as f64 / target as f64) * 100.0)
            .floor()
            .min(100.0) as u32;
        let pace =
            (gained > 0).then(|| (gained as f64 * DAYS_IN_MONTH / window as f64).round() as i64);
        let days_to_goal = match pace {
            Some(p) if remaining > 0 && p > 0 => {
                Some((remaining as f64 / p as f64 * DAYS_IN_MONTH).ceil())
            }
            _ => None,
        };
        // При темпе в копейки дата уходит на тысячи лет вперёд: вместо неё «больше 100 лет».
        let forecast_far = days_to_goal.is_some_and(|d| d > FORECAST_MAX_DAYS as f64);
        let forecast = days_to_goal
            .filter(|_| !forecast_far)
            .and_then(|d| today_d.checked_add_signed(Duration::days(d as i64)))
            .map(|d| d.to_string());
        let need = deadline
            .as_deref()
            .and_then(|d| time::parse_date(d).ok())
            .map(|d: NaiveDate| {
                let months = ((d - today_d).num_days() as f64 / DAYS_IN_MONTH).max(1.0);
                (remaining as f64 / months).ceil() as i64
            });
        let status = if remaining == 0 {
            "reached"
        } else if pace.is_none() {
            "no_pace"
        } else if forecast_far && deadline.is_some() {
            "behind"
        } else if let (Some(d), Some(f)) = (&deadline, &forecast) {
            if f <= d {
                "on_track"
            } else {
                "behind"
            }
        } else {
            "on_track"
        };
        out.push(Goal {
            id,
            name,
            target,
            currency_code: currency,
            currency_symbol: symbol,
            minor_units: mu,
            account_id,
            account_name,
            deadline,
            reserve,
            saved,
            percent,
            remaining,
            pace_per_month: pace,
            forecast_date: forecast,
            forecast_far,
            need_per_month: need.filter(|_| remaining > 0),
            funding_mode: None,
            monthly_amount: None,
            need_this_period: None,
            status: status.to_string(),
            missing_rate,
            priority: 0,
            share_bp: None,
        });
    }
    let mut stmt = conn.prepare(
        "SELECT id, priority, share_bp, funding_mode, monthly_amount FROM goals WHERE archived = 0",
    )?;
    type GoalOptions = (i64, Option<i64>, Option<String>, Option<i64>);
    let mut extra: std::collections::HashMap<String, GoalOptions> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let period = extra
        .values()
        .any(|(_, _, mode, _)| mode.as_deref() == Some("monthly"))
        .then(|| crate::budgets::month_of(conn, today))
        .transpose()?;
    for g in &mut out {
        if let Some((priority, share, mode, monthly)) = extra.remove(&g.id) {
            g.priority = priority;
            g.share_bp = share;
            g.need_this_period = match (mode.as_deref(), monthly, period.as_ref()) {
                (Some("monthly"), Some(plan), Some(period)) => {
                    let deposited: i64 = conn.query_row(
                        "SELECT COALESCE(sum(amount), 0) FROM goal_deposits
                         WHERE goal_id = ?1 AND date BETWEEN ?2 AND ?3",
                        params![g.id, period.start, today],
                        |r| r.get(0),
                    )?;
                    Some(plan.saturating_sub(deposited).clamp(0, g.remaining))
                }
                (Some("refill"), _, _) => Some(g.remaining),
                _ => None,
            };
            g.funding_mode = mode;
            g.monthly_amount = monthly;
        }
    }
    // Цели с приоритетом — первыми по порядку, остальные как раньше (по сроку).
    out.sort_by_key(|g| (g.priority == 0, g.priority));
    Ok(out)
}

/// Р26: очередь целей — `ids` по важности, первая — самая важная.
pub fn set_priority(conn: &Connection, ids: &[String]) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("UPDATE goals SET priority = 0", [])?;
    for (i, id) in ids.iter().enumerate() {
        let n = tx.execute(
            "UPDATE goals SET priority = ?2 WHERE id = ?1",
            params![id, i as i64 + 1],
        )?;
        if n == 0 {
            return Err(Error::NotFound("цель"));
        }
    }
    tx.commit()?;
    Ok(())
}

/// Цель, доля свободных денег и режим подсказки сохраняются как одно изменение.
/// `None` в настройках оставляет прежнее значение, пока режим совместим с целью.
pub fn save_with_options(
    conn: &mut Connection,
    id: Option<&str>,
    input: &GoalInput,
    share: Option<Option<i64>>,
    funding: Option<&FundingInput>,
) -> Result<String> {
    let tx = conn.transaction()?;
    let id = match id {
        Some(id) => {
            update_fields(&tx, id, input, funding.is_some())?;
            id.to_string()
        }
        None => create(&tx, input)?,
    };
    if let Some(bp) = share {
        set_share(&tx, &id, bp)?;
    }
    if let Some(funding) = funding {
        let (mode, amount) = match funding {
            FundingInput::Off => (None, None),
            FundingInput::Monthly { amount } if *amount > 0 => (Some("monthly"), Some(*amount)),
            FundingInput::Monthly { .. } => {
                return invalid("укажите сумму ежемесячного пополнения больше нуля");
            }
            FundingInput::Refill => (Some("refill"), None),
        };
        let dedicated_account =
            input.account_id.as_deref().is_some_and(|id| !id.is_empty()) && !input.reserve;
        if mode.is_some() && dedicated_account {
            return invalid("режим пополнения доступен для ручной цели или резерва");
        }
        tx.execute(
            "UPDATE goals SET funding_mode = ?2, monthly_amount = ?3 WHERE id = ?1",
            params![id, mode, amount],
        )?;
    }
    tx.commit()?;
    Ok(id)
}

pub fn set_share(conn: &Connection, id: &str, share_bp: Option<i64>) -> Result<()> {
    if share_bp.is_some_and(|b| !(0..=10_000).contains(&b)) {
        return invalid("доля — от 0 до 100 %");
    }
    let others: i64 = conn.query_row(
        "SELECT COALESCE(sum(share_bp), 0) FROM goals WHERE archived = 0 AND id <> ?1",
        [id],
        |r| r.get(0),
    )?;
    if others + share_bp.unwrap_or(0) > 10_000 {
        return invalid("доли целей вместе больше 100 %");
    }
    let n = conn.execute(
        "UPDATE goals SET share_bp = ?2 WHERE id = ?1",
        params![id, share_bp],
    )?;
    if n == 0 {
        return Err(Error::NotFound("цель"));
    }
    Ok(())
}

/// Р26: как разложить `total` (в основной валюте) по незакрытым целям. Если у целей
/// заданы доли — по долям, иначе по очереди. Цель не получает больше, чем ей осталось.
pub fn split(conn: &Connection, today: &str, total: i64) -> Result<Split> {
    let base = currencies::base_currency(conn)?;
    let goals: Vec<Goal> = list(conn, today)?
        .into_iter()
        .filter(|g| g.remaining > 0 && !g.missing_rate)
        .collect();
    let by_share = goals.iter().any(|g| g.share_bp.is_some_and(|b| b > 0));
    let mut parts = Vec::new();
    let mut skipped = Vec::new();
    let mut left = total.max(0);
    for g in &goals {
        if by_share && !g.share_bp.is_some_and(|b| b > 0) {
            continue;
        }
        let Some(need) = currencies::convert(conn, g.remaining, &g.currency_code, &base, today)?
        else {
            skipped.push(g.name.clone());
            continue;
        };
        let want = if by_share {
            total.max(0) * g.share_bp.unwrap_or(0) / 10_000
        } else {
            left
        };
        let amount = want.min(need).min(left);
        if amount > 0 {
            left -= amount;
            parts.push(SplitPart {
                goal_id: g.id.clone(),
                name: g.name.clone(),
                amount,
            });
        }
    }
    Ok(Split {
        base_currency: base,
        total: total.max(0),
        mode: if by_share { "share" } else { "priority" }.into(),
        parts,
        left,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::AccountInput;
    use crate::storage::Storage;
    use crate::transactions::{self, TxnInput};

    fn goal(name: &str, target: i64, account: Option<String>, deadline: Option<&str>) -> GoalInput {
        GoalInput {
            name: name.into(),
            target,
            currency_code: "RUB".into(),
            account_id: account,
            deadline: deadline.map(str::to_string),
            reserve: false,
        }
    }

    #[test]
    fn funding_uses_net_deposits_in_budget_month_and_remaining_target() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        crate::settings::set(c, "month_start_day", "25").unwrap();
        let input = goal("Цель", 4_000, None, None);
        let id = save_with_options(
            c,
            None,
            &input,
            None,
            Some(&FundingInput::Monthly { amount: 1_000 }),
        )
        .unwrap();
        deposit(c, &id, "2026-02-24", 1_800).unwrap();
        deposit(c, &id, "2026-02-25", 400).unwrap();
        deposit(c, &id, "2026-02-26", -100).unwrap();
        deposit(c, &id, "2026-02-28", 200).unwrap();
        let g = &list(c, "2026-02-26").unwrap()[0];
        assert_eq!(
            (g.saved, g.remaining, g.need_this_period),
            (2_100, 1_900, Some(700))
        );
        assert_eq!(
            list(c, "2026-03-25").unwrap()[0].need_this_period,
            Some(1_000)
        );
        deposit(c, &id, "2026-03-25", 1_600).unwrap();
        assert_eq!(list(c, "2026-03-25").unwrap()[0].need_this_period, Some(0));
        save_with_options(c, Some(&id), &input, None, Some(&FundingInput::Refill)).unwrap();
        let g = &list(c, "2026-03-25").unwrap()[0];
        assert_eq!(g.funding_mode.as_deref(), Some("refill"));
        assert_eq!(g.need_this_period, Some(100));
        assert_eq!(g.monthly_amount, None);
        save_with_options(
            c,
            Some(&id),
            &input,
            None,
            Some(&FundingInput::Monthly { amount: 3_000 }),
        )
        .unwrap();
        assert_eq!(
            list(c, "2026-03-25").unwrap()[0].need_this_period,
            Some(100)
        );
    }

    #[test]
    fn incompatible_funding_cannot_create_goal_or_survive_account_change() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        let account =
            accounts::create(c, &accounts::tests::input("Карта", "debit", "RUB", 100_000)).unwrap();
        let mut input = goal("Цель", 4_000, Some(account), None);
        assert!(save_with_options(c, None, &input, None, Some(&FundingInput::Refill)).is_err());
        assert!(list(c, "2026-03-25").unwrap().is_empty());
        input.reserve = true;
        let id = save_with_options(c, None, &input, None, Some(&FundingInput::Refill)).unwrap();
        assert_eq!(
            list(c, "2026-03-25").unwrap()[0].need_this_period,
            Some(4_000)
        );
        input.reserve = false;
        save_with_options(c, Some(&id), &input, None, None).unwrap();
        let g = &list(c, "2026-03-25").unwrap()[0];
        assert_eq!(
            (g.need_this_period, g.funding_mode.as_deref()),
            (None, None)
        );
    }

    #[test]
    fn reserve_withdrawals_never_borrow_future_deposits() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let today = time::today_local();
        let day = |n| (time::parse_date(&today).unwrap() + Duration::days(n)).to_string();
        let mut card = accounts::tests::input("Карта", "debit", "RUB", 100_000);
        card.opening_date = today.clone();
        let account = accounts::create(c, &card).unwrap();
        let mut input = goal("Резерв", 100_000, Some(account.clone()), None);
        input.reserve = true;
        let id = create(c, &input).unwrap();
        deposit(c, &id, &day(1), 80_000).unwrap();
        let unchanged = c.total_changes();
        assert!(deposit(c, &id, &today, -50_000).is_err());
        assert_eq!(c.total_changes(), unchanged);
        assert_eq!(list(c, &today).unwrap()[0].saved, 0);
        assert_eq!(reserved_on(c, &account).unwrap(), 0);
        assert_eq!(reserves_by_account(c).unwrap(), [(account.clone(), 0)]);
        assert_eq!(list(c, &day(1)).unwrap()[0].saved, 80_000);

        deposit(c, &id, &day(2), -60_000).unwrap();
        deposit(c, &id, &day(3), 60_000).unwrap();
        // На день снятия денег хватает, но следующий день оказался бы в минусе.
        assert!(deposit(c, &id, &day(1), -20_001).is_err());
        deposit(c, &id, &day(1), -20_000).unwrap();
        assert_eq!(list(c, &day(2)).unwrap()[0].saved, 0);
        assert_eq!(
            accounts::balance(c, &account, Some(&today)).unwrap(),
            100_000
        );
    }

    #[test]
    fn tomorrow_release_does_not_make_more_money_available_today() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let account =
            accounts::create(c, &accounts::tests::input("Карта", "debit", "RUB", 100_000)).unwrap();
        let mut input = goal("Резерв", 100_000, Some(account.clone()), None);
        input.reserve = true;
        let id = create(c, &input).unwrap();
        deposit(c, &id, "2026-11-01", 80_000).unwrap();
        deposit(c, &id, "2026-11-02", -50_000).unwrap();
        assert!(deposit(c, &id, "2026-11-01", 20_001).is_err());
        deposit(c, &id, "2026-11-01", 20_000).unwrap();
        assert_eq!(list(c, "2026-11-01").unwrap()[0].saved, 100_000);
        assert_eq!(list(c, "2026-11-02").unwrap()[0].saved, 50_000);
    }

    #[test]
    fn manual_withdrawal_preserves_daily_balances() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let id = create(c, &goal("Копилка", 10_000, None, None)).unwrap();
        deposit(c, &id, "2026-11-15", 10_000).unwrap();
        assert!(deposit(c, &id, "2026-11-14", -1).is_err());
        assert!(deposit(c, &id, "2026-11-15", -12_000).is_err());
        deposit(c, &id, "2026-11-20", -2_000).unwrap();
        deposit(c, &id, "2026-11-21", 2_000).unwrap();
        assert!(deposit(c, &id, "2026-11-16", -9_000).is_err());
        assert_eq!(deposits_sum(c, &id).unwrap(), 10_000);
        deposit(c, &id, "2026-11-16", -8_000).unwrap();
        assert_eq!(deposits_sum(c, &id).unwrap(), 2_000);
    }

    #[test]
    fn manual_goal_progress_and_forecast() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let id = create(c, &goal("Отпуск", 15_000_000, None, Some("2027-06-30"))).unwrap();
        // Цель создана сегодня: темп считается как минимум за месяц.
        deposit(c, &id, &time::today_local(), 3_000_000).unwrap();
        let g = &list(c, &time::today_local()).unwrap()[0];
        assert_eq!(g.saved, 3_000_000);
        assert_eq!(g.percent, 20);
        assert_eq!(g.remaining, 12_000_000);
        assert!(g.pace_per_month.unwrap() > 2_900_000);
        assert!(g.forecast_date.is_some());
        assert!(g.need_per_month.is_some());
        assert!(matches!(g.status.as_str(), "on_track" | "behind"));
        assert!(deposit(c, &id, "2026-10-20", 0).is_err());
        assert!(create(c, &goal(" ", 1, None, None)).is_err());
        assert!(create(c, &goal("x", 0, None, None)).is_err());

        // Темп в копейку при цели в миллиарды: прогноз «больше 100 лет», программа не падает.
        let big = create(c, &goal("Остров", i64::MAX / 2, None, None)).unwrap();
        deposit(c, &big, &time::today_local(), 1).unwrap();
        let g = list(c, &time::today_local()).unwrap();
        let g = g.iter().find(|g| g.id == big).unwrap();
        assert_eq!(
            (g.pace_per_month, g.forecast_date.as_deref(), g.forecast_far),
            (Some(1), None, true)
        );

        // Цель в 100 000 000 ₽ при темпе около рубля в месяц: тоже «больше 100 лет», со сроком — «не успеваете».
        let far = create(c, &goal("Дворец", 10_000_000_000, None, Some("2030-01-01"))).unwrap();
        deposit(c, &far, &time::today_local(), 100).unwrap();
        let g = list(c, &time::today_local()).unwrap();
        let g = g.iter().find(|g| g.id == far).unwrap();
        assert_eq!(
            (
                g.forecast_date.as_deref(),
                g.forecast_far,
                g.status.as_str()
            ),
            (None, true, "behind")
        );
    }

    #[test]
    fn account_goal_uses_balance_and_reaches() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let acc = accounts::create(
            c,
            &AccountInput {
                name: "Копилка".into(),
                kind: "savings".into(),
                currency_code: "RUB".into(),
                opening_balance: 0,
                opening_date: "2026-01-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap();
        c.execute(
            "INSERT INTO categories (id, name, kind, created_at, updated_at) VALUES ('inc', 'Заработная плата', 'income', '', '')",
            [],
        )
        .unwrap();
        let cat = "inc".to_string();
        for (date, amount) in [
            ("2026-08-15", 1_000_000),
            ("2026-09-15", 1_000_000),
            ("2026-10-15", 1_000_000),
        ] {
            transactions::create(
                c,
                &TxnInput {
                    kind: "income".into(),
                    date: date.into(),
                    account_id: acc.clone(),
                    amount,
                    category_id: Some(cat.clone()),
                    to_account_id: None,
                    to_amount: None,
                    payee: None,
                    note: None,
                },
            )
            .unwrap();
        }
        let id = create(
            c,
            &goal("Машина", 6_000_000, Some(acc.clone()), Some("2026-12-31")),
        )
        .unwrap();
        let g = &list(c, "2026-10-20").unwrap()[0];
        assert_eq!(g.saved, 3_000_000);
        assert_eq!(g.account_name.as_deref(), Some("Копилка"));
        // 3 пополнения по 10 000 ₽ за 90 дней ≈ 10 000 ₽ в месяц.
        assert_eq!(g.pace_per_month, Some(1_014_667));
        // Осталось 30 000 ₽ ≈ 3 месяца: к 31 декабря не успеть.
        assert_eq!(g.status, "behind");
        assert!(
            deposit(c, &id, "2026-10-20", 100).is_err(),
            "у цели со счётом пополняют счёт"
        );
        update(c, &id, &goal("Машина", 3_000_000, Some(acc), None)).unwrap();
        let g = &list(c, "2026-10-20").unwrap()[0];
        assert_eq!(
            (g.status.as_str(), g.percent, g.forecast_date.as_deref()),
            ("reached", 100, None)
        );
        delete(c, &id).unwrap();
        assert!(list(c, "2026-10-20").unwrap().is_empty());
    }

    #[test]
    fn priority_share_and_split() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let trip = create(c, &goal("Отпуск", 10_000_000, None, Some("2027-07-01"))).unwrap();
        let car = create(c, &goal("Машина", 50_000_000, None, None)).unwrap();
        let pad = create(c, &goal("Подушка", 3_000_000, None, None)).unwrap();
        deposit(c, &pad, "2026-11-01", 1_000_000).unwrap();

        set_priority(c, &[pad.clone(), car.clone()]).unwrap();
        let names: Vec<String> = list(c, "2026-11-12")
            .unwrap()
            .into_iter()
            .map(|g| g.name)
            .collect();
        assert_eq!(names, ["Подушка", "Машина", "Отпуск"]);

        // По очереди: «Подушке» не нужно больше 20 000, остальное — «Машине».
        let s = split(c, "2026-11-12", 5_000_000).unwrap();
        assert_eq!(s.mode, "priority");
        let got: Vec<(&str, i64)> = s
            .parts
            .iter()
            .map(|p| (p.name.as_str(), p.amount))
            .collect();
        assert_eq!(got, [("Подушка", 2_000_000), ("Машина", 3_000_000)]);
        assert_eq!(s.left, 0);

        // По долям: 50 % отпуску, 10 % подушке — остальное не трогаем.
        set_share(c, &trip, Some(5_000)).unwrap();
        set_share(c, &pad, Some(1_000)).unwrap();
        assert!(
            set_share(c, &car, Some(6_000)).is_err(),
            "вместе больше 100 %"
        );
        let s = split(c, "2026-11-12", 5_000_000).unwrap();
        assert_eq!(s.mode, "share");
        let got: Vec<(&str, i64)> = s
            .parts
            .iter()
            .map(|p| (p.name.as_str(), p.amount))
            .collect();
        assert_eq!(got, [("Подушка", 500_000), ("Отпуск", 2_500_000)]);
        assert_eq!(s.left, 2_000_000);
        assert!(split(c, "2026-11-12", -5).unwrap().parts.is_empty());

        // Новая цель с долей сверх 100 % не сохраняется совсем.
        let mut db = db;
        let before = list(db.conn(), "2026-11-12").unwrap().len();
        let bad = save_with_options(
            db.conn_mut(),
            None,
            &goal("Ремонт", 1_000_000, None, None),
            Some(Some(9_000)),
            None,
        );
        assert!(bad.is_err());
        assert_eq!(list(db.conn(), "2026-11-12").unwrap().len(), before);
    }
}
