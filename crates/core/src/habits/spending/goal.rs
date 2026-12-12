//! Одна цель по числу чеков. Начинаем сегодня, оцениваем результат
//! только на следующий день после 28-го дня, чтобы не обрезать последний.

use super::{collect, money, share, PeriodData, Spending};
use crate::error::invalid;
use crate::{currencies, ids, time, Result};
use chrono::Duration;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::collections::BTreeSet;

const DAYS: i64 = 28;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitGoal {
    pub id: Option<String>,
    pub category_id: Option<String>,
    pub category_name: String,
    pub available: bool,
    pub base_currency: String,
    pub state: &'static str,
    pub from: String,
    pub to: String,
    pub through: Option<String>,
    pub prev_from: String,
    pub prev_to: String,
    pub days: i64,
    pub target: Option<i64>,
    pub previous: Spending,
    pub current: Spending,
    pub coverage: Vec<Coverage>,
    pub missing_rates: Vec<String>,
    /// Стоимость целевого числа покупок по прежнему среднему чеку.
    pub expected: Option<i64>,
    pub expected_saving: Option<i64>,
    /// Только по полным и сопоставимым периодам.
    pub met: Option<bool>,
    pub purchase_change: Option<i64>,
    pub expense_change: Option<i64>,
    pub average_effect: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub name: String,
    pub bank: bool,
    pub first: Option<String>,
    pub last: Option<String>,
    pub previous_covered: bool,
    pub current_covered: bool,
}

struct Plan {
    id: Option<String>,
    category: Option<String>,
    name: String,
    from: String,
    target: Option<i64>,
    stopped: Option<String>,
}

/// У CSV нет гарантии непрерывности. Проверяем крайние даты и наличие
/// движения в каждом окне отдельно по каждому затронутому счёту.
/// Ручные записи не должны продлевать период загруженной выписки.
/// Приоритет даты для каждой стороны операции — банк, связь с выпиской,
/// затем дата из журнала (обычный CSV или импорт без данных аналитики).
fn coverage(
    conn: &Connection,
    accounts: &BTreeSet<String>,
    since: &str,
    prev_to: &str,
    from: &str,
    through: &str,
    today: &str,
) -> Result<Vec<Coverage>> {
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "WITH wanted AS (SELECT value AS id FROM json_each(?5)),
        activity AS (
            SELECT account_id, bank_date AS dt, 1 AS bank FROM bank_legs
            WHERE bank_date <= ?1 AND account_id IN (SELECT id FROM wanted)
            UNION ALL
            SELECT l.account_id, l.bank_date, 1 FROM import_links l
            WHERE l.bank_date <= ?1 AND l.account_id IN (SELECT id FROM wanted)
            AND NOT EXISTS (SELECT 1 FROM bank_leg_versions b
                WHERE b.transaction_id=l.transaction_id AND b.account_id=l.account_id)
            UNION ALL
            SELECT t.account_id, t.date, t.import_id IS NOT NULL FROM transactions t
            WHERE t.status='cleared' AND t.type IN ('income','expense') AND t.date <= ?1
            AND t.account_id IN (SELECT id FROM wanted)
            AND NOT EXISTS (SELECT 1 FROM bank_leg_versions b
                WHERE b.transaction_id=t.id AND b.account_id=t.account_id)
            AND NOT EXISTS (SELECT 1 FROM import_links l
                WHERE l.transaction_id=t.id AND l.account_id=t.account_id)
        ), sources AS (
            SELECT account_id, max(bank) AS bank FROM activity GROUP BY account_id
        )
        SELECT a.name, h.bank, min(h.dt), max(h.dt),
               count(CASE WHEN h.dt >= ?2 AND h.dt < ?3 THEN 1 END),
               count(CASE WHEN h.dt BETWEEN ?3 AND ?4 THEN 1 END)
        FROM accounts a LEFT JOIN sources s ON s.account_id = a.id
        LEFT JOIN activity h ON h.account_id = a.id AND h.bank = s.bank
        WHERE a.id IN (SELECT id FROM wanted)
        GROUP BY a.id, h.bank ORDER BY a.name, a.id",
    )?;
    let mut rows = statement.query(params![
        today,
        since,
        from,
        through,
        serde_json::json!(accounts).to_string()
    ])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let first = row.get::<_, Option<String>>(2)?;
        let last = row.get::<_, Option<String>>(3)?;
        out.push(Coverage {
            name: row.get(0)?,
            bank: row.get::<_, Option<bool>>(1)?.unwrap_or(false),
            previous_covered: first.as_deref().is_some_and(|d| d <= since)
                && last.as_deref().is_some_and(|d| d >= prev_to)
                && row.get::<_, i64>(4)? > 0,
            current_covered: last.as_deref().is_some_and(|d| d >= through)
                && row.get::<_, i64>(5)? > 0,
            first,
            last,
        });
    }
    Ok(out)
}

/// Без category_id выдаём только сохранённую цель. Если цели нет, выбор
/// категории возвращает предварительный расчёт без записи в базу.
pub fn view(
    conn: &Connection,
    category_id: Option<&str>,
    today: &str,
) -> Result<Option<HabitGoal>> {
    let stored = conn
        .query_row(
            "SELECT id, category_id, category_name, start_date, target, stopped_on FROM habit_goal",
            [],
            |r| {
                Ok(Plan {
                    id: r.get(0)?,
                    category: r.get(1)?,
                    name: r.get(2)?,
                    from: r.get(3)?,
                    target: r.get(4)?,
                    stopped: r.get(5)?,
                })
            },
        )
        .optional()?;
    let plan = match (stored, category_id) {
        (Some(p), _) => p,
        (None, Some(category)) => Plan {
            id: None,
            category: Some(category.to_owned()),
            name: String::new(),
            from: today.to_owned(),
            target: None,
            stopped: None,
        },
        (None, None) => return Ok(None),
    };
    let name: Option<String> = conn
        .query_row(
            "SELECT name FROM categories WHERE id=?1 AND kind='expense'
             AND parent_id IS NULL AND archived_at IS NULL",
            [&plan.category],
            |r| r.get(0),
        )
        .optional()?;
    let available = name.is_some();
    if !available && plan.id.is_none() {
        return invalid("Выберите действующую основную категорию расходов.");
    }
    let start = time::parse_date(&plan.from)?;
    let now = time::parse_date(today)?;
    let prev_from = (start - Duration::days(DAYS)).to_string();
    let prev_to = (start - Duration::days(1)).to_string();
    let end = start + Duration::days(DAYS - 1);
    let to = end.to_string();
    time::check_date(&prev_from)?;
    time::check_date(&to)?;
    let state = if plan.id.is_none() {
        "preview"
    } else if plan.stopped.is_some() {
        "stopped"
    } else if now > end {
        "finished"
    } else {
        "active"
    };
    let last = plan.stopped.as_deref().unwrap_or(&to).min(today);
    let through = (plan.id.is_some() && now >= start).then(|| last.to_owned());
    let days = match &through {
        Some(day) => (time::parse_date(day)? - start).num_days() + 1,
        None => 0,
    };
    let base = currencies::base_currency(conn)?;
    let mut missing = BTreeSet::new();
    let mut before = PeriodData::default();
    let mut after = PeriodData::default();
    if available && now >= start {
        let cat = plan.category.as_deref();
        before = collect(conn, &prev_from, &prev_to, &base, &mut missing, cat)?;
        if let Some(day) = &through {
            after = collect(conn, &plan.from, day, &base, &mut missing, cat)?;
        }
    }
    let accounts = &before.goal_accounts | &after.goal_accounts;
    let coverage = coverage(
        conn, &accounts, &prev_from, &prev_to, &plan.from, last, today,
    )?;
    let previous = before
        .categories
        .into_values()
        .next()
        .unwrap_or_default()
        .spending;
    let current = after
        .categories
        .into_values()
        .next()
        .unwrap_or_default()
        .spending;
    let usable = available && missing.is_empty() && previous.count > 0;
    let expected = match plan.target {
        Some(target) if usable => Some(share(previous.purchases, target, previous.count)?),
        _ => None,
    };
    let complete = state == "finished"
        && usable
        && !coverage.is_empty()
        && coverage
            .iter()
            .all(|c| c.previous_covered && c.current_covered);
    let comparable = |value: i64| complete.then(|| money(i128::from(value))).transpose();
    let average_effect = if complete {
        Some(money(i128::from(
            current.purchases - share(previous.purchases, current.count, previous.count)?,
        ))?)
    } else {
        None
    };
    Ok(Some(HabitGoal {
        id: plan.id,
        category_id: plan.category,
        category_name: name.unwrap_or(plan.name),
        available,
        base_currency: base,
        state,
        from: plan.from,
        to,
        through,
        prev_from,
        prev_to,
        days,
        target: plan.target,
        coverage,
        missing_rates: missing.into_iter().collect(),
        expected,
        expected_saving: expected.map(|v| previous.purchases - v),
        met: plan.target.filter(|_| complete).map(|t| current.count <= t),
        purchase_change: comparable(current.purchases - previous.purchases)?,
        expense_change: comparable(current.total - previous.total)?,
        average_effect,
        previous,
        current,
    }))
}

pub fn start(
    conn: &mut Connection,
    category_id: &str,
    start: &str,
    target: i64,
    today: &str,
) -> Result<()> {
    if start != today {
        return invalid("День изменился. Откройте расчёт цели заново.");
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(preview) = view(&tx, Some(category_id), today)? else {
        return invalid("Выберите категорию для цели.");
    };
    if preview.id.is_some() {
        return invalid("В бюджете уже есть цель. Сначала уберите её.");
    }
    if !preview.missing_rates.is_empty() {
        return invalid("Для расчёта среднего чека нужны курсы валют.");
    }
    if !(0..preview.previous.count).contains(&target) {
        return invalid("Цель должна быть меньше числа покупок за предыдущие четыре недели.");
    }
    tx.execute(
        "INSERT INTO habit_goal(id, category_id, category_name, start_date, target)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            ids::new_id(),
            category_id,
            preview.category_name,
            start,
            target
        ],
    )?;
    tx.commit()?;
    Ok(())
}

/// Досрочное завершение оставляет доступными итоги за прошедшие дни.
/// Отказ очищает только цель. Оба действия поддерживают отмену через журнал.
pub fn finish(conn: &mut Connection, id: &str, cancel: bool, today: &str) -> Result<()> {
    time::check_date(today)?;
    let changed = if cancel {
        conn.execute("DELETE FROM habit_goal WHERE id=?1", [id])?
    } else {
        conn.execute(
            "UPDATE habit_goal SET stopped_on=?2 WHERE id=?1 AND stopped_on IS NULL
             AND ?2 BETWEEN start_date AND date(start_date, '+27 days')",
            params![id, today],
        )?
    };
    if changed == 0 {
        return invalid("Цель изменилась. Обновите отчёт.");
    }
    Ok(())
}
