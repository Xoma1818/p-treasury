//! Пакетная сверка по фактическим проводкам в валюте каждого счёта.
//! Дата и остаток банка относятся только к одной строке сверки.

use super::{checkpoint, opening, quote, revision, write_text, Opening, STALE_PREVIEW};
use crate::error::invalid;
use crate::{accounts, bank_import, import_log, time, Error, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementInput {
    pub import_id: Option<String>,
    pub rows: Vec<StatementItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementItem {
    pub account_id: String,
    pub date: String,
    pub actual_balance: Option<i64>,
    pub revision: Option<String>,
    #[serde(default)]
    pub full_history: bool,
    pub action: Option<StatementAction>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StatementAction {
    Confirm,
    SetOpening,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementRow {
    pub account_id: String,
    pub date: String,
    pub actual_balance: Option<i64>,
    pub balance: i64,
    pub opening_balance: i64,
    pub opening_date: String,
    pub difference: Option<i64>,
    pub revision: String,
    pub suggested_opening: Option<i64>,
    pub reason: Option<&'static str>,
    pub credited: i64,
    pub debited: i64,
    pub transfers_in: i64,
    pub transfers_out: i64,
    pub refunds: i64,
    /// Уже включены в исходящие переводы.
    pub roundings: i64,
    pub adjustments: i64,
    /// Число проведённых операций, которые идут позже даты сверки.
    pub after_date: i64,
}

/// Снимок после записи всех сторон переводов, возвратов и округлений.
/// Восстановленный из архива или ранее существовавший счёт не был создан
/// этой загрузкой. Последняя дата строки не подтверждает полноту выписки.
pub(crate) fn record_import(
    conn: &Connection,
    saved: &import_log::Saved,
    planned: &[bank_import::PlannedAccount],
    complete: bool,
) -> Result<()> {
    for row in &saved.statement_accounts {
        let id = &row.account_id;
        let fresh = complete && planned.iter().any(|a| a.id == *id && !a.is_broker);
        let initial = if fresh {
            Some(revision(conn, id, "9999-12-31", &opening(conn, id)?)?)
        } else {
            None
        };
        conn.execute(
            "INSERT INTO statement_accounts(import_id, account_id, last_date, opening_revision)
             VALUES (?1, ?2, ?3, ?4)",
            params![saved.import_id, id, row.date, initial],
        )?;
    }
    Ok(())
}

struct Source {
    last_date: String,
    opening_revision: Option<String>,
}

fn source(conn: &Connection, batch: &str, id: &str) -> Result<Source> {
    conn.query_row(
        "SELECT a.last_date, a.opening_revision FROM statement_accounts a
         JOIN import_batches i ON a.import_id=i.id
         WHERE a.import_id=?1 AND a.account_id=?2 AND i.undone_at IS NULL",
        params![batch, id],
        |r| {
            Ok(Source {
                last_date: r.get(0)?,
                opening_revision: r.get(1)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| {
        Error::Validation(
            "Импорт отменён или счёта нет в выписке. Откройте сверку из раздела «Счета».".into(),
        )
    })
}

fn opening_obstacle(
    conn: &Connection,
    source: Option<Source>,
    start: &Opening,
    row: &StatementRow,
) -> Result<Option<&'static str>> {
    let Some(source) = source else {
        return Ok(Some("Сверьте начальный остаток и операции по счёту."));
    };
    let Some(expected) = source.opening_revision else {
        return Ok(Some("Начальный остаток можно рассчитать только для нового счёта при загрузке без пропусков."));
    };
    if row.date < source.last_date || row.date < start.date || row.after_date > 0 {
        return Ok(Some("Выберите дату не раньше последней операции счёта."));
    }
    if start.kind != "debit"
        || start.balance != 0
        || revision(conn, &row.account_id, "9999-12-31", start)? != expected
    {
        return Ok(Some(
            "После загрузки данные счёта изменились. Проверьте операции и начальный остаток.",
        ));
    }
    if row.difference.is_some_and(|diff| diff < 0) {
        return Ok(Some("Начальный остаток дебетового счёта получился отрицательным. Проверьте списания и поступления."));
    }
    let confirmed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM account_reconciliations WHERE account_id=?1)",
        [&row.account_id],
        |r| r.get(0),
    )?;
    Ok(confirmed.then_some("У счёта уже есть завершённая сверка. Проверьте операции по счёту."))
}

// Входящие переводы берутся в валюте получателя. Признаки аналитики,
// распределение расходов и оценки портфеля движение по счёту не меняют.
fn describe(conn: &Connection, batch: Option<&str>, item: &StatementItem) -> Result<StatementRow> {
    let id = &item.account_id;
    let date = &item.date;
    let source = batch.map(|b| source(conn, b, id)).transpose()?;
    let start = opening(conn, id)?;
    if start.archived || start.kind == "debt" {
        return invalid("Выберите открытый счёт, кроме служебного счёта долга.");
    }
    let balance = accounts::balance(conn, id, Some(date))?;
    let difference = item
        .actual_balance
        .map(|v| accounts::balance_difference(v, balance))
        .transpose()?;
    let mut query = conn.prepare_cached(
        "WITH movements AS (
           SELECT t.date, t.amount, CASE
             WHEN t.type='income' AND t.refund THEN 'refund'
             WHEN t.type='income' AND t.unpaired_own_transfer THEN 'in'
             WHEN t.type='transfer' OR t.unpaired_own_transfer THEN 'out'
             ELSE t.type END AS kind, r.transfer_id IS NOT NULL AS rounding
           FROM transactions t LEFT JOIN tbank_roundings r ON r.transfer_id=t.id AND t.type='transfer'
           WHERE t.account_id=?1 AND t.status='cleared'
           UNION ALL
           SELECT date, to_amount, 'in', 0 FROM transactions
           WHERE to_account_id=?1 AND status='cleared' AND type='transfer')
         SELECT COALESCE(sum(amount) FILTER (WHERE date<=?2 AND kind='income'), 0),
                COALESCE(sum(amount) FILTER (WHERE date<=?2 AND kind='expense'), 0),
                COALESCE(sum(amount) FILTER (WHERE date<=?2 AND kind='in'), 0),
                COALESCE(sum(amount) FILTER (WHERE date<=?2 AND kind='out'), 0),
                COALESCE(sum(amount) FILTER (WHERE date<=?2 AND kind='refund'), 0),
                COALESCE(sum(amount) FILTER (WHERE date<=?2 AND rounding), 0),
                COALESCE(sum(amount) FILTER (WHERE date<=?2 AND kind='adjustment'), 0),
                count(*) FILTER (WHERE date>?2)
         FROM movements",
    )?;
    let mut row = query.query_row(params![id, date], |r| {
        Ok(StatementRow {
            account_id: id.clone(),
            date: date.clone(),
            actual_balance: item.actual_balance,
            balance,
            opening_balance: start.balance,
            opening_date: start.date.clone(),
            difference,
            revision: String::new(),
            suggested_opening: None,
            reason: None,
            credited: r.get(0)?,
            debited: r.get(1)?,
            transfers_in: r.get(2)?,
            transfers_out: r.get(3)?,
            refunds: r.get(4)?,
            roundings: r.get(5)?,
            adjustments: r.get(6)?,
            after_date: r.get(7)?,
        })
    })?;
    if let Some(diff) = difference.filter(|d| *d != 0) {
        row.reason = opening_obstacle(conn, source, &start, &row)?;
        if row.reason.is_none() {
            // Состояние при создании гарантирует нулевой начальный остаток.
            row.suggested_opening = Some(diff);
        }
    }
    // У отметки в базе остаётся совместимая ревизия проводок. Для кнопки
    // дополнительно связываем выписку, сумму банка и показанное предложение.
    let mut hash = Sha256::new();
    for text in [
        "kazna/statement/1",
        &revision(conn, id, date, &start)?,
        &start.kind,
        batch.unwrap_or(""),
    ] {
        write_text(&mut hash, text);
    }
    hash.update([
        u8::from(item.actual_balance.is_some()),
        u8::from(row.suggested_opening.is_some()),
    ]);
    for value in [
        item.actual_balance.unwrap_or_default(),
        balance,
        start.balance,
        difference.unwrap_or_default(),
        row.credited,
        row.debited,
        row.transfers_in,
        row.transfers_out,
        row.refunds,
        row.roundings,
        row.adjustments,
    ] {
        // JSON передаёт деньги в JavaScript как number.
        if value.unsigned_abs() > 9_007_199_254_740_991 {
            return invalid("Сумма выходит за допустимые пределы.");
        }
        hash.update(value.to_le_bytes());
    }
    row.revision = format!("{:x}", hash.finalize());
    Ok(row)
}

fn validate(input: &StatementInput, completing: bool) -> Result<()> {
    let mut seen = HashSet::new();
    let today = time::today_local();
    for item in &input.rows {
        if !seen.insert(&item.account_id) {
            return invalid("Один счёт можно сверить только один раз за одну проверку.");
        }
        time::check_date(&item.date)?;
        if completing && item.date > today {
            return invalid("Дата сверки не может быть позже сегодняшнего дня.");
        }
    }
    Ok(())
}

pub fn statement_preview(
    conn: &mut Connection,
    input: StatementInput,
) -> Result<Vec<StatementRow>> {
    validate(&input, false)?;
    let tx = conn.transaction()?;
    let rows = input
        .rows
        .iter()
        .map(|item| describe(&tx, input.import_id.as_deref(), item))
        .collect::<Result<_>>()?;
    tx.commit()?;
    Ok(rows)
}

/// Весь выбор, включая изменения начальных остатков, записывается за один
/// шаг отмены. Отдельная отмена импорта не стирает подтверждённый владельцем
/// начальный остаток. Изменившиеся проводки делают отметку сверки устаревшей.
pub fn complete_statement(conn: &mut Connection, input: StatementInput) -> Result<()> {
    validate(&input, true)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut any = false;
    for item in &input.rows {
        let Some(actual) = item.actual_balance else {
            if item.action.is_some() {
                return invalid("Укажите остаток в банке для выбранного счёта.");
            }
            continue;
        };
        let row = describe(&tx, input.import_id.as_deref(), item)?;
        if item.revision.as_ref() != Some(&row.revision) {
            return invalid(STALE_PREVIEW);
        }
        match item.action {
            Some(StatementAction::Confirm) => {}
            Some(StatementAction::SetOpening) => {
                if !item.full_history {
                    return invalid("Подтвердите, что загрузили все операции по счёту.");
                }
                let Some(amount) = row.suggested_opening else {
                    return invalid(STALE_PREVIEW);
                };
                let changed = tx.execute(
                    "UPDATE accounts SET opening_balance=?2, updated_at=?3
                     WHERE id=?1 AND opening_balance=0 AND type='debit' AND archived_at IS NULL",
                    params![item.account_id, amount, time::now_utc()],
                )?;
                if changed != 1 {
                    return invalid(STALE_PREVIEW);
                }
            }
            None => return invalid("Выберите действие для счёта."),
        }
        let current = quote(&tx, &item.account_id, &item.date)?;
        checkpoint(&tx, &item.account_id, actual, &current)?;
        any = true;
    }
    if !any {
        return invalid("Укажите хотя бы один остаток в банке.");
    }
    tx.commit()?;
    Ok(())
}
