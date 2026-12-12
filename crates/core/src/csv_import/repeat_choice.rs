//! Решение относится только к одной строке неизменённого файла и одной покупке.
use super::{BankImportDecision as Decision, BankImportDecisions, Parsed};
use crate::{error::invalid, transactions, Error, Result};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(super) fn identify(conn: &Connection, parsed: &mut [Parsed], bytes: &[u8]) -> Result<()> {
    let mut uses = HashMap::new();
    for conflict in parsed.iter().filter_map(|p| p.row.time_conflict.as_ref()) {
        for id in &conflict.sources {
            *uses.entry(id.clone()).or_insert(0) += 1;
        }
    }
    if uses.is_empty() {
        return Ok(());
    }
    let file = Sha256::digest(bytes);
    for p in parsed {
        let Some(c) = &mut p.row.time_conflict else {
            continue;
        };
        let [source] = &c.sources[..] else { continue };
        if uses[source] != 1 {
            continue;
        }
        let mut stmt = conn.prepare_cached(
            "SELECT id, updated_at FROM transactions WHERE id=?1 OR split_id=?1 ORDER BY id",
        )?;
        let mut rows = stmt.query([source])?;
        let mut originals = Vec::new();
        while let Some(row) = rows.next()? {
            originals.push((
                transactions::get(conn, &row.get::<_, String>(0)?)?,
                row.get::<_, String>(1)?,
            ));
        }
        if originals.is_empty() {
            continue;
        }
        let content = serde_json::to_vec(&(
            p.row.line,
            source,
            &c.existing_stamp,
            originals,
            &p.row.account,
        ))
        .map_err(|_| Error::Validation("Не удалось сверить повтор".into()))?;
        let fingerprint = format!(
            "{:x}",
            Sha256::new()
                .chain_update(file)
                .chain_update(content)
                .finalize()
        );
        c.remembered = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM statement_skip WHERE fingerprint=?1)",
            [&fingerprint],
            |r| r.get(0),
        )?;
        c.can_remember = true;
        c.fingerprint = Some(fingerprint);
    }
    Ok(())
}

/// Вызывается внутри той же транзакции, что и запись выписки, после проверки плана.
pub(super) fn resolve(
    conn: &Connection,
    parsed: &[Parsed],
    choices: &BankImportDecisions,
) -> Result<BankImportDecisions> {
    let mut out = choices.clone();
    for p in parsed {
        let Some(conflict) = &p.row.time_conflict else {
            continue;
        };
        let Some(key) = &conflict.fingerprint else {
            continue;
        };
        let line = p.row.line;
        match choices.get(&line) {
            Some(Decision::RememberSkip) => {
                if !conflict.remembered {
                    conn.execute("INSERT INTO statement_skip(fingerprint) VALUES (?1)", [key])?;
                }
                out.insert(line, Decision::Skip);
            }
            Some(Decision::Add | Decision::Skip) if conflict.remembered => {
                conn.execute("DELETE FROM statement_skip WHERE fingerprint=?1", [key])?;
            }
            None if conflict.remembered => {
                out.insert(line, Decision::Skip);
            }
            _ => {}
        }
    }
    if out.values().any(|d| matches!(d, Decision::RememberSkip)) {
        return invalid("Запомнить выбор можно только для единственной совпавшей покупки");
    }
    Ok(out)
}
