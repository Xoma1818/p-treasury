//! Банковские итоги по исходным строкам выписки независимо от правил бюджета.

use std::collections::HashMap;

use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::transactions::{Filter, Sums, Txn};
use crate::{accounts, currencies, transactions, Error, Result};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankLeg {
    pub account_id: String,
    pub date: String,
    pub signed_amount: i64,
    /// «Ваша категория», если заполнена, иначе категория по умолчанию из выписки.
    pub category: String,
    /// Старая выписка без отметки не подтверждает участие в банковской аналитике.
    pub in_analytics: Option<bool>,
    /// Точная дата и время операции, только если они присутствуют в исходной таблице.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_stamp: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayLeg {
    #[serde(flatten)]
    pub leg: BankLeg,
    pub is_transfer: bool,
}

fn is_transfer(category: &str) -> bool {
    matches!(
        category.trim().to_lowercase().as_str(),
        "перевод" | "переводы"
    )
}

fn read_leg(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<BankLeg> {
    Ok(BankLeg {
        account_id: row.get(offset)?,
        date: row.get(offset + 1)?,
        signed_amount: row.get(offset + 2)?,
        category: row.get(offset + 3)?,
        in_analytics: row.get(offset + 4)?,
        source_stamp: row.get(offset + 5)?,
    })
}

/// В выписке покупка — одно списание, в Казне она может быть чеком из нескольких частей.
pub(crate) const ANCHOR: &str = "CASE WHEN t.split_id IS NULL THEN t.id ELSE
    (SELECT min(part.id) FROM transactions part WHERE part.split_id = t.split_id) END";

fn anchor_id(conn: &Connection, id: &str) -> Result<String> {
    conn.prepare_cached(&format!(
        "SELECT {ANCHOR} FROM transactions t WHERE t.id = ?1 OR t.split_id = ?1 LIMIT 1"
    ))?
    .query_row([id], |row| row.get(0))
    .optional()?
    .ok_or(Error::NotFound("операция"))
}

fn updated_leg(conn: &Connection, anchor: &str, leg: &BankLeg) -> Result<Option<BankLeg>> {
    let previous = conn
        .prepare_cached(
            "SELECT account_id, bank_date, signed_amount, category, in_analytics, source_stamp
                         FROM bank_legs WHERE transaction_id = ?1 AND account_id = ?2",
        )?
        .query_row(params![anchor, leg.account_id], |r| read_leg(r, 0))
        .optional()?;
    let Some(old) = previous else {
        return Ok(Some(leg.clone()));
    };
    if matches!((&old.source_stamp, &leg.source_stamp), (Some(a), Some(b)) if a != b) {
        return crate::error::invalid("время строки отличается от уже загруженного движения");
    }
    let mut next = if old.in_analytics.is_some() && leg.in_analytics.is_none() {
        old.clone()
    } else {
        leg.clone()
    };
    next.source_stamp = leg
        .source_stamp
        .clone()
        .or_else(|| old.source_stamp.clone());
    Ok((next != old).then_some(next))
}

pub fn needs_update(conn: &Connection, transaction_id: &str, leg: &BankLeg) -> Result<bool> {
    Ok(updated_leg(conn, &anchor_id(conn, transaction_id)?, leg)?.is_some())
}

/// Добавление строки, привязка и уточняющий импорт вызывают метод внутри одной транзакции.
pub fn save_leg(
    conn: &Connection,
    transaction_id: &str,
    leg: &BankLeg,
    import_id: &str,
) -> Result<()> {
    let anchor = anchor_id(conn, transaction_id)?;
    let Some(leg) = updated_leg(conn, &anchor, leg)? else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO bank_leg_versions(transaction_id, account_id, import_id, bank_date, signed_amount, category, in_analytics, source_stamp)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![anchor, leg.account_id, import_id, leg.date, leg.signed_amount, leg.category, leg.in_analytics, leg.source_stamp],
    )?;
    Ok(())
}

pub(crate) fn move_to(conn: &Connection, from: &str, to: &str) -> Result<()> {
    let anchor = anchor_id(conn, to)?;
    conn.execute(
        "UPDATE bank_leg_versions SET transaction_id = ?2 WHERE transaction_id = ?1",
        params![from, anchor],
    )?;
    Ok(())
}

pub(crate) fn restore_account_side(conn: &Connection, transfer: &str, side: &str) -> Result<()> {
    conn.execute(
        "UPDATE bank_leg_versions SET transaction_id = ?2 WHERE transaction_id = ?1
         AND account_id = (SELECT account_id FROM transactions WHERE id = ?2)",
        params![transfer, side],
    )?;
    Ok(())
}

pub(crate) fn describe(conn: &Connection, items: &mut [Txn]) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = items.iter().map(|t| &t.id).collect();
    let mut query = conn.prepare(&format!(
        "SELECT t.id, b.account_id, b.bank_date, b.signed_amount, b.category, b.in_analytics, b.source_stamp
         FROM transactions t JOIN bank_legs b ON b.transaction_id = {ANCHOR}
         WHERE t.id IN (SELECT value FROM json_each(?1)) ORDER BY b.revision"
    ))?;
    let mut by_id: HashMap<String, Vec<DisplayLeg>> = HashMap::new();
    for row in query.query_map([serde_json::json!(ids).to_string()], |r| {
        Ok((r.get::<_, String>(0)?, read_leg(r, 1)?))
    })? {
        let (id, leg) = row?;
        by_id.entry(id).or_default().push(DisplayLeg {
            is_transfer: is_transfer(&leg.category),
            leg,
        });
    }
    for item in items {
        item.bank_legs = Some(by_id.remove(&item.id).unwrap_or_default());
    }
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankSums {
    #[serde(flatten)]
    pub sums: Sums,
    pub source_rows: usize,
    pub counted_rows: usize,
}

pub fn sums(conn: &Connection, filter: &Filter, include_transfers: bool) -> Result<BankSums> {
    let filter = Filter {
        counted: false,
        bank_mode: true,
        ..filter.clone()
    };
    let (predicate, mut args) = transactions::where_clause(conn, &filter)?;
    let matched = format!("FROM transactions t JOIN accounts a ON a.id = t.account_id
        JOIN currencies ca ON ca.code = a.currency_code LEFT JOIN categories c ON c.id = t.category_id
        WHERE {predicate}");
    let currency = match &filter.account_id {
        Some(id) => accounts::head(conn, id)?.currency_code,
        None => currencies::base_currency(conn)?,
    };
    let mut out = BankSums {
        sums: Sums {
            count: conn.query_row(
                &format!("SELECT count(*) {matched}"),
                params_from_iter(&args),
                |r| r.get(0),
            )?,
            base_currency: currency,
            ..Default::default()
        },
        source_rows: 0,
        counted_rows: 0,
    };
    let mut scope = String::new();
    for (clause, value) in [
        ("b.account_id =", &filter.account_id),
        ("b.bank_date >=", &filter.date_from),
        ("b.bank_date <=", &filter.date_to),
    ] {
        if let Some(value) = value {
            args.push(Value::Text(value.clone()));
            scope.push_str(&format!(" AND {clause} ?{}", args.len()));
        }
    }
    let mut query = conn.prepare(&format!(
        "SELECT b.account_id, b.bank_date, b.signed_amount, b.category, b.in_analytics, b.source_stamp, a.currency_code
         FROM bank_legs b JOIN accounts a ON a.id = b.account_id
         WHERE b.transaction_id IN (SELECT {ANCHOR} {matched}) {scope}"
    ))?;
    let rows = query.query_map(params_from_iter(&args), |r| {
        Ok((read_leg(r, 0)?, r.get::<_, String>(6)?))
    })?;
    for row in rows {
        let (leg, currency) = row?;
        out.source_rows += 1;
        if leg.in_analytics != Some(true) || (!include_transfers && is_transfer(&leg.category)) {
            continue;
        }
        let Some(amount) = currencies::convert(
            conn,
            leg.signed_amount,
            &currency,
            &out.sums.base_currency,
            &leg.date,
        )?
        else {
            if !out.sums.missing_rates.contains(&currency) {
                out.sums.missing_rates.push(currency);
            }
            continue;
        };
        out.counted_rows += 1;
        if amount < 0 {
            out.sums.expense = out
                .sums
                .expense
                .checked_sub(amount)
                .ok_or_else(sum_overflow)?;
        } else {
            out.sums.income = out
                .sums
                .income
                .checked_add(amount)
                .ok_or_else(sum_overflow)?;
        }
    }
    out.sums.total = out.sums.income - out.sums.expense;
    Ok(out)
}

fn sum_overflow() -> Error {
    Error::Validation("банковский итог превышает допустимую сумму".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accounts::tests::input, categories, import_log, storage::Storage, transactions::TxnInput,
    };

    fn batch(c: &Connection, id: &str) {
        c.execute(
            "INSERT INTO import_batches(id, created_at, origin, file_name)
                   VALUES (?1, '2026-12-02', 'manual', 'учебная.csv')",
            [id],
        )
        .unwrap();
    }

    fn add(c: &Connection, account: &str, dest: Option<&str>, kind: &str, amount: i64) -> String {
        let category_id = if dest.is_none() {
            Some(
                c.query_row(
                    "SELECT id FROM categories WHERE kind = ?1 LIMIT 1",
                    [kind],
                    |r| r.get(0),
                )
                .unwrap(),
            )
        } else {
            None
        };
        transactions::create(
            c,
            &TxnInput {
                kind: kind.into(),
                account_id: account.into(),
                amount,
                date: "2026-12-01".into(),
                to_account_id: dest.map(Into::into),
                to_amount: None,
                category_id,
                payee: None,
                note: None,
            },
        )
        .unwrap()
    }

    fn leg(account: &str, signed_amount: i64, category: &str, flag: Option<bool>) -> BankLeg {
        BankLeg {
            account_id: account.into(),
            date: "2026-12-01".into(),
            signed_amount,
            category: category.into(),
            in_analytics: flag,
            source_stamp: None,
        }
    }

    #[test]
    fn account_dates_flags_categories_and_selection_use_real_statement_sides() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let a = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let b = accounts::create(c, &input("Копилка", "savings", "RUB", 0)).unwrap();
        batch(c, "first");
        let transfer = add(c, &a, Some(&b), "transfer", 5000);
        let debit = leg(&a, -5000, "Переводы", Some(true));
        let mut credit = leg(&b, 5000, "Подарок", Some(true));
        credit.date = "2026-12-02".into();
        save_leg(c, &transfer, &debit, "first").unwrap();
        save_leg(c, &transfer, &credit, "first").unwrap();
        let purchase = add(c, &a, None, "expense", 345);
        save_leg(c, &purchase, &leg(&a, -345, "Покупка", Some(true)), "first").unwrap();
        let ignored = add(c, &a, None, "income", 420);
        save_leg(c, &ignored, &leg(&a, 420, "Подарок", Some(false)), "first").unwrap();
        add(c, &a, None, "expense", 105);
        let plain = Filter {
            bank_mode: true,
            ..Default::default()
        };
        let all = sums(c, &plain, true).unwrap();
        assert_eq!(
            (all.sums.count, all.source_rows, all.counted_rows),
            (4, 4, 3)
        );
        assert_eq!(
            (all.sums.income, all.sums.expense, all.sums.total),
            (5000, 5345, -345)
        );
        let no_transfers = sums(c, &plain, false).unwrap();
        assert_eq!(
            (no_transfers.sums.income, no_transfers.sums.expense),
            (5000, 345)
        );
        let page = transactions::list(c, &plain).unwrap();
        assert_eq!(page.total, 4);
        assert_eq!(
            page.items
                .iter()
                .find(|t| t.id == transfer)
                .unwrap()
                .bank_legs
                .as_ref()
                .unwrap()
                .len(),
            2
        );
        let tomorrow = Filter {
            account_id: Some(b.clone()),
            date_from: Some(credit.date.clone()),
            ..plain.clone()
        };
        assert_eq!(
            transactions::list(c, &tomorrow).unwrap().items[0].id,
            transfer
        );
        let later = sums(c, &tomorrow, true).unwrap();
        assert_eq!(
            (
                later.sums.count,
                later.source_rows,
                later.sums.income,
                later.sums.expense
            ),
            (1, 1, 5000, 0)
        );
        let selected = Filter {
            account_id: Some(a.clone()),
            payment_ids: Some(vec![transfer]),
            ..plain
        };
        let selected_sum = sums(c, &selected, false).unwrap();
        assert_eq!(
            (
                selected_sum.source_rows,
                selected_sum.counted_rows,
                selected_sum.sums.total
            ),
            (1, 0, 0)
        );
        assert_eq!(accounts::balance(c, &a, None).unwrap(), -5030);
    }

    #[test]
    fn reimport_and_undo_preserve_source_history_and_old_unknown_flags() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let a = accounts::create(c, &input("Карта", "debit", "USD", 0)).unwrap();
        for id in ["older", "modern", "changed"] {
            batch(c, id);
        }
        let txn = add(c, &a, None, "income", 1200);
        let mut observed = leg(&a, 1200, "Прочее", None);
        save_leg(c, &txn, &observed, "older").unwrap();
        let account = Filter {
            account_id: Some(a),
            ..Default::default()
        };
        assert_eq!(sums(c, &account, true).unwrap().counted_rows, 0);
        observed.in_analytics = Some(true);
        observed.source_stamp = Some("2026-12-01 12:30:14".into());
        save_leg(c, &txn, &observed, "modern").unwrap();
        save_leg(c, &txn, &observed, "modern").unwrap();
        let other = BankLeg {
            source_stamp: Some("2026-12-01 19:54:07".into()),
            ..observed.clone()
        };
        assert!(save_leg(c, &txn, &other, "changed").is_err());
        c.execute("INSERT INTO import_keys(transaction_id,account_id,kind,bank_date,bank_amount,bank_payee)
                   VALUES (?1,?2,'income',?3,1200,'')", params![txn, observed.account_id, observed.date]).unwrap();
        let summary = sums(c, &account, true).unwrap();
        assert_eq!(summary.sums.base_currency, "USD");
        assert_eq!(summary.sums.income, 1200);
        let all = sums(c, &Filter::default(), true).unwrap();
        assert_eq!(all.sums.income, 0);
        assert_eq!(all.sums.missing_rates, ["USD"]);
        observed.in_analytics = None;
        observed.source_stamp = None;
        save_leg(c, &txn, &observed, "older").unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM bank_leg_versions", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        observed.in_analytics = Some(false);
        save_leg(c, &txn, &observed, "changed").unwrap();
        assert_eq!(sums(c, &account, true).unwrap().sums.income, 0);
        import_log::undo(c, "changed").unwrap();
        assert_eq!(sums(c, &account, true).unwrap().sums.income, 1200);
        let mut journal = crate::undo::Journal::default();
        journal
            .record(db.conn_mut(), "Удалить операцию", |c| {
                transactions::delete(c, &txn)
            })
            .unwrap();
        assert_eq!(sums(db.conn(), &account, true).unwrap().source_rows, 0);
        assert_eq!(
            db.conn()
                .query_row("SELECT source_stamp FROM import_deleted", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "2026-12-01 12:30:14"
        );
        journal.undo(db.conn()).unwrap();
        assert_eq!(sums(db.conn(), &account, true).unwrap().sums.income, 1200);
    }

    #[test]
    fn receipt_remains_one_bank_purchase_after_replacing_parts() {
        use crate::receipts::{self, PartInput, ReceiptInput};
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let a = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let cats: Vec<String> = c
            .prepare("SELECT id FROM categories WHERE kind = 'expense' LIMIT 2")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        batch(c, "receipt");
        let mut receipt = ReceiptInput {
            date: "2026-12-01".into(),
            account_id: a.clone(),
            payee: None,
            note: None,
            total: 250,
            parts: vec![
                PartInput {
                    category_id: cats[0].clone(),
                    amount: 150,
                    note: None,
                },
                PartInput {
                    category_id: cats[1].clone(),
                    amount: 100,
                    note: None,
                },
            ],
            tags: vec![],
            event_id: None,
        };
        let group = receipts::create(db.conn_mut(), &receipt).unwrap();
        let purchase = leg(&a, -250, "Покупка", Some(true));
        save_leg(db.conn(), &group, &purchase, "receipt").unwrap();
        receipt.parts[1].amount = 150;
        receipt.total = 300;
        receipts::update(db.conn_mut(), &group, &receipt).unwrap();
        let filter = Filter {
            bank_mode: true,
            ..Default::default()
        };
        let c = db.conn();
        let all = sums(c, &filter, false).unwrap();
        assert_eq!(
            (all.sums.count, all.source_rows, all.sums.expense),
            (2, 1, 250)
        );
        let page = transactions::list(c, &filter).unwrap();
        for t in page.items {
            assert_eq!(t.bank_legs.unwrap()[0].leg, purchase);
            assert!(!needs_update(c, &t.id, &purchase).unwrap());
            let chosen = Filter {
                payment_ids: Some(vec![t.id]),
                ..filter.clone()
            };
            assert_eq!(sums(c, &chosen, false).unwrap().sums.expense, 250);
        }
        assert_eq!(accounts::balance(c, &a, None).unwrap(), -300);
    }

    #[test]
    fn absorption_and_undo_restore_each_original_side_and_batch() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let a = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let b = accounts::create(c, &input("Копилка", "savings", "RUB", 0)).unwrap();
        for id in ["debit", "credit", "both"] {
            batch(c, id);
        }
        let from = add(c, &a, None, "expense", 500);
        let to = add(c, &b, None, "income", 500);
        let debit = leg(&a, -500, "Переводы", Some(true));
        let credit = leg(&b, 500, "Подарок", Some(true));
        for (txn, side, source) in [(&from, &debit, "debit"), (&to, &credit, "credit")] {
            c.execute(
                "UPDATE transactions SET import_id=?2 WHERE id=?1",
                params![txn, source],
            )
            .unwrap();
            save_leg(c, txn, side, source).unwrap();
        }
        let transfer = TxnInput {
            kind: "transfer".into(),
            date: debit.date.clone(),
            account_id: a,
            amount: 500,
            to_account_id: Some(b),
            to_amount: Some(500),
            category_id: None,
            payee: None,
            note: None,
        };
        import_log::convert_to_transfer(c, "both", &from, transfer, Some(&to)).unwrap();
        let all = sums(c, &Default::default(), false).unwrap();
        assert_eq!(
            (
                all.sums.count,
                all.source_rows,
                all.sums.income,
                all.sums.expense
            ),
            (1, 2, 500, 0)
        );
        let changed = BankLeg {
            in_analytics: Some(false),
            ..credit.clone()
        };
        save_leg(c, &from, &changed, "both").unwrap();
        import_log::undo(c, "both").unwrap();
        assert!(!needs_update(c, &from, &debit).unwrap());
        assert!(!needs_update(c, &to, &credit).unwrap());
        let restored = sums(c, &Default::default(), true).unwrap();
        assert_eq!(
            (
                restored.sums.count,
                restored.source_rows,
                restored.sums.income,
                restored.sums.expense
            ),
            (2, 2, 500, 500)
        );
    }
}
