//! Личный выбор участия операции в аналитике Kazna и банка.
use rusqlite::{params, Connection};

use crate::Result;

/// None снимает личное правило и возвращает исходное поведение обоих режимов.
pub fn set(
    conn: &mut Connection,
    id: &str,
    account_id: Option<&str>,
    included: Option<bool>,
) -> Result<()> {
    let tx = conn.transaction()?;
    let anchor = crate::bank_analytics::anchor_id(&tx, id)?;
    // У выписки может остаться исходный счёт, даже если операцию уже редактировали.
    let accounts: Vec<String> = tx
        .prepare(
            "SELECT account_id FROM (
                 SELECT account_id FROM transactions WHERE id=?1
                 UNION SELECT to_account_id FROM transactions WHERE id=?1 AND to_account_id IS NOT NULL
                 UNION SELECT account_id FROM bank_legs WHERE transaction_id=?1
             ) WHERE ?2 IS NULL OR account_id=?2",
        )?
        .query_map(params![anchor, account_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if accounts.is_empty() {
        return crate::error::invalid("у операции нет стороны на выбранном счёте");
    }
    for account in accounts {
        match included {
            Some(value) => tx.execute(
                "INSERT INTO operation_inclusion(transaction_id, account_id, included) VALUES (?1, ?2, ?3)
                 ON CONFLICT(transaction_id, account_id) DO UPDATE SET included=excluded.included
                 WHERE included<>excluded.included",
                params![anchor, account, value],
            )?,
            None => tx.execute(
                "DELETE FROM operation_inclusion WHERE transaction_id=?1 AND account_id=?2",
                params![anchor, account],
            )?,
        };
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn move_to(
    conn: &Connection,
    from: &str,
    to: &str,
    account: Option<&str>,
) -> Result<()> {
    if from != to {
        conn.execute(
            "INSERT INTO operation_inclusion(transaction_id,account_id,included)
             SELECT ?2,account_id,included FROM operation_inclusion
             WHERE transaction_id=?1 AND (?3 IS NULL OR account_id=?3)
             ON CONFLICT(transaction_id,account_id) DO NOTHING",
            params![from, to, account],
        )?;
        conn.execute(
            "DELETE FROM operation_inclusion WHERE transaction_id=?1 AND (?2 IS NULL OR account_id=?2)",
            params![from, account],
        )?;
    }
    Ok(())
}

pub(crate) fn restore_account_side(conn: &Connection, transfer: &str, side: &str) -> Result<()> {
    let account: String = conn.query_row(
        "SELECT account_id FROM transactions WHERE id=?1",
        [side],
        |r| r.get(0),
    )?;
    move_to(conn, transfer, side, Some(&account))
}

/// После переноса записи ручной выбор следует за её стороной, а историческая
/// сторона выписки при наличии остаётся на том счёте, который сообщил банк.
pub(crate) fn change_account(conn: &Connection, id: &str, from: &str, to: &str) -> Result<()> {
    if from == to {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO operation_inclusion(transaction_id,account_id,included)
         SELECT transaction_id,?3,included FROM operation_inclusion WHERE transaction_id=?1 AND account_id=?2
         ON CONFLICT(transaction_id,account_id) DO NOTHING",
        params![id,from,to],
    )?;
    conn.execute(
        "DELETE FROM operation_inclusion WHERE transaction_id=?1 AND account_id=?2
         AND NOT EXISTS (SELECT 1 FROM transactions t WHERE t.id=?1 AND (t.account_id=?2 OR t.to_account_id=?2))
         AND NOT EXISTS (SELECT 1 FROM bank_leg_versions b WHERE b.transaction_id=?1 AND b.account_id=?2)",
        params![id,from],
    )?;
    Ok(())
}
