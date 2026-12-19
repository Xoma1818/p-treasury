//! Банковские итоги по исходным строкам выписки независимо от правил бюджета.

use std::collections::HashMap;

use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::transactions::{Filter, Sums, Txn};
use crate::{accounts, currencies, transactions, Error, Result};

pub mod clarification;
mod comparison;
pub mod control;
mod transfers;
pub use comparison::{compare, Comparison, ComparisonInput, ComparisonRow};
pub(crate) use transfers::TransferSettings;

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
    pub excluded_by_transfer_settings: bool,
    pub inclusion_override: Option<bool>,
    pub effective_included: bool,
    pub is_manual: bool,
    /// День банковской покупки. Сама строка возврата остаётся на дате зачисления.
    pub refund_purchase_date: Option<String>,
    pub refund_purchase_included: Option<bool>,
}

// Ручной возврат без строки выписки явно привязан к покупке в форме возврата.
// Для банковского импорта подбор покупки сам по себе не подтверждает учёт.
const INCLUDED: &str = "COALESCE(b.inclusion_override, b.in_analytics,
    b.is_manual AND t.refund_of IS NOT NULL AND t.import_id IS NULL)";

const SOURCE_JOINS: &str = "
    LEFT JOIN import_links l ON l.transaction_id=b.transaction_id AND l.account_id=b.account_id
    LEFT JOIN import_keys k ON k.transaction_id=b.transaction_id AND k.account_id=b.account_id
    LEFT JOIN transfer_decisions decision ON decision.transaction_id=b.transaction_id AND decision.account_id=b.account_id";

fn source_payee_sql() -> String {
    use crate::bank_import::original_payee_sql;
    format!(
        "COALESCE({}, {}, t.payee, '')",
        original_payee_sql("l.bank_payee"),
        original_payee_sql("k.bank_payee")
    )
}

pub(crate) fn is_transfer(category: &str) -> bool {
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

/// У отредактированной покупки счёт в журнале может уже отличаться от счёта
/// списания в выписке. Если кандидатов несколько, нужна однозначная сторона.
fn refund_purchases() -> String {
    format!(
        "WITH purchases AS (
        SELECT t.id, b.transaction_id AS anchor,
               COALESCE(MAX(CASE WHEN b.account_id = t.account_id THEN b.account_id END),
                        CASE WHEN count(*) = 1 THEN min(b.account_id) END) AS account_id
        FROM transactions t JOIN bank_analytics_legs b ON b.transaction_id = {ANCHOR}
        WHERE t.id IN (SELECT refund_of FROM transactions WHERE refund_of IS NOT NULL)
          AND b.signed_amount < 0
        GROUP BY t.id, b.transaction_id
    )"
    )
}

pub(crate) fn anchor_id(conn: &Connection, id: &str) -> Result<String> {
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
    crate::bank_inclusion::move_to(conn, from, &anchor, None)
}

pub(crate) fn restore_account_side(conn: &Connection, transfer: &str, side: &str) -> Result<()> {
    conn.execute(
        "UPDATE bank_leg_versions SET transaction_id = ?2 WHERE transaction_id = ?1
         AND account_id = (SELECT account_id FROM transactions WHERE id = ?2)",
        params![transfer, side],
    )?;
    crate::bank_inclusion::restore_account_side(conn, transfer, side)
}

pub(crate) fn describe(conn: &Connection, items: &mut [Txn]) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let settings = TransferSettings::load(conn)?;
    let ids: Vec<_> = items.iter().map(|t| &t.id).collect();
    let source_payee = source_payee_sql();
    let mut query = conn.prepare(&format!(
        "{} SELECT t.id, b.account_id, b.bank_date, b.signed_amount, b.category, b.in_analytics, b.source_stamp,
                b.inclusion_override, {INCLUDED}, b.is_manual, COALESCE(purchase.bank_date, p.date),
                CASE WHEN p.id IS NOT NULL THEN COALESCE(purchase.inclusion_override, purchase.in_analytics, 0) END,
                {source_payee}, CASE WHEN decision.transaction_id IS NOT NULL THEN t.unpaired_own_transfer END
         FROM transactions t JOIN bank_analytics_legs b ON b.transaction_id = {ANCHOR}
         {SOURCE_JOINS}
         LEFT JOIN transactions p ON p.id = t.refund_of
         LEFT JOIN purchases origin ON origin.id = p.id
         LEFT JOIN bank_analytics_legs purchase ON purchase.transaction_id = origin.anchor AND purchase.account_id = origin.account_id
         WHERE t.id IN (SELECT value FROM json_each(?1)) ORDER BY b.revision, b.account_id",
        refund_purchases()
    ))?;
    let mut by_id: HashMap<String, Vec<DisplayLeg>> = HashMap::new();
    for row in query.query_map([serde_json::json!(ids).to_string()], |r| {
        let leg = read_leg(r, 1)?;
        let is_transfer = is_transfer(&leg.category);
        let excluded_by_transfer_settings = is_transfer
            && settings.excludes_as(leg.signed_amount, &r.get::<_, String>(12)?, r.get(13)?);
        Ok((
            r.get::<_, String>(0)?,
            DisplayLeg {
                is_transfer,
                excluded_by_transfer_settings,
                leg,
                inclusion_override: r.get(7)?,
                effective_included: r.get(8)?,
                is_manual: r.get(9)?,
                refund_purchase_date: r.get(10)?,
                refund_purchase_included: r.get(11)?,
            },
        ))
    })? {
        let (id, leg) = row?;
        by_id.entry(id).or_default().push(leg);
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
    /// При дневной разбивке те же расходы по категориям выписки.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expense_by_category: Option<std::collections::BTreeMap<String, i64>>,
    pub source_rows: usize,
    pub counted_rows: usize,
    pub manual_rows: usize,
}

/// Итог и его объяснение используют одни и те же возвраты, даже когда
/// зачисление за границами периода или на другой счёт.
pub(crate) fn included_refunds() -> String {
    format!(
        "{}, included_refunds AS (
         SELECT t.id, p.anchor, p.account_id, b.signed_amount
         FROM transactions t JOIN purchases p ON p.id = t.refund_of
         JOIN bank_analytics_legs b ON b.transaction_id = t.id
         JOIN accounts credited ON credited.id = b.account_id
         JOIN accounts debited ON debited.id = p.account_id AND debited.currency_code = credited.currency_code
         WHERE t.refund_of IS NOT NULL AND t.status = 'cleared' AND b.signed_amount > 0 AND {INCLUDED}
         )",
        refund_purchases()
    )
}

/// Сумма возвращена в валюте покупки, до пересчёта по её курсу.
fn purchase_refunds(conn: &Connection) -> Result<HashMap<(String, String), i64>> {
    let mut query = conn.prepare_cached(&format!(
        "{} SELECT anchor, account_id, SUM(signed_amount)
         FROM included_refunds GROUP BY anchor, account_id",
        included_refunds()
    ))?;
    let rows = query.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn sums(conn: &Connection, filter: &Filter, include_transfers: bool) -> Result<BankSums> {
    journal_sums(conn, filter, include_transfers, false)
}

pub fn journal_sums(
    conn: &Connection,
    filter: &Filter,
    include_transfers: bool,
    daily: bool,
) -> Result<BankSums> {
    sums_with_trace(conn, filter, include_transfers, None, daily, None)
}

/// Для закрытого месяца нужны уже округлённые вклады, в том числе нулевые
/// после полного возврата или исключения перевода.
pub(crate) fn for_month(
    conn: &Connection,
    filter: &Filter,
    include_transfers: bool,
    selected: String,
    capture_rows: bool,
) -> Result<(BankSums, transactions::Contributions)> {
    let mut trace = comparison::Trace::new();
    let bank = sums_with_trace(
        conn,
        filter,
        include_transfers,
        capture_rows.then_some(&mut trace),
        false,
        Some(selected),
    )?;
    let parts = trace
        .into_iter()
        .map(|(id, part)| (id, part.sums))
        .collect();
    Ok((bank, parts))
}

/// Сопоставляем банковские строки с отчётом по тем же счетам в основной
/// валюте. Обычный compare также поддерживает отдельный режим оборота.
pub(crate) fn for_balance(
    conn: &Connection,
    filter: &Filter,
    include_transfers: bool,
    selected: String,
    ledger: transactions::Contributions,
) -> Result<(Sums, Vec<ComparisonRow>)> {
    let mut trace = comparison::Trace::new();
    let bank = sums_with_trace(
        conn,
        filter,
        include_transfers,
        Some(&mut trace),
        false,
        Some(selected),
    )?;
    let rows = comparison::rows(conn, filter, ledger, trace, true)?;
    Ok((bank.sums, rows))
}

fn sums_with_trace(
    conn: &Connection,
    filter: &Filter,
    include_transfers: bool,
    mut trace: Option<&mut comparison::Trace>,
    daily: bool,
    selected: Option<String>,
) -> Result<BankSums> {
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
        expense_by_category: daily.then(Default::default),
        sums: Sums {
            count: conn.query_row(
                &format!("SELECT count(*) {matched}"),
                params_from_iter(&args),
                |r| r.get(0),
            )?,
            base_currency: currency,
            daily: daily.then(Default::default),
            ..Default::default()
        },
        source_rows: 0,
        counted_rows: 0,
        manual_rows: 0,
    };
    let mut scope = String::new();
    if let Some(selected) = selected {
        args.push(Value::Text(selected));
        scope.push_str(&format!(
            " AND b.account_id IN (SELECT value FROM json_each(?{}))",
            args.len()
        ));
    }
    for (clause, value) in [
        ("b.account_id =", &filter.account_id),
        ("b.category =", &filter.bank_category),
        ("b.bank_date >=", &filter.date_from),
        ("b.bank_date <=", &filter.date_to),
    ] {
        if let Some(value) = value {
            args.push(Value::Text(value.clone()));
            scope.push_str(&format!(" AND {clause} ?{}", args.len()));
        }
    }
    let refunds = purchase_refunds(conn)?;
    let settings = TransferSettings::load(conn)?;
    let source_payee = source_payee_sql();
    let mut query = conn.prepare(&format!(
        "SELECT b.account_id, b.bank_date, b.signed_amount, b.category, b.in_analytics, b.source_stamp,
                a.currency_code, b.transaction_id, {INCLUDED}, b.is_manual, t.refund_of IS NOT NULL,
                {source_payee}, CASE WHEN decision.transaction_id IS NOT NULL THEN t.unpaired_own_transfer END
         FROM bank_analytics_legs b JOIN transactions t ON t.id = b.transaction_id
         JOIN accounts a ON a.id = b.account_id
         {SOURCE_JOINS}
         WHERE b.transaction_id IN (SELECT {ANCHOR} {matched}) {scope}"
    ))?;
    let rows = query.query_map(params_from_iter(&args), |r| {
        let leg = read_leg(r, 0)?;
        let excluded = is_transfer(&leg.category)
            && (!include_transfers
                || settings.excludes_as(leg.signed_amount, &r.get::<_, String>(11)?, r.get(12)?));
        Ok((
            leg,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, bool>(8)?,
            excluded,
            r.get::<_, bool>(9)?,
            r.get::<_, bool>(10)?,
        ))
    })?;
    let mut rates = currencies::PeriodRates::new(&out.sums.base_currency);
    for row in rows {
        let (leg, currency, id, included, excluded, manual, refund) = row?;
        out.source_rows += usize::from(!manual);
        // Связанный возврат участвует только через покупку и included_refunds.
        if refund {
            continue;
        }
        let part = trace.as_deref_mut().map(|trace| {
            let part = trace.entry(id.clone()).or_default();
            part.observe(&leg, manual, included, excluded, include_transfers);
            part
        });
        if !included || excluded {
            continue;
        }
        let mut signed_amount = leg.signed_amount;
        if signed_amount < 0 {
            if let Some(returned) = refunds.get(&(id, leg.account_id)) {
                signed_amount = (signed_amount + returned).min(0);
            }
        }
        let converted = rates.convert(conn, signed_amount, &currency, &leg.date)?;
        let Some(amount) = converted else {
            out.sums.record_day(&leg.date, false, None)?;
            if !out.sums.missing_rates.contains(&currency) {
                out.sums.missing_rates.push(currency);
            }
            if let Some(part) = part {
                part.sums.missing_rate = true;
            }
            continue;
        };
        out.counted_rows += usize::from(!manual);
        out.manual_rows += usize::from(manual);
        let before = (out.sums.income, out.sums.expense);
        if amount < 0 {
            let expense = amount.checked_neg().ok_or_else(sum_overflow)?;
            if let Some(categories) = &mut out.expense_by_category {
                let part = categories.entry(leg.category).or_default();
                *part = part.checked_add(expense).ok_or_else(sum_overflow)?;
            }
            out.sums.record_day(&leg.date, true, Some(expense))?;
            out.sums.expense = out
                .sums
                .expense
                .checked_sub(amount)
                .ok_or_else(sum_overflow)?;
        } else {
            out.sums.record_day(&leg.date, false, Some(amount))?;
            out.sums.income = out
                .sums
                .income
                .checked_add(amount)
                .ok_or_else(sum_overflow)?;
        }
        if let Some(part) = part {
            part.sums.income += out.sums.income - before.0;
            part.sums.expense += out.sums.expense - before.1;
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

    fn comparison_day(date: &str) -> ComparisonInput {
        ComparisonInput {
            from: Some(date.into()),
            to: Some(date.into()),
            account_id: None,
            without_transfers: false,
            counted: false,
        }
    }

    #[test]
    fn expense_categories_use_the_same_statement_side_as_journal_totals() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let a = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let b = accounts::create(c, &input("Резерв", "savings", "RUB", 0)).unwrap();
        batch(c, "batch");
        let transfer = add(c, &a, Some(&b), "transfer", 1005);
        save_leg(
            c,
            &transfer,
            &leg(&a, -1005, "Переводы", Some(true)),
            "batch",
        )
        .unwrap();
        let credit = BankLeg {
            date: "2026-12-02".into(),
            ..leg(&b, 1005, "Пополнение", Some(true))
        };
        save_leg(c, &transfer, &credit, "batch").unwrap();
        for (price, included) in [(150, true), (203, true), (999, false)] {
            let id = add(c, &a, None, "expense", price);
            save_leg(c, &id, &leg(&a, -price, "Моя еда", Some(included)), "batch").unwrap();
        }
        let scope = |name: &str| Filter {
            bank_mode: true,
            bank_category: Some(name.into()),
            ..Default::default()
        };
        for include in [false, true] {
            let sums = journal_sums(c, &Filter::default(), include, true).unwrap();
            let groups = sums.expense_by_category.unwrap();
            assert_eq!(groups["Моя еда"], 353);
            assert_eq!(groups.contains_key("Переводы"), include);
            assert_eq!(groups.values().sum::<i64>(), sums.sums.expense);
            for (name, value) in groups {
                let f = scope(&name);
                let by_group = journal_sums(c, &f, include, false).unwrap();
                assert_eq!(by_group.sums.expense, value);
                assert_eq!(by_group.sums.income, 0);
                assert!(by_group.expense_by_category.is_none());
                let rows = transactions::list(c, &f).unwrap();
                assert_eq!(rows.items.len(), if name == "Моя еда" { 3 } else { 1 });
            }
        }
        for filter in [
            Filter {
                account_id: Some(b),
                ..scope("Переводы")
            },
            Filter {
                date_to: Some("2026-12-01".into()),
                ..scope("Пополнение")
            },
        ] {
            assert_eq!(transactions::list(c, &filter).unwrap().total, 0);
            assert_eq!(sums(c, &filter, true).unwrap().sums.count, 0);
        }
    }

    #[test]
    fn comparison_tracks_both_transfer_sides_exclusions_and_actual_month_shares() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let a = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        let b = accounts::create(c, &input("Копилка", "savings", "RUB", 0)).unwrap();
        batch(c, "batch");
        let transfer = add(c, &a, Some(&b), "transfer", 5003);
        save_leg(
            c,
            &transfer,
            &leg(&a, -5003, "Переводы", Some(true)),
            "batch",
        )
        .unwrap();
        save_leg(
            c,
            &transfer,
            &leg(&b, 5003, "Переводы", Some(false)),
            "batch",
        )
        .unwrap();
        let person = add(c, &a, None, "income", 601);
        save_leg(c, &person, &leg(&a, 601, "Переводы", Some(true)), "batch").unwrap();
        let own = add(c, &a, None, "income", 203);
        transactions::set_unpaired_own_transfer(c, &own, true).unwrap();
        save_leg(c, &own, &leg(&a, 203, "Пополнение", Some(true)), "batch").unwrap();
        let unknown = add(c, &a, None, "expense", 314);
        save_leg(c, &unknown, &leg(&a, -314, "Покупка", None), "batch").unwrap();
        let cash = add(c, &a, None, "expense", 123);
        let skipped = add(c, &a, None, "expense", 420);
        save_leg(c, &skipped, &leg(&a, -420, "Покупка", Some(true)), "batch").unwrap();
        transactions::set_spending_excluded(c, &skipped, true).unwrap();
        let spread = add(c, &a, None, "expense", 101);
        save_leg(c, &spread, &leg(&a, -101, "Покупка", Some(true)), "batch").unwrap();
        transactions::set_spread(c, &spread, Some(3)).unwrap();
        let before = c.total_changes();
        for without in [false, true] {
            for counted in [false, true] {
                let result = compare(
                    db.conn_mut(),
                    ComparisonInput {
                        counted,
                        without_transfers: without,
                        ..comparison_day("2026-12-01")
                    },
                )
                .unwrap();
                let base_expense = if counted { 472 } else { 538 };
                let turnover = if without { 0 } else { 5003 };
                assert_eq!(
                    (result.regular.income, result.regular.expense),
                    (if without { 601 } else { 5807 }, base_expense + turnover)
                );
                assert_eq!(
                    (result.bank.income, result.bank.expense),
                    (if without { 203 } else { 804 }, 521 + turnover)
                );
                let reason = |id: &String| {
                    result
                        .rows
                        .iter()
                        .find(|r| r.ids.contains(id))
                        .map(|r| r.reason)
                };
                assert_eq!(reason(&spread).is_some(), counted);
                assert_eq!(reason(&person).is_some(), without);
                assert_eq!(reason(&transfer).is_some(), !without);
                assert!(reason(&cash).unwrap().contains("Нет строки выписки"));
                assert!(reason(&unknown).unwrap().contains("нет отметки"));
                assert!(reason(&skipped).unwrap().contains("исключена операция"));
            }
        }
        let dest = compare(
            db.conn_mut(),
            ComparisonInput {
                account_id: Some(b),
                ..comparison_day("2026-12-01")
            },
        )
        .unwrap();
        assert_eq!(
            (dest.regular.income, dest.regular.expense, dest.bank.income),
            (5003, 0, 0)
        );
        assert_eq!(dest.rows.len(), 1);
        assert_eq!(dest.rows[0].ids, [transfer]);
        assert_eq!(db.conn().total_changes(), before);
    }

    #[test]
    fn comparison_explains_rounding_even_when_the_difference_in_net_cash_is_zero() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Покупки", "debit", "RUB", 0)).unwrap();
        let reserve = accounts::create(c, &input("Копилка", "savings", "RUB", 0)).unwrap();
        batch(c, "batch");
        let purchase = add(c, &card, None, "expense", 991);
        save_leg(
            c,
            &purchase,
            &leg(&card, -991, "Покупка", Some(true)),
            "batch",
        )
        .unwrap();
        let transfer = add(c, &card, Some(&reserve), "transfer", 9);
        c.execute(
            "INSERT INTO tbank_roundings(source_key,purchase_id,transfer_id,amount,import_id)
             VALUES ('source',?1,?2,9,'batch')",
            params![purchase, transfer],
        )
        .unwrap();
        let result = compare(db.conn_mut(), comparison_day("2026-12-01")).unwrap();
        assert_eq!((result.regular.total, result.bank.total), (-991, -991));
        assert_eq!(result.rows.len(), 1);
        let row = &result.rows[0];
        assert_eq!(row.ids, [transfer]);
        assert_eq!(
            (
                row.regular_income,
                row.regular_expense,
                row.bank_income,
                row.bank_expense
            ),
            (9, 9, 0, 0)
        );
        assert!(row.reason.contains("Округление"));
    }

    #[test]
    fn comparison_explains_excluded_refund_credited_after_the_purchase_month() {
        use crate::refunds::{self, RefundInput};
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        batch(c, "batch");
        let purchase = add(c, &card, None, "expense", 10_000);
        c.execute(
            "UPDATE transactions SET date='2026-01-01' WHERE id=?1",
            [&purchase],
        )
        .unwrap();
        let refund = refunds::create(
            c,
            &RefundInput {
                of: purchase.clone(),
                date: "2026-02-01".into(),
                account_id: None,
                amount: 3_000,
                in_purchase_month: true,
                note: None,
            },
        )
        .unwrap();
        for (id, date, amount, included) in [
            (&purchase, "2026-01-01", -10_000, true),
            (&refund, "2026-02-01", 3_000, false),
        ] {
            let mut side = leg(&card, amount, "Покупка", Some(included));
            side.date = date.into();
            save_leg(c, id, &side, "batch").unwrap();
        }
        let january = || ComparisonInput {
            counted: true,
            to: Some("2026-01-31".into()),
            ..comparison_day("2026-01-01")
        };
        let result = compare(db.conn_mut(), january()).unwrap();
        assert_eq!(
            (result.regular.expense, result.bank.expense),
            (7_000, 10_000)
        );
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0].ids, [purchase, refund.clone()]);
        assert_eq!(
            result.rows[0].reason,
            "Возврат исключён из банковской аналитики"
        );

        // Личное решение важнее отметки банка и для зачисления вне периода.
        db.conn().execute(
            "INSERT INTO operation_inclusion(transaction_id,account_id,included) VALUES (?1,?2,1)",
            params![refund, card],
        ).unwrap();
        let confirmed = compare(db.conn_mut(), january()).unwrap();
        assert_eq!(
            (confirmed.regular.expense, confirmed.bank.expense),
            (7_000, 7_000)
        );
        assert!(confirmed.rows.is_empty());
    }

    #[test]
    fn comparison_keeps_receipt_and_later_refund_together_across_filters() {
        use crate::refunds::{self, RefundInput};
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Покупки", "debit", "RUB", 0)).unwrap();
        let other = accounts::create(c, &input("Запас", "debit", "RUB", 0)).unwrap();
        batch(c, "batch");
        let first = add(c, &card, None, "expense", 700);
        let second = add(c, &card, None, "expense", 300);
        c.execute(
            "UPDATE transactions SET split_id='receipt' WHERE id IN (?1,?2)",
            params![first, second],
        )
        .unwrap();
        save_leg(c, &first, &leg(&card, -1000, "Чек", Some(true)), "batch").unwrap();
        let refund = refunds::create(
            c,
            &RefundInput {
                of: second.clone(),
                date: "2026-12-05".into(),
                account_id: Some(other.clone()),
                amount: 211,
                in_purchase_month: false,
                note: None,
            },
        )
        .unwrap();
        for (day, account, expected) in [
            ("2026-12-01", Some(card), (1000, 789)),
            ("2026-12-05", Some(other), (-211, 0)),
        ] {
            let result = compare(
                db.conn_mut(),
                ComparisonInput {
                    account_id: account,
                    ..comparison_day(day)
                },
            )
            .unwrap();
            assert_eq!(result.rows.len(), 1);
            let row = &result.rows[0];
            assert_eq!((row.regular_expense, row.bank_expense), expected);
            assert_eq!(row.ids.len(), 3);
            for id in [&first, &second, &refund] {
                assert!(row.ids.contains(id));
            }
            assert!(row.reason.contains("возврат"));
        }
        let full = compare(
            db.conn_mut(),
            ComparisonInput {
                to: None,
                ..comparison_day("2026-12-01")
            },
        )
        .unwrap();
        assert_eq!((full.regular.expense, full.bank.expense), (789, 789));
        assert!(full.rows.is_empty());
    }

    #[test]
    fn comparison_rejects_mixed_currencies_and_marks_incomplete_rates_even_at_zero_delta() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Счёт", "debit", "USD", 0)).unwrap();
        batch(c, "batch");
        let purchase = add(c, &card, None, "expense", 125);
        save_leg(
            c,
            &purchase,
            &leg(&card, -125, "Покупка", Some(true)),
            "batch",
        )
        .unwrap();
        let day = || comparison_day("2026-12-01");
        let input = ComparisonInput {
            account_id: Some(card),
            ..day()
        };
        assert!(compare(db.conn_mut(), input)
            .unwrap_err()
            .to_string()
            .contains("валют"));
        let partial = compare(db.conn_mut(), day()).unwrap();
        assert_eq!(partial.regular.missing_rates, ["USD"]);
        assert_eq!(partial.bank.missing_rates, ["USD"]);
        assert_eq!(partial.rows[0].ids, [purchase]);
        assert!(partial.rows[0].reason.contains("курса"));
        currencies::set_rate(db.conn(), "2026-12-01", "USD", "RUB", "80").unwrap();
        let converted = compare(db.conn_mut(), day()).unwrap();
        assert_eq!(
            (converted.regular.expense, converted.bank.expense),
            (10000, 10000)
        );
        assert!(converted.rows.is_empty());
    }

    #[test]
    fn transfer_settings_apply_to_statement_sides_without_rewriting_the_journal() {
        use crate::{csv_import, settings};
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("operations.csv");
        std::fs::write(&path, concat!(
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Ваша категория;Описание;Учёт в аналитике\n",
            "Карта;01.12.2026;-1;RUB;Переводы;;Себе в другой банк;Да\n",
            "Карта;02.12.2026;-2;RUB;Переводы;;Себе в Озон;Да\n",
            "Карта;03.12.2026;-4;RUB;Переводы;;Ирина А.;Да\n",
            "Карта;04.12.2026;8;RUB;Переводы;;Себе из другого банка;Да\n",
            "Карта;05.12.2026;16;RUB;Переводы;;Илья Б.;Да\n",
            "Карта;06.12.2026;32;RUB;Переводы;;Пополнение через банк;Да\n",
            "Карта;07.12.2026;-64;RUB;Переводы;Работа;Михаил В.;Да\n",
            "Карта;08.12.2026;-128;RUB;Переводы;;Перевод юридическому лицу;Да\n",
            "Карта;09.12.2026;-256;RUB;Переводы;;Ирина А.;Нет\n",
        )).unwrap();
        let saved = csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        assert_eq!(saved.added, 9);
        let c = db.conn();
        let filter = Filter {
            bank_mode: true,
            ..Default::default()
        };
        let initial = sums(c, &filter, true).unwrap().sums;
        assert_eq!((initial.expense, initial.income), (19900, 5600));
        let before = accounts::list(c, false).unwrap()[0].balance;
        let ordinary = transactions::sum_filter(c, &Filter::default()).unwrap();
        let key = "bank_transfer_settings";
        assert!(settings::set(c, key, "{}").is_err());
        // Редактирование подписи в журнале не меняет исходный тип перевода.
        c.execute(
            "UPDATE transactions SET payee='Новое имя' WHERE amount=400",
            [],
        )
        .unwrap();
        for mask in 0..32_i64 {
            let value = serde_json::json!({
                "toOwnBank": mask & 1 != 0,
                "toMarketplace": mask & 2 != 0,
                "toPeople": mask & 4 != 0,
                "fromOwnBank": mask & 8 != 0,
                "fromPeople": mask & 16 != 0,
            });
            settings::set(c, key, &value.to_string()).unwrap();
            let bank = sums(c, &filter, true).unwrap();
            assert_eq!(bank.source_rows, 9);
            assert_eq!(bank.sums.expense, (192 + (mask & 7)) * 100);
            assert_eq!(bank.sums.income, (32 + (mask & 24)) * 100);
            let hidden = sums(c, &filter, false).unwrap().sums;
            assert_eq!((hidden.expense, hidden.income), (6400, 0));
            let page = transactions::list(c, &filter).unwrap();
            assert_eq!(page.items.len(), 9);
            let person = page.items.iter().find(|t| t.amount == 400).unwrap();
            let side = &person.bank_legs.as_ref().unwrap()[0];
            assert_eq!(side.excluded_by_transfer_settings, mask & 4 == 0);
            assert!(side.effective_included);
            let selected = Filter {
                payment_ids: Some(vec![person.id.clone()]),
                ..filter.clone()
            };
            assert_eq!(
                sums(c, &selected, true).unwrap().sums.expense,
                (mask & 4) * 100
            );
        }
        assert_eq!(accounts::list(c, false).unwrap()[0].balance, before);
        let after = transactions::sum_filter(c, &Filter::default()).unwrap();
        assert_eq!(
            (after.income, after.expense),
            (ordinary.income, ordinary.expense)
        );
        assert_eq!(csv_import::preview(c, &path, None).unwrap().duplicates, 9);
    }

    #[test]
    fn linked_transfer_uses_original_name_for_totals_and_journal() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        batch(c, "statement");
        let keys = [
            format!("{}Ирина А.", import_log::RAW_LINK_PREFIX),
            format!(
                "{}key\u{1f}Ирина А.",
                crate::csv_import::profiles::SOURCE_KEY_PREFIX
            ),
        ];
        for (i, key) in keys.iter().enumerate() {
            let amount = 100 * (i as i64 + 1);
            let id = add(c, &card, None, "expense", amount);
            c.execute(
                "INSERT INTO import_links
                 (transaction_id, account_id, import_id, kind, bank_date, bank_amount, bank_payee, auto)
                 VALUES (?1, ?2, 'statement', 'expense', '2026-12-01', ?3, ?4, 0)",
                params![id, card, amount, key],
            ).unwrap();
            save_leg(
                c,
                &id,
                &leg(&card, -amount, "Переводы", Some(true)),
                "statement",
            )
            .unwrap();
        }
        let filter = Filter {
            bank_mode: true,
            ..Default::default()
        };
        assert_eq!(sums(c, &filter, true).unwrap().sums.expense, 300);
        crate::settings::set(c, "bank_transfer_settings",
            r#"{"toOwnBank":true,"toMarketplace":true,"toPeople":false,"fromOwnBank":true,"fromPeople":true}"#,
        ).unwrap();
        assert_eq!(sums(c, &filter, true).unwrap().sums.expense, 0);
        let page = transactions::list(c, &filter).unwrap();
        assert_eq!(page.items.len(), 2);
        for item in page.items {
            assert!(item.bank_legs.unwrap()[0].excluded_by_transfer_settings);
        }
    }

    #[test]
    fn confirmed_refunds_reduce_selected_purchase_at_purchase_rate_and_keep_credit_dates() {
        use crate::refunds::{self, RefundInput};
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let a = accounts::create(c, &input("Учебная карта", "debit", "USD", 0)).unwrap();
        let b = accounts::create(c, &input("Учебный резерв", "savings", "USD", 0)).unwrap();
        batch(c, "statement");
        let purchase = add(c, &a, None, "expense", 4200);
        save_leg(
            c,
            &purchase,
            &BankLeg {
                date: "2026-12-02".into(),
                ..leg(&a, -4200, "Учебная покупка", Some(true))
            },
            "statement",
        )
        .unwrap();
        let refund = |amount| {
            refunds::create(
                c,
                &RefundInput {
                    of: purchase.clone(),
                    date: "2026-12-10".into(),
                    account_id: Some(b.clone()),
                    amount,
                    in_purchase_month: false,
                    note: None,
                },
            )
            .unwrap()
        };
        let confirmed = refund(300);
        let uncertain = refund(200);
        let manual = refund(100);
        for (id, amount, included) in [(&confirmed, 300, true), (&uncertain, 200, false)] {
            let credit = BankLeg {
                date: "2026-12-10".into(),
                ..leg(&b, amount, "Возвраты", Some(included))
            };
            save_leg(c, id, &credit, "statement").unwrap();
        }
        currencies::set_rate(c, "2026-12-02", "USD", "RUB", "80").unwrap();
        currencies::set_rate(c, "2026-12-10", "USD", "RUB", "90").unwrap();
        let day = |d: &str| Filter {
            bank_mode: true,
            date_from: Some(d.into()),
            date_to: Some(d.into()),
            ..Default::default()
        };
        let buy_day = day("2026-12-02");
        let credit_day = day("2026-12-10");
        let totals = |f: &Filter, transfers| {
            let result = sums(c, f, transfers).unwrap().sums;
            (result.income, result.expense)
        };
        for transfers in [false, true] {
            assert_eq!(totals(&buy_day, transfers), (0, 3800 * 80));
            assert_eq!(totals(&credit_day, transfers), (0, 0));
            let filtered = Filter {
                bank_category: Some("Учебная покупка".into()),
                ..buy_day.clone()
            };
            let by_cat = journal_sums(c, &filtered, transfers, true).unwrap();
            assert_eq!(
                by_cat.expense_by_category.unwrap()["Учебная покупка"],
                3800 * 80
            );
            assert_eq!(by_cat.sums.expense, 3800 * 80);
            assert_eq!(
                transactions::list(c, &filtered).unwrap().items[0].id,
                purchase
            );
            let sums = journal_sums(c, &Filter::default(), transfers, true)
                .unwrap()
                .sums;
            let daily = sums.daily.unwrap();
            assert_eq!(daily["2026-12-02"].total, -3800 * 80);
            assert_eq!(daily["2026-12-02"].expense, 3800 * 80);
            assert_eq!(daily.values().map(|d| d.expense).sum::<i64>(), sums.expense);
            assert_eq!(daily.get("2026-12-10").map_or(0, |d| d.total), 0);
            assert_eq!(daily.values().map(|d| d.total).sum::<i64>(), sums.total);
        }
        let rows = transactions::list(c, &credit_day).unwrap().items;
        assert_eq!(rows.len(), 3);
        for row in rows {
            assert_eq!(row.date, "2026-12-10");
            let leg = &row.bank_legs.as_ref().unwrap()[0];
            assert_eq!(leg.refund_purchase_date.as_deref(), Some("2026-12-02"));
            assert_eq!(leg.refund_purchase_included, Some(true));
            assert_eq!(leg.effective_included, row.id != uncertain);
            assert_eq!(leg.is_manual, row.id == manual);
        }
        let selected = |id: &str| Filter {
            payment_ids: Some(vec![id.into()]),
            ..Default::default()
        };
        assert_eq!(totals(&selected(&purchase), true), (0, 3800 * 80));
        assert_eq!(totals(&selected(&confirmed), true), (0, 0));
        let account = |id: &str| Filter {
            account_id: Some(id.into()),
            ..Default::default()
        };
        assert_eq!(totals(&account(&a), true), (0, 3800));
        assert_eq!(totals(&account(&b), true), (0, 0));
        c.execute(
            "INSERT INTO operation_inclusion(transaction_id,account_id,included) VALUES (?1,?2,1)",
            params![uncertain, b],
        )
        .unwrap();
        assert_eq!(totals(&buy_day, true), (0, 3600 * 80));
        c.execute(
            "INSERT INTO operation_inclusion(transaction_id,account_id,included) VALUES (?1,?2,0)",
            params![purchase, a],
        )
        .unwrap();
        assert_eq!(totals(&Filter::default(), true), (0, 0));
        let excluded = transactions::list(c, &credit_day).unwrap();
        assert!(excluded
            .items
            .iter()
            .all(|t| t.bank_legs.as_ref().unwrap()[0].refund_purchase_included == Some(false)));
        assert_eq!(accounts::balance(c, &a, None).unwrap(), -4200);
        assert_eq!(accounts::balance(c, &b, Some("2026-12-01")).unwrap(), 0);
        assert_eq!(accounts::balance(c, &b, Some("2026-12-10")).unwrap(), 600);
        // После правки счёта в журнале оригинальное списание остаётся на стороне выписки.
        let category = transactions::get(c, &purchase).unwrap().category_id;
        transactions::update(
            c,
            &purchase,
            &TxnInput {
                kind: "expense".into(),
                date: "2026-12-01".into(),
                account_id: b.clone(),
                amount: 4200,
                category_id: category,
                payee: None,
                note: None,
                to_account_id: None,
                to_amount: None,
            },
        )
        .unwrap();
        c.execute(
            "DELETE FROM operation_inclusion WHERE transaction_id=?1",
            [&purchase],
        )
        .unwrap();
        assert_eq!(totals(&account(&a), true), (0, 3600));
        assert_eq!(totals(&account(&b), true), (0, 0));

        // После удаления покупки исходная связь очищается. Выписка учитывает
        // оставшиеся зачисления с их банковской отметкой или ручным выбором.
        transactions::delete(c, &purchase).unwrap();
        assert_eq!(totals(&credit_day, true), (500 * 90, 0));
        assert_eq!(totals(&buy_day, true), (0, 0));
        let rows = transactions::list(c, &credit_day).unwrap().items;
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.refund && r.refund_of.is_none()));
        assert_eq!(accounts::balance(c, &b, None).unwrap(), 600);
        let normal = transactions::sum_ids(c, &[confirmed, uncertain, manual]).unwrap();
        assert_eq!((normal.income, normal.expense), (0, -600 * 90));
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
        // Корректировки каждой части относятся к одной банковской покупке.
        // После правки чека в журнале фактическое списание банка всё ещё 250.
        for (i, part) in transactions::list(c, &filter)
            .unwrap()
            .items
            .iter()
            .enumerate()
        {
            crate::refunds::create(
                c,
                &crate::refunds::RefundInput {
                    of: part.id.clone(),
                    date: "2026-12-10".into(),
                    account_id: None,
                    amount: part.amount,
                    in_purchase_month: false,
                    note: None,
                },
            )
            .unwrap();
            let result = sums(c, &filter, true).unwrap().sums;
            assert_eq!(
                (result.income, result.expense),
                (0, if i == 0 { 100 } else { 0 })
            );
        }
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
