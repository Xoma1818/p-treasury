//! Отдельная денежная сторона покупки Т-Банка. Цена покупки и её банковская
//! аналитика остаются исходными даже после ссылки на существующую запись.
use super::{Account, AccountIssue, Op};
use crate::csv_import::{Parsed, TransferOverrides};
use crate::transactions::TxnInput;
use crate::{money, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

#[derive(Serialize)]
pub(crate) struct Pending {
    pub target: String,
    source: String,
    date: String,
    amount: i64,
    source_key: String,
}

pub(super) fn has_amount(op: &Op, minor: u32) -> bool {
    op.rounding
        .as_deref()
        .is_some_and(|raw| money::parse_amount(raw, minor).is_ok_and(|amount| amount > 0))
}

fn reject(row: &mut Parsed, message: impl Into<String>) {
    row.row.error = Some(message.into());
    row.row.duplicate = false;
    row.row.time_conflict = None;
    row.row.to_transfer = false;
    row.input = None;
    row.convert = None;
    row.repeat_source = None;
}

pub(super) fn plan(
    conn: &Connection,
    ops: &[Op],
    sources: &[Option<&Account>],
    accounts: &[Account],
    overrides: &TransferOverrides,
    blocked: &BTreeMap<String, AccountIssue>,
    parsed: &mut [Parsed],
) -> Result<()> {
    let saved = super::remembered(conn)?;
    let mut occurrences = HashMap::new();
    let mut existing = conn.prepare_cached(
        "SELECT amount FROM tbank_roundings WHERE source_key=?1 OR purchase_id=?2
         ORDER BY source_key=?1 DESC LIMIT 1",
    )?;
    let mut previous = conn.prepare_cached(
        "SELECT DISTINCT t.to_account_id FROM tbank_roundings r
         JOIN transactions t ON t.id=r.transfer_id JOIN accounts a ON a.id=t.to_account_id
         WHERE a.currency_code=?1 AND a.archived_at IS NULL",
    )?;
    let mut destinations = HashMap::new();
    for ((op, account), row) in ops.iter().zip(sources).zip(parsed) {
        let (Some(raw), Some(account)) = (&op.rounding, account) else {
            continue;
        };
        let minor = account.minor;
        let amount = match money::parse_amount(raw, minor) {
            Ok(0) => continue,
            Ok(n) if n > 0 => n,
            _ => {
                reject(row, "проверьте сумму в колонке «Округление»");
                continue;
            }
        };
        let Ok(purchase_amount) = money::parse_amount(&op.amount, minor) else {
            continue;
        };
        // Считаем кратность по всем исходным вхождениям, включая удалённые.
        // Номер строки и имя файла меняются у перекрывающихся выписок.
        let identity = (
            &account.id,
            &op.date,
            &op.source_stamp,
            purchase_amount,
            &op.payee,
        );
        let nth = occurrences.entry(identity).or_insert(0_usize);
        *nth += 1;
        let bytes = serde_json::to_vec(&(identity, *nth)).expect("строки и целые числа");
        let key = format!("{:x}", Sha256::digest(bytes));
        if row.row.error.is_some() || (row.input.is_none() && row.repeat_source.is_none()) {
            continue;
        }
        let expected = purchase_amount
            .checked_add(amount)
            .and_then(i64::checked_neg);
        if op.income
            || purchase_amount <= 0
            || account.investment
            || expected.is_none()
            || op.rounded_total.as_ref().is_some_and(|total| {
                money::parse_amount(&total.replace('−', "-"), minor).ok() != expected
            })
        {
            reject(
                row,
                "проверьте цену покупки, округление и сумму с округлением в валюте счёта",
            );
            continue;
        }
        let anchor = row
            .repeat_source
            .as_ref()
            .map(|(_, id)| crate::bank_analytics::anchor_id(conn, id))
            .transpose()?;
        if let Some(stored) = existing
            .query_row(params![key, anchor], |r| r.get::<_, i64>(0))
            .optional()?
        {
            if stored != amount {
                reject(
                    row,
                    "округление этой покупки отличается от уже загруженного",
                );
            }
            continue;
        }
        let currency = &account.currency;
        if let Some(issue) = blocked.get(currency) {
            reject(row, &issue.message);
            continue;
        }
        if !destinations.contains_key(currency) {
            let candidates: Vec<_> = accounts
                .iter()
                .filter(|a| a.broker && a.currency == *currency)
                .collect();
            let named: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|a| a.lower == "инвесткопилка")
                .collect();
            let used: Vec<String> = previous
                .query_map([currency], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let remembered = saved.get(&format!("tbank:account:{currency}:инвесткопилка"));
            let automatic = match (candidates.as_slice(), named.as_slice(), used.as_slice()) {
                ([only], _, _) => Some(only.id.as_str()),
                (_, _, [only]) => candidates
                    .iter()
                    .find(|a| a.id == *only)
                    .map(|a| a.id.as_str()),
                (_, [only], _) => Some(only.id.as_str()),
                _ => remembered.and_then(|id| {
                    candidates
                        .iter()
                        .find(|a| a.id == *id)
                        .map(|a| a.id.as_str())
                }),
            };
            destinations.insert(currency, automatic);
        }
        let selected = if let Some(id) = overrides.get(&op.line) {
            row.row.rounding_currency = Some(currency.clone());
            accounts
                .iter()
                .find(|a| a.id == *id && a.broker && a.currency == *currency)
                .map(|a| a.id.as_str())
        } else {
            destinations[currency]
        };
        let Some(target) = selected else {
            row.row.rounding_currency = Some(currency.clone());
            reject(
                row,
                format!("выберите брокерский счёт в {currency} для округления"),
            );
            continue;
        };
        row.row.rounding = Some(money::format_amount(amount, minor, false));
        row.rounding = Some(Pending {
            target: target.to_owned(),
            source: account.id.clone(),
            date: op.date.clone(),
            amount,
            source_key: key,
        });
    }
    Ok(())
}

pub(crate) fn save(conn: &Connection, r: Pending, purchase: &str, batch: &str) -> Result<()> {
    let purchase = crate::bank_analytics::anchor_id(conn, purchase)?;
    let transfer = crate::transactions::create(
        conn,
        &TxnInput {
            kind: "transfer".into(),
            date: r.date,
            account_id: r.source,
            amount: r.amount,
            to_amount: Some(r.amount),
            to_account_id: Some(r.target),
            category_id: None,
            payee: Some("Округление покупки".into()),
            note: None,
        },
    )?;
    conn.execute(
        "UPDATE transactions SET import_id=?2 WHERE id=?1",
        params![transfer, batch],
    )?;
    conn.execute(
        "INSERT INTO tbank_roundings(source_key,purchase_id,transfer_id,amount,import_id)
         VALUES (?1,?2,?3,?4,?5)",
        params![r.source_key, purchase, transfer, r.amount, batch],
    )?;
    Ok(())
}
