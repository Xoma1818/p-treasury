//! Наблюдаем за списаниями даже после исчезновения серии из прогноза.
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

use crate::{error::invalid, time, Error, Result};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Watch {
    pub key: String,
    pub currency_code: String,
    pub payee: String,
    pub state: String,
    pub marked_on: String,
    pub charges: Vec<String>,
    pub charge_count: usize,
}

fn charges(
    conn: &Connection,
    key: &str,
    code: &str,
    start: &str,
    end: &str,
) -> Result<BTreeMap<String, Vec<String>>> {
    // Здесь важен факт списания, в том числе у исключённых из аналитики покупок.
    let mut stmt = conn.prepare(
        "SELECT t.id, trim(t.payee),coalesce(t.split_id,t.id) FROM transactions t JOIN accounts a ON a.id=t.account_id
         WHERE t.type='expense' AND t.status='cleared' AND t.unpaired_own_transfer=0 AND t.payee IS NOT NULL
           AND t.date BETWEEN ?1 AND ?2 AND a.currency_code=?3 ORDER BY t.date, t.id",
    )?;
    let mut rows = stmt.query(params![start, end, code])?;
    let mut ids: BTreeMap<String, Vec<String>> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(1)?.to_lowercase() == key {
            ids.entry(row.get(2)?).or_default().push(row.get(0)?);
        }
    }
    Ok(ids)
}

pub(super) fn load(conn: &Connection, today: &str) -> Result<Vec<Watch>> {
    let mut stmt = conn.prepare(
        "SELECT payee,currency_code,display_name,state,marked_on,seen_ids
         FROM subscription_status ORDER BY marked_on DESC, payee, currency_code",
    )?;
    let mut rows = stmt.query([])?;
    let mut watches = Vec::new();
    while let Some(r) = rows.next()? {
        let mut w = Watch {
            key: r.get(0)?,
            currency_code: r.get(1)?,
            payee: r.get(2)?,
            state: r.get(3)?,
            marked_on: r.get(4)?,
            charges: Vec::new(),
            charge_count: 0,
        };
        let seen: HashSet<String> = serde_json::from_str(&r.get::<_, String>(5)?)
            .map_err(|_| Error::Validation("Не удалось прочитать отметку подписки".into()))?;
        for (receipt, ids) in charges(conn, &w.key, &w.currency_code, &w.marked_on, today)? {
            if !seen.contains(&receipt) {
                w.charge_count += 1;
                w.charges.extend(ids);
            }
        }
        watches.push(w);
    }
    Ok(watches)
}

pub fn set_state(
    conn: &Connection,
    key: &str,
    code: &str,
    status: &str,
    today: &str,
) -> Result<()> {
    time::parse_date(today)?;
    let tx = conn.unchecked_transaction()?;
    if status == "active" {
        tx.execute(
            "DELETE FROM subscription_status WHERE payee=?1 AND currency_code=?2",
            params![key, code],
        )?;
    } else {
        if !matches!(status, "paused" | "cancelled") {
            return invalid("Выберите паузу или отмену подписки");
        }
        let report = super::list(&tx, today)?;
        let existing = report
            .tracked
            .iter()
            .find(|w| w.key == key && w.currency_code == code);
        let name = existing
            .map(|w| &w.payee)
            .or_else(|| {
                report
                    .items
                    .iter()
                    .find(|s| s.key == key && s.currency_code == code && !s.hidden)
                    .map(|s| &s.payee)
            })
            .ok_or(Error::NotFound("подписка"))?;
        let since = existing
            .filter(|w| w.state == status)
            .map_or(today, |w| &w.marked_on);
        let ids: Vec<_> = charges(&tx, key, code, since, today)?.into_keys().collect();
        tx.execute(
            "INSERT INTO subscription_status (payee,currency_code,display_name,state,marked_on,seen_ids)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(payee,currency_code) DO UPDATE SET state=excluded.state,
             marked_on=excluded.marked_on, seen_ids=excluded.seen_ids",
            params![key,code,name,status,since,serde_json::json!(ids).to_string()]
        )?;
    }
    tx.commit()?;
    Ok(())
}
