//! Подтверждение правок до записи. Сверка защищает обе стороны перевода.
use crate::{error::invalid, Result};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

#[derive(Default)]
pub struct Destination<'a> {
    pub date: Option<&'a str>,
    pub account: Option<&'a str>,
    pub to: Option<&'a str>,
}

/// Служебные команды редактируют записи через идентификатор группы.
pub enum Selection<'a> {
    Rows(&'a [String]),
    Match(&'a str),
    Debt(&'a str),
    Category(&'a str),
    Tag(&'a str),
    Event(&'a str),
    Issue(&'a str),
    Payment(&'a str),
}

impl Selection<'_> {
    fn ids(&self, conn: &Connection) -> Result<Vec<String>> {
        let (sql, key) = match *self {
            Self::Issue(id) => {
                return Ok(crate::debts::issue_transaction(conn, id)?
                    .into_iter()
                    .collect())
            }
            Self::Category(id) => ("SELECT id FROM transactions WHERE category_id = ?1 OR category_id IN (SELECT id FROM categories WHERE parent_id=?1)",id),
            Self::Tag(id) => ("SELECT transaction_id FROM transaction_tags WHERE tag_id=?1",id),
            Self::Event(id) => ("SELECT id FROM transactions WHERE event_id=?1",id),
            Self::Rows(ids) => return Ok(ids.to_vec()),
            Self::Match(id) => (
                "SELECT new_id FROM import_suggestions WHERE id=?1
                UNION SELECT old_id FROM import_suggestions WHERE id=?1",
                id,
            ),
            Self::Debt(id) => ("SELECT id FROM transactions WHERE debt_id=?1", id),
            Self::Payment(id) => (
                "SELECT principal_transaction_id FROM debt_payments WHERE id=?1
                UNION SELECT interest_transaction_id FROM debt_payments WHERE id=?1",
                id,
            ),
        };
        let mut stmt = conn.prepare_cached(sql)?;
        let rows = stmt.query_map([key], |r| r.get::<_, Option<String>>(0))?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect())
    }
}

/// Повторный вызов после диалога проходит через тот же расчёт под блокировкой базы.
/// Ключ привязан к действию, списку операций, направлению и контрольным отметкам.
pub fn confirm(
    conn: &Connection,
    action: &str,
    selection: Selection<'_>,
    target: Destination<'_>,
    approval: Option<&str>,
) -> Result<()> {
    if !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM account_reconciliations)",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    // При объединении двух строк перевод наследует дату расхода.
    // Получатель мог быть сверён за день до исходного поступления.
    let transfer_date: Option<String> = if let Selection::Match(id) = &selection {
        conn.query_row("SELECT t.date FROM import_suggestions s JOIN transactions t
            ON t.id IN (s.new_id,s.old_id) WHERE s.kind='transfer' AND s.id=?1 AND t.type='expense'",
            [id],|r|r.get(0)).optional()?
    } else {
        None
    };
    let date = transfer_date.as_deref().or(target.date);
    let ids = serde_json::json!(selection.ids(conn)?).to_string();
    let mut stmt = conn.prepare_cached(
        "WITH selected AS (SELECT value AS id FROM json_each(?1)),
         cuts AS (SELECT account_id,max(statement_date) AS cutoff FROM account_reconciliations GROUP BY account_id)
         SELECT t.id, t.updated_at, t.date, t.amount, t.to_amount, r.account_id, r.statement_date, r.revision,
                t.note, t.payee, t.category_id, t.type, t.account_id, t.to_account_id
         FROM transactions t JOIN cuts s ON
           (s.account_id IN (t.account_id, t.to_account_id) AND t.date <= s.cutoff)
           OR (s.account_id IN (coalesce(?3,t.account_id),CASE WHEN ?3 IS NULL THEN t.to_account_id ELSE ?4 END)
               AND coalesce(?2,t.date) <= s.cutoff)
         JOIN account_reconciliations r ON r.account_id=s.account_id AND r.statement_date=s.cutoff
         WHERE t.status='cleared' AND (t.id IN (SELECT id FROM selected) OR t.split_id IN (SELECT id FROM selected))
         ORDER BY t.id,r.account_id"
    )?;
    let mut rows = stmt.query(params![ids, date, target.account, target.to])?;
    let mut digest = Sha256::new();
    digest.update(serde_json::json!([action, ids, date, target.account, target.to]).to_string());
    let mut count = 0;
    let mut previous = String::new();
    let mut through = String::new();
    while let Some(row) = rows.next()? {
        let id = row.get::<_, String>(0)?;
        if previous != id {
            count += 1;
            previous = id;
        }
        through = through.max(row.get(6)?);
        for i in 0..row.as_ref().column_count() {
            super::write_text(&mut digest, &format!("{:?}", row.get_ref(i)?));
        }
    }
    verify(digest, count, &through, approval)
}

fn verify(digest: Sha256, count: usize, through: &str, approval: Option<&str>) -> Result<()> {
    if count > 0 {
        let key = format!("{:x}", digest.finalize());
        if approval != Some(&key) {
            return invalid(format!("KAZNA_RECONCILED|{key}|{count}|{through}"));
        }
    }
    Ok(())
}

pub fn opening_change(
    conn: &Connection,
    id: &str,
    input: &crate::accounts::AccountInput,
    approval: Option<&str>,
) -> Result<()> {
    let old = super::opening(conn, id)?;
    if old.date == input.opening_date
        && old.balance == input.opening_balance
        && old.currency == input.currency_code
    {
        return Ok(());
    }
    let date: Option<String> = conn.query_row(
        "SELECT max(statement_date) FROM account_reconciliations WHERE account_id=?1",
        [id],
        |r| r.get(0),
    )?;
    if let Some(date) = date {
        let rev = super::revision(conn, id, &date, &old)?;
        let digest = Sha256::new().chain_update(
            serde_json::json!([
                "opening",
                rev,
                input.opening_balance,
                input.opening_date,
                input.currency_code
            ])
            .to_string(),
        );
        verify(digest, 1, &date, approval)?;
    }
    Ok(())
}

// Проверяем уже существовавшие движения в том же снимке SQLite до COMMIT.
// Включает автоматическое объединение сторон перевода и привязку позднего возврата.
#[derive(Default)]
pub(crate) struct ImportGuard(std::collections::BTreeMap<String, (String, String)>);

impl ImportGuard {
    pub(crate) fn read(conn: &Connection) -> Result<Self> {
        let mut old = Self::default();
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM account_reconciliations)",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(old);
        }
        // Два соединения по ключу вместо полного перебора всех отметок для каждой операции.
        // Сравниваем целые суммы и поля строк, хэшируем только затронутые записи.
        let mut stmt = conn.prepare_cached(
            "WITH marks AS (SELECT account_id,max(statement_date) AS cutoff FROM account_reconciliations GROUP BY account_id)
             SELECT t.id, max(coalesce(a.cutoff,''),coalesce(b.cutoff,'')),
                    json_array(t.date,t.type,t.account_id,t.amount,t.to_account_id,t.to_amount,
                        t.refund,t.refund_of,t.category_id,t.spending_excluded,t.unpaired_own_transfer,t.count_date)
             FROM transactions t
             LEFT JOIN marks a ON t.account_id=a.account_id AND t.date<=a.cutoff
             LEFT JOIN marks b ON t.to_account_id=b.account_id AND t.date<=b.cutoff
             WHERE t.status='cleared'"
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            old.0.insert(row.get(0)?, (row.get(1)?, row.get(2)?));
        }
        Ok(old)
    }

    pub(crate) fn check(
        self,
        conn: &Connection,
        plan: Option<&str>,
        approval: Option<&str>,
    ) -> Result<()> {
        self.verify_changes(conn, plan, approval, false)
    }

    pub(crate) fn check_undo(
        self,
        conn: &Connection,
        id: &str,
        approval: Option<&str>,
    ) -> Result<()> {
        self.verify_changes(conn, Some(id), approval, true)
    }

    fn verify_changes(
        self,
        conn: &Connection,
        plan: Option<&str>,
        approval: Option<&str>,
        undo: bool,
    ) -> Result<()> {
        if self.0.is_empty() && !undo {
            return Ok(());
        }
        let now = Self::read(conn)?;
        let mut digest = Sha256::new()
            .chain_update(if undo { "undo-import" } else { "import" })
            .chain_update(plan.unwrap_or_default());
        let mut count = 0;
        let mut through = String::new();
        if undo {
            for (id, restored) in &now.0 {
                if !restored.0.is_empty() && !self.0.contains_key(id) {
                    count += 1;
                    through = through.max(restored.0.clone());
                    digest.update(serde_json::json!([id, restored]).to_string());
                }
            }
        }
        for (id, old) in self.0 {
            let after = now.0.get(&id);
            if after == Some(&old) || (old.0.is_empty() && after.is_none_or(|a| a.0.is_empty())) {
                continue;
            }
            count += 1;
            digest.update(serde_json::json!([id, old]).to_string());
            through = through
                .max(old.0)
                .max(after.map(|a| a.0.clone()).unwrap_or_default());
        }
        verify(digest, count, &through, approval)
    }
}
