use super::Coverage;
use crate::Result;
use rusqlite::{params, Connection};
use std::collections::BTreeSet;

pub(super) struct Activity {
    id: String,
    name: String,
    bank: bool,
    first: Option<String>,
    last: Option<String>,
    previous_activity: Option<String>,
    current_activity: Option<String>,
}

/// У CSV нет гарантии непрерывности. Проверяем крайние даты и наличие
/// движения в каждом окне отдельно по каждому затронутому счёту.
/// Ручные записи не должны продлевать период загруженной выписки.
/// Приоритет даты для каждой стороны операции — банк, связь с выпиской,
/// затем дата из журнала (обычный CSV или импорт без данных аналитики).
pub(super) fn activity(
    conn: &Connection,
    accounts: &BTreeSet<String>,
    since: &str,
    from: &str,
    days: &[String],
    today: &str,
) -> Result<Vec<Activity>> {
    load(conn, accounts, since, from, Some(days), today)
}

/// В отчёте сравниваем два сплошных периода. В целях список дней дополнительно
/// исключает паузы. Учитываем только данные банка, если они есть на счёте.
pub(in super::super) fn statement_gaps(
    conn: &Connection,
    accounts: &BTreeSet<String>,
    since: &str,
    prev_to: &str,
    from: &str,
    through: &str,
    today: &str,
) -> Result<usize> {
    let rows = load(conn, accounts, since, from, None, today)?;
    Ok(for_window(&rows, accounts, since, prev_to, through)
        .iter()
        .filter(|c| c.bank && (!c.previous_covered || !c.current_covered))
        .count())
}

fn load(
    conn: &Connection,
    accounts: &BTreeSet<String>,
    since: &str,
    from: &str,
    days: Option<&[String]>,
    today: &str,
) -> Result<Vec<Activity>> {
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
        SELECT w.id, coalesce(a.name, 'Счёт недоступен'), h.bank, min(h.dt), max(h.dt),
               min(CASE WHEN h.dt >= ?2 AND h.dt < ?3 THEN h.dt END),
               min(CASE WHEN (?4 IS NULL AND h.dt >= ?3)
                          OR h.dt IN (SELECT value FROM json_each(?4)) THEN h.dt END)
        FROM wanted w LEFT JOIN accounts a ON a.id=w.id
        LEFT JOIN sources s ON s.account_id = a.id
        LEFT JOIN activity h ON h.account_id = a.id AND h.bank = s.bank
        GROUP BY w.id, h.bank ORDER BY a.name, w.id",
    )?;
    let rows = statement.query_map(
        params![
            today,
            since,
            from,
            days.map(|dates| serde_json::json!(dates).to_string()),
            serde_json::json!(accounts).to_string()
        ],
        |r| {
            Ok(Activity {
                id: r.get(0)?,
                name: r.get(1)?,
                bank: r.get::<_, Option<bool>>(2)?.unwrap_or(false),
                first: r.get(3)?,
                last: r.get(4)?,
                previous_activity: r.get(5)?,
                current_activity: r.get(6)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Для каждого среза используем только затронутые им счета. Одной
/// поздней операцией нельзя подтвердить активность в первой неделе.
pub(super) fn for_window(
    activity: &[Activity],
    accounts: &BTreeSet<String>,
    since: &str,
    prev_to: &str,
    through: &str,
) -> Vec<Coverage> {
    activity
        .iter()
        .filter(|a| accounts.contains(&a.id))
        .map(|a| Coverage {
            account_id: a.id.clone(),
            name: a.name.clone(),
            bank: a.bank,
            previous_covered: a.first.as_deref().is_some_and(|d| d <= since)
                && a.last.as_deref().is_some_and(|d| d >= prev_to)
                && a.previous_activity.as_deref().is_some_and(|d| d <= prev_to),
            current_covered: a.last.as_deref().is_some_and(|d| d >= through)
                && a.current_activity.as_deref().is_some_and(|d| d <= through),
            first: a.first.clone(),
            last: a.last.clone(),
        })
        .collect()
}

pub(super) fn covered(rows: &[Coverage]) -> bool {
    !rows.is_empty() && rows.iter().all(|c| c.previous_covered && c.current_covered)
}
