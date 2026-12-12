//! Явный выбор для будущих выписок. Совпадение суммы, даты, части имени
//! или имени из правила автокатегории не подтверждает владельца.
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use super::{ambiguous, candidates, current, is_transfer, save, Candidate, Scope};
use crate::csv_import::{OwnerSource, Parsed, TransferOverrides};
use crate::{error::invalid, ids, import_log, Result};

#[cfg(test)]
mod tests;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferRule {
    pub id: String,
    pub revision: String,
    pub account_id: String,
    pub currency_code: String,
    pub income: bool,
    pub category: String,
    pub payee: String,
    pub own: bool,
    pub ask_only: bool,
}

// Описание целиком должно указывать на вторую сторону. Например,
// «с карты» у списания указывает лишь на собственную карту владельца.
static SENDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:(?:перевод с карты|пополнение через карту)\s+[*•xх]{1,6}\s*[0-9]{4}",
        r"|(?:перевод|пополнение) по сбп от\s+\+7(?:[ ()-]*[0-9]){10})$"
    ))
    .unwrap()
});

static RECIPIENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:перевод на карту\s+[*•xх]{1,6}\s*[0-9]{4}",
        r"|перевод по сбп на номер\s+\+7(?:[ ()-]*[0-9]){10})$"
    ))
    .unwrap()
});

pub(super) fn ask_only(payee: &str, category: &str, income: bool) -> bool {
    // У зачисления другой категории возможен возврат покупки. Не обещаем
    // автоматический ответ для строк, которые импорт не считает переводами.
    let top_up = income
        && matches!(
            category.trim().to_lowercase().as_str(),
            "пополнение" | "пополнения"
        );
    if !is_transfer(category) && !top_up {
        return true;
    }
    let counterpart = if income { &SENDER } else { &RECIPIENT };
    !counterpart.is_match(payee)
}

pub fn list_rules(conn: &Connection) -> Result<Vec<TransferRule>> {
    let mut statement = conn.prepare(
        "SELECT id, revision, account_id, currency_code, income, category, payee, own
         FROM transfer_rules ORDER BY payee, category, account_id, income",
    )?;
    let rows = statement.query_map([], |row| {
        let category = row.get::<_, String>(5)?;
        let payee = row.get::<_, String>(6)?;
        Ok(TransferRule {
            id: row.get(0)?,
            revision: row.get(1)?,
            account_id: row.get(2)?,
            currency_code: row.get(3)?,
            income: row.get(4)?,
            ask_only: ask_only(&payee, &category, row.get(4)?),
            category,
            payee,
            own: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn change_rule(
    conn: &mut Connection,
    id: &str,
    revision: &str,
    own: Option<bool>,
) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let changed = match own {
        Some(own) => tx.execute(
            "UPDATE transfer_rules SET own=?3,revision=?4 WHERE id=?1 AND revision=?2",
            params![id, revision, own, ids::new_id()],
        )?,
        None => tx.execute(
            "DELETE FROM transfer_rules WHERE id=?1 AND revision=?2",
            params![id, revision],
        )?,
    };
    if changed != 1 {
        return invalid("Правило уже изменилось или отменено. Обновите список.");
    }
    tx.commit()?;
    Ok(())
}

fn remember_rule(conn: &Connection, item: &Candidate, own: bool) -> Result<()> {
    if !item.can_remember {
        return invalid("В выписке нет исходного описания. Выберите «Только сейчас».");
    }
    conn.execute(
        "INSERT INTO transfer_rules(id,revision,account_id,currency_code,income,category,payee,own)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(account_id,currency_code,income,category,payee) DO UPDATE
         SET own=excluded.own, revision=excluded.revision WHERE own<>excluded.own",
        params![
            ids::new_id(),
            ids::new_id(),
            item.account_id,
            item.currency_code,
            item.amount > 0,
            item.category,
            item.payee,
            own
        ],
    )?;
    Ok(())
}

#[derive(Deserialize)]
pub struct Selection {
    pub id: String,
    pub revision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoiceInput {
    pub id: String,
    pub revision: String,
    pub own: bool,
    pub remember: bool,
    pub selection: Vec<Selection>,
}

fn comparable(item: &Candidate, other: &Candidate) -> bool {
    item.id != other.id
        && other.decision.is_none()
        && item.can_remember
        && other.can_remember
        && item.account_id == other.account_id
        && item.currency_code == other.currency_code
        && item.amount.signum() == other.amount.signum()
        && item.category == other.category
        && item.payee == other.payee
}

pub fn similar(conn: &mut Connection, id: &str, revision: &str) -> Result<Vec<Candidate>> {
    let tx = conn.transaction()?;
    let item = current(&tx, id, revision)?;
    let scope = Scope {
        account_id: Some(item.account_id.clone()),
        ..Default::default()
    };
    let mut rows = candidates(&tx, &scope, None)?;
    rows.retain(|row| comparable(&item, row));
    tx.commit()?;
    Ok(rows)
}

pub fn save_choice(conn: &mut Connection, input: ChoiceInput) -> Result<()> {
    if input.selection.len() > 100 {
        return invalid("За один раз можно выбрать до 100 похожих переводов.");
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let item = current(&tx, &input.id, &input.revision)?;
    let mut selected = HashSet::new();
    for row in &input.selection {
        if !selected.insert(&row.id) {
            return invalid("Одна операция выбрана дважды. Обновите список похожих.");
        }
        let other = current(&tx, &row.id, &row.revision)?;
        if !comparable(&item, &other) {
            return invalid("Похожие переводы изменились. Обновите список и проверьте выбор.");
        }
        save(&tx, &other, Some(input.own))?;
    }
    save(&tx, &item, Some(input.own))?;
    if input.remember {
        remember_rule(&tx, &item, input.own)?;
    }
    tx.commit()?;
    Ok(())
}

/// Вызывается после разбора повторов, пар и округлений. Указание владельца
/// никогда не создаёт вторую проводку и не меняет старую при привязке.
pub(crate) fn plan_import(
    conn: &Connection,
    rows: &mut [Parsed],
    overrides: &TransferOverrides,
) -> Result<()> {
    let mut lookup = conn.prepare_cached(
        "SELECT r.own FROM transfer_rules r JOIN accounts a
            ON a.id=r.account_id AND a.currency_code=r.currency_code
         WHERE r.account_id=?1 AND r.income=?2 AND r.category=?3 AND r.payee=?4",
    )?;
    for entry in rows {
        let (Some(t), Some(payee), [leg]) = (
            &entry.input,
            entry.raw_payee.as_deref(),
            entry.bank_legs.as_slice(),
        ) else {
            continue;
        };
        let row = &mut entry.row;
        if row.transfer_group != Some("other")
            || row.duplicate
            || row.error.is_some()
            || entry.convert.is_some()
            || entry.rounding.is_some()
            || !matches!(t.kind.as_str(), "expense" | "income")
            || !ambiguous(payee, leg.signed_amount > 0, is_transfer(&leg.category))
        {
            continue;
        }
        if overrides.contains_key(&row.line) {
            row.owner_source = Some(OwnerSource::Manual);
            continue;
        }
        let Some(own) = lookup
            .query_row(
                params![t.account_id, leg.signed_amount > 0, leg.category, payee],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
        else {
            continue;
        };
        if ask_only(payee, &leg.category, leg.signed_amount > 0)
            || import_log::has_owner_match(conn, t)?
        {
            row.owner_source = Some(OwnerSource::Ask);
            continue;
        }
        row.owner_source = Some(OwnerSource::Rule);
        row.unpaired_own_transfer = own;
    }
    Ok(())
}
