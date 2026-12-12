use super::{progress::calculate, HabitGoal, HistoryEntry, Pause, Plan, Scope, DAYS, STALE};
use crate::error::invalid;
use crate::{ids, time, Error, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

fn stored(conn: &Connection) -> Result<Option<Plan>> {
    let Some(mut plan) = conn
        .query_row(
            "SELECT coalesce(cycle_id,id), category_id, category_name, start_date, target,
            stopped_on, scope_kind, tag_id FROM habit_goal",
            [],
            |r| {
                let name: String = r.get(2)?;
                let scope = match r.get::<_, String>(6)?.as_str() {
                    "payee" => Scope::Payee(name.clone()),
                    "tag" => Scope::Tag(r.get::<_, Option<String>>(7)?.unwrap_or_default()),
                    _ => Scope::Category(r.get::<_, Option<String>>(1)?.unwrap_or_default()),
                };
                Ok(Plan {
                    id: r.get(0)?,
                    scope,
                    name,
                    from: r.get(3)?,
                    target: r.get(4)?,
                    stopped: r.get(5)?,
                    pauses: vec![],
                    repeat_accounts: vec![],
                })
            },
        )
        .optional()?
    else {
        return Ok(None);
    };
    let mut stmt = conn
        .prepare("SELECT paused_on, resumed_on, reason FROM habit_goal_pause ORDER BY paused_on")?;
    let rows = stmt.query_map([], |r| {
        Ok(Pause {
            paused_on: r.get(0)?,
            resumed_on: r.get(1)?,
            reason: r.get(2)?,
        })
    })?;
    plan.pauses = rows.collect::<rusqlite::Result<_>>()?;
    plan.repeat_accounts = conn
        .prepare("SELECT value FROM habit_goal, json_each(habit_goal.repeat_accounts)")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(plan))
}

fn matching(conn: &Connection, id: &str) -> Result<Plan> {
    stored(conn)?
        .filter(|p| p.id.as_deref() == Some(id))
        .ok_or_else(|| Error::Validation(STALE.into()))
}

/// Поддержка прежнего запроса с категорией. Сохранённая цель имеет приоритет.
pub fn view(
    conn: &Connection,
    category_id: Option<&str>,
    today: &str,
) -> Result<Option<HabitGoal>> {
    let plan =
        stored(conn)?.or_else(|| category_id.map(|c| Plan::new(&Scope::Category(c.into()), today)));
    plan.map(|p| calculate(conn, p, today)).transpose()
}

fn read_snapshot(json: &str) -> Result<HistoryEntry> {
    serde_json::from_str(json)
        .map_err(|_| Error::Validation("Не удалось прочитать результат цели.".into()))
}

#[derive(Default)]
struct Replacement {
    current: Option<HabitGoal>,
    target: Option<i64>,
    accounts: Vec<String>,
}

impl Replacement {
    fn from_goal<S>(goal: &HabitGoal<S>, scope: &Scope) -> Self {
        let target = goal.achieved_target(scope);
        let accounts = goal
            .coverage
            .iter()
            .filter(|c| target.is_some() && !c.account_id.is_empty())
            .map(|c| c.account_id.clone())
            .collect();
        Self {
            current: None,
            target,
            accounts,
        }
    }
}

fn replacement(
    conn: &Connection,
    scope: &Scope,
    replace_id: Option<&str>,
    today: &str,
) -> Result<Replacement> {
    if let Some(plan) = stored(conn)? {
        plan.can_archive(replace_id, today)?;
        let current = calculate(conn, plan, today)?;
        let mut result = Replacement::from_goal(&current, scope);
        result.current = Some(current);
        return Ok(result);
    }
    if let Some(id) = replace_id {
        let snapshot: String = conn
            .query_row(
                "SELECT snapshot FROM habit_goal_history WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::Validation(STALE.into()))?;
        let entry = read_snapshot(&snapshot)?;
        if entry.id.as_deref() != Some(id) {
            return invalid(STALE);
        }
        return Ok(Replacement::from_goal(&entry, scope));
    }
    Ok(Replacement::default())
}

pub fn preview(
    conn: &Connection,
    scope: &Scope,
    replace_id: Option<&str>,
    today: &str,
) -> Result<HabitGoal> {
    let source = replacement(conn, scope, replace_id, today)?;
    let mut plan = Plan::new(scope, today);
    plan.repeat_accounts = source.accounts;
    let mut goal = calculate(conn, plan, today)?;
    goal.repeat_target = source
        .target
        .filter(|_| goal.previous.count > 0 || !goal.coverage.is_empty());
    Ok(goal)
}

pub fn start(
    conn: &mut Connection,
    category_id: &str,
    start: &str,
    target: i64,
    today: &str,
) -> Result<()> {
    create(
        conn,
        &Scope::Category(category_id.into()),
        start,
        target,
        None,
        today,
    )
}

fn archive(conn: &Connection, mut goal: HabitGoal, today: &str) -> Result<()> {
    goal.previous_payment_ids = None;
    goal.current_payment_ids = None;
    let snapshot = serde_json::to_string(&goal)
        .map_err(|_| Error::Validation("Не удалось сохранить результат цели.".into()))?;
    conn.execute(
        "INSERT INTO habit_goal_history(id, archived_on, snapshot) VALUES (?1, ?2, ?3)",
        params![goal.id, today, snapshot],
    )?;
    Ok(())
}

pub fn history(conn: &Connection) -> Result<Vec<HistoryEntry>> {
    let mut stmt = conn
        .prepare("SELECT snapshot FROM habit_goal_history ORDER BY archived_on DESC, rowid DESC")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    rows.map(|row| read_snapshot(&row?)).collect()
}

pub fn create(
    conn: &mut Connection,
    scope: &Scope,
    start: &str,
    target: i64,
    replace_id: Option<&str>,
    today: &str,
) -> Result<()> {
    if start != today {
        return invalid("День изменился. Откройте расчёт цели заново.");
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let source = replacement(&tx, scope, replace_id, today)?;
    let preview = calculate(&tx, Plan::new(scope, today), today)?;
    if !preview.missing_rates.is_empty() {
        return invalid("Для расчёта среднего чека нужны курсы валют.");
    }
    if !(0..preview.previous.count).contains(&target) && source.target != Some(target) {
        return invalid("Цель должна быть меньше числа покупок за предыдущие четыре недели.");
    }
    if preview.previous.count == 0 && source.accounts.is_empty() {
        return invalid("Для повтора без покупок нужны сведения о счетах прежней цели.");
    }
    let repeat_accounts =
        (preview.previous.count == 0).then(|| serde_json::json!(source.accounts).to_string());
    let (kind, tag) = match scope {
        Scope::Category(_) => ("category", None),
        Scope::Payee(_) => ("payee", None),
        Scope::Tag(id) => ("tag", Some(id)),
    };
    if let Some(goal) = source.current {
        archive(&tx, goal, today)?;
        tx.execute("DELETE FROM habit_goal_pause", [])?;
    }
    tx.execute(
        "INSERT INTO habit_goal(id, category_id, category_name, start_date, target, scope_kind, tag_id, repeat_accounts)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(slot) DO UPDATE SET cycle_id = excluded.id, category_id = excluded.category_id,
             category_name = excluded.category_name, start_date = excluded.start_date,
             target = excluded.target, scope_kind = excluded.scope_kind, tag_id = excluded.tag_id,
             stopped_on = NULL, repeat_accounts = excluded.repeat_accounts",
        params![ids::new_id(), preview.category_id, preview.category_name, start, target, kind, tag, repeat_accounts],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn pause(
    conn: &mut Connection,
    id: &str,
    paused: bool,
    reason: Option<&str>,
    today: &str,
) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = matching(&tx, id)?;
    let dates = plan.dates(today)?;
    let state = plan.state(today, &dates[DAYS as usize - 1]);
    let reason = reason.map(str::trim).filter(|s| !s.is_empty());
    if reason.is_some_and(|s| s.chars().count() > 200) {
        return invalid("Укажите причину длиной до 200 символов.");
    }
    if today < plan.from.as_str()
        || plan
            .pauses
            .last()
            .is_some_and(|p| today < p.resumed_on.as_deref().unwrap_or(&p.paused_on))
    {
        return invalid("Проверьте дату компьютера перед изменением паузы.");
    }
    match (paused, state) {
        (true, "active") => {
            tx.execute(
                "INSERT INTO habit_goal_pause(goal_id, paused_on, reason)
                 SELECT id, ?1, ?2 FROM habit_goal",
                params![today, reason],
            )?;
        }
        (false, "paused") => {
            // Отмена паузы в тот же день не меняет ни срок, ни покупки.
            let removed = tx.execute(
                "DELETE FROM habit_goal_pause WHERE resumed_on IS NULL AND paused_on=?1",
                [today],
            )?;
            if removed == 0 {
                tx.execute(
                    "UPDATE habit_goal_pause SET resumed_on=?1 WHERE resumed_on IS NULL",
                    [today],
                )?;
            }
        }
        _ => return invalid(STALE),
    }
    tx.commit()?;
    Ok(())
}

/// До явного переноса в историю можно дополнить выписку. Повтор и перенос
/// фиксируют результат в той же транзакции, что и смена текущей цели.
pub fn finish(conn: &mut Connection, id: &str, cancel: bool, today: &str) -> Result<()> {
    time::check_date(today)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = matching(&tx, id)?;
    let dates = plan.dates(today)?;
    let state = plan.state(today, &dates[DAYS as usize - 1]);
    if cancel {
        if matches!(state, "finished" | "stopped") {
            archive(&tx, calculate(&tx, plan, today)?, today)?;
        }
        tx.execute(
            "DELETE FROM habit_goal WHERE coalesce(cycle_id,id)=?1",
            [id],
        )?;
    } else if state == "active" && today >= plan.from.as_str() {
        tx.execute(
            "UPDATE habit_goal SET stopped_on=?1 WHERE coalesce(cycle_id,id)=?2",
            params![today, id],
        )?;
    } else {
        return invalid(STALE);
    }
    tx.commit()?;
    Ok(())
}
