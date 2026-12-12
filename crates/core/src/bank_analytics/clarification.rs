//! Неизвестный владелец второй карты. Решение относится к конкретной строке,
//! не меняет сторону выписки и никогда не создаёт вторую проводку.
use super::{is_transfer, source_payee_sql, TransferSettings, INCLUDED, SOURCE_JOINS};
use crate::{error::invalid, time, Error, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod rules;
pub(crate) use rules::plan_import;
pub use rules::{
    change_rule, list_rules, save_choice, similar, ChoiceInput, Selection, TransferRule,
};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    pub from: Option<String>,
    pub to: Option<String>,
    pub account_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub import_id: Option<String>,
    pub id: String,
    pub date: String,
    pub source_stamp: Option<String>,
    pub account_id: String,
    pub payee: String,
    pub category: String,
    pub amount: i64,
    pub currency_code: String,
    pub decision: Option<bool>,
    pub decision_source: Option<&'static str>,
    pub rule: Option<TransferRule>,
    pub can_remember: bool,
    pub ask_only: bool,
    pub revision: String,
    pub bank_if_own: bool,
    pub bank_if_unknown: bool,
    pub bank_if_person: bool,
    pub regular_if_person: bool,
    pub bank_transfer: bool,
}

// Признак канала оплаты не доказывает, что деньги пришли от другого человека.
// Не задаём этот вопрос для всех безымянных покупок или именных переводов.
fn ambiguous(payee: &str, income: bool, transfer: bool) -> bool {
    let text = payee.trim().to_lowercase().replace('ё', "е");
    (income && (text.starts_with("пополнение через ") || text.starts_with("пополнение по сбп")))
        || (transfer
            && (text == "перевод"
                || [
                    "сбп",
                    "перевод по сбп",
                    "перевод через сбп",
                    "перевод с карты",
                    "перевод на карту",
                    "перевод по номеру телефона",
                ]
                .into_iter()
                .any(|prefix| {
                    text.strip_prefix(prefix)
                        .is_some_and(|tail| tail.is_empty() || tail.starts_with(' '))
                })))
}

fn candidates(conn: &Connection, scope: &Scope, id: Option<&str>) -> Result<Vec<Candidate>> {
    for date in [&scope.from, &scope.to].into_iter().flatten() {
        time::check_date(date)?;
    }
    if matches!((&scope.from, &scope.to), (Some(a), Some(b)) if a > b) {
        return invalid("Проверьте начало и конец периода.");
    }
    let settings = TransferSettings::load(conn)?;
    let payee = source_payee_sql();
    let raw = format!(
        "COALESCE({}, {})",
        crate::bank_import::original_payee_sql("l.bank_payee"),
        crate::bank_import::original_payee_sql("k.bank_payee")
    );
    let mut statement = conn.prepare_cached(&format!(
        "SELECT t.id, t.date, t.account_id, {payee}, b.signed_amount, a.currency_code,
                CASE WHEN decision.transaction_id IS NOT NULL THEN t.unpaired_own_transfer END,
                b.category, {INCLUDED}, t.id NOT IN (SELECT id FROM analytics_excluded_transactions),
                t.updated_at, b.revision, b.source_stamp, decision.by_rule,
                {raw} IS NOT NULL, rule.id, rule.revision, rule.own, coalesce(l.import_id,t.import_id)
         FROM transactions t JOIN accounts a ON a.id=t.account_id
         JOIN bank_analytics_legs b ON b.transaction_id=t.id AND b.account_id=t.account_id
         {SOURCE_JOINS}
         LEFT JOIN transfer_rules rule ON rule.account_id=t.account_id AND rule.currency_code=a.currency_code
            AND rule.income=(b.signed_amount > 0) AND rule.category=b.category AND rule.payee={raw}
         WHERE (?1 IS NULL OR t.date>=?1) AND (?2 IS NULL OR t.date<=?2)
           AND (?3 IS NULL OR t.account_id=?3) AND (?4 IS NULL OR t.id=?4)
           AND t.status='cleared' AND t.type IN ('income','expense') AND NOT b.is_manual
           AND b.bank_date=t.date AND b.signed_amount=CASE t.type WHEN 'income' THEN t.amount ELSE -t.amount END
           AND t.debt_id IS NULL AND NOT t.refund AND t.split_id IS NULL AND t.spread_months IS NULL
           AND (NOT t.unpaired_own_transfer OR decision.transaction_id IS NOT NULL)
           AND NOT EXISTS (SELECT 1 FROM transactions r WHERE r.refund_of=t.id)
           AND NOT EXISTS (SELECT 1 FROM tbank_roundings x WHERE x.purchase_id=t.id)
         ORDER BY t.date DESC,b.source_stamp DESC,t.id"
    ))?;
    let mut rows = statement.query(params![scope.from, scope.to, scope.account_id, id])?;
    let mut out = vec![];
    while let Some(row) = rows.next()? {
        let payee: String = row.get(3)?;
        let amount: i64 = row.get(4)?;
        let category = row.get::<_, String>(7)?;
        let bank_transfer = is_transfer(&category);
        if !ambiguous(&payee, amount > 0, bank_transfer) {
            continue;
        }
        let included: bool = row.get(8)?;
        let applies =
            |own| included && (!bank_transfer || !settings.excludes_as(amount, &payee, Some(own)));
        let can_remember = row.get::<_, bool>(14)?;
        let mut item = Candidate {
            import_id: row.get(18)?,
            id: row.get(0)?,
            date: row.get(1)?,
            source_stamp: row.get(12)?,
            account_id: row.get(2)?,
            bank_if_own: applies(true),
            bank_if_unknown: included
                && (!bank_transfer || !settings.excludes_as(amount, &payee, None)),
            bank_if_person: applies(false),
            regular_if_person: row.get(9)?,
            bank_transfer,
            can_remember,
            ask_only: !can_remember || rules::ask_only(&payee, &category, amount > 0),
            category,
            payee,
            amount,
            currency_code: row.get(5)?,
            decision: row.get(6)?,
            decision_source: row.get::<_, Option<bool>>(13)?.map(|by_rule| {
                if by_rule {
                    "rule"
                } else {
                    "manual"
                }
            }),
            rule: None,
            revision: String::new(),
        };
        if let Some(id) = row.get(15)? {
            item.rule = Some(TransferRule {
                id,
                revision: row.get(16)?,
                own: row.get(17)?,
                account_id: item.account_id.clone(),
                currency_code: item.currency_code.clone(),
                payee: item.payee.clone(),
                category: item.category.clone(),
                income: amount > 0,
                ask_only: item.ask_only,
            });
        }
        let data = serde_json::to_vec(&(&item, row.get::<_, String>(10)?, row.get::<_, i64>(11)?))
            .map_err(|_| Error::Validation("Не удалось проверить перевод.".into()))?;
        item.revision = format!("{:x}", Sha256::digest(data));
        out.push(item);
    }
    Ok(out)
}

pub fn list(conn: &mut Connection, scope: Scope) -> Result<Vec<Candidate>> {
    let tx = conn.transaction()?;
    let items = candidates(&tx, &scope, None)?;
    tx.commit()?;
    Ok(items)
}

fn remember(conn: &Connection, item: &Candidate) -> Result<()> {
    conn.execute(
        "INSERT INTO transfer_decisions(transaction_id,account_id) VALUES(?1,?2)
         ON CONFLICT(transaction_id) DO UPDATE SET by_rule=0 WHERE by_rule=1",
        params![item.id, item.account_id],
    )?;
    Ok(())
}

/// Из журнала можно уточнить владельца даже после изменения даты или суммы.
/// Если ответ уже записан, достаточно поменять признак в самой операции.
pub(crate) fn remember_if_ambiguous(conn: &Connection, id: &str) -> Result<()> {
    if let [item] = candidates(conn, &Scope::default(), Some(id))?.as_slice() {
        remember(conn, item)?;
    } else {
        conn.execute(
            "UPDATE transfer_decisions SET by_rule=0 WHERE transaction_id=?1 AND by_rule=1",
            [id],
        )?;
    }
    Ok(())
}

fn current(conn: &Connection, id: &str, expected: &str) -> Result<Candidate> {
    let mut found = candidates(conn, &Scope::default(), Some(id))?;
    let Some(item) = found.pop() else {
        return invalid("Перевод изменился или больше не требует уточнения. Обновите список.");
    };
    if !found.is_empty() || expected != item.revision {
        return invalid("Данные перевода изменились. Обновите список и проверьте сумму.");
    }
    Ok(item)
}

fn save(conn: &Connection, item: &Candidate, own: Option<bool>) -> Result<()> {
    if item.decision == own {
        return Ok(());
    }
    crate::transactions::set_own_flag(conn, &item.id, own.unwrap_or(false))?;
    if own.is_some() {
        remember(conn, item)?;
    } else {
        conn.execute(
            "DELETE FROM transfer_decisions WHERE transaction_id=?1",
            [&item.id],
        )?;
    }
    Ok(())
}

pub fn apply(conn: &mut Connection, id: &str, revision: &str, own: Option<bool>) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let item = current(&tx, id, revision)?;
    save(&tx, &item, own)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accounts, bank_analytics, categories, csv_import, settings, storage::Storage, transactions,
        undo,
    };
    use std::path::Path;

    fn setup(path: &Path) -> Storage {
        std::fs::write(path, concat!(
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n",
            "Карта;01.01.2026;100;RUB;Переводы;Пополнение через банк;Да\n",
            "Карта;01.01.2026;100;RUB;Переводы;Пополнение через банк;Да\n",
            "Карта;02.01.2026;-35;RUB;Переводы;Перевод по СБП;Да\n",
            "Карта;02.01.2026;20;RUB;Переводы;Себе из другого банка;Да\n",
            "Карта;03.01.2026;50;RUB;Переводы;Антон Б.;Да\n",
            "Карта;03.01.2026;70;RUB;Пополнения;Пополнение через банк;Нет\n",
            "Карта;03.01.2026;-12;RUB;Продукты;СБП;Да\n",
        )).unwrap();
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        assert_eq!(
            csv_import::import(db.conn_mut(), path, false, None)
                .unwrap()
                .added,
            7
        );
        db
    }

    #[test]
    fn journal_and_question_use_same_switch_for_ambiguous_credits() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = setup(&dir.path().join("test.csv"));
        settings::set(db.conn(),"bank_transfer_settings",r#"{"toOwnBank":true,"toMarketplace":true,"toPeople":true,"fromOwnBank":false,"fromPeople":true}"#).unwrap();
        let items = list(
            db.conn_mut(),
            Scope {
                to: Some("2026-01-01".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let bank_income = |db: &Storage| {
            bank_analytics::sums(db.conn(), &Default::default(), true)
                .unwrap()
                .sums
                .income
        };
        let before = bank_income(&db);
        transactions::set_unpaired_own_transfer(db.conn(), &items[0].id, true).unwrap();
        assert_eq!(bank_income(&db), before - 10_000);
        apply(db.conn_mut(), &items[1].id, &items[1].revision, Some(true)).unwrap();
        assert_eq!(bank_income(&db), before - 20_000);
        let reviewed = list(db.conn_mut(), Scope::default()).unwrap();
        assert_eq!(
            reviewed.iter().filter(|r| r.decision == Some(true)).count(),
            2
        );
    }

    #[test]
    fn edited_statement_row_can_still_be_counted_from_journal_and_undone() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = setup(&dir.path().join("test.csv"));
        let item = list(db.conn_mut(), Scope::default())
            .unwrap()
            .pop()
            .unwrap();
        apply(db.conn_mut(), &item.id, &item.revision, Some(true)).unwrap();
        transactions::move_to(db.conn(), &item.id, "2026-01-05").unwrap();
        db.conn()
            .execute(
                "UPDATE transactions SET amount=amount+200 WHERE id=?1",
                [&item.id],
            )
            .unwrap();
        let before = transactions::sum_filter(db.conn(), &Default::default())
            .unwrap()
            .income;
        let mut journal = undo::Journal::default();
        journal
            .record(db.conn_mut(), "Учесть доход", |c| {
                transactions::set_unpaired_own_transfer(c, &item.id, false)
            })
            .unwrap();
        let income = || {
            transactions::sum_filter(db.conn(), &Default::default())
                .unwrap()
                .income
        };
        assert_eq!(income(), before + item.amount + 200);
        journal.undo(db.conn()).unwrap();
        assert_eq!(income(), before);
        journal.redo(db.conn()).unwrap();
        assert_eq!(income(), before + item.amount + 200);
    }

    #[test]
    fn same_day_transfers_have_distinct_statement_times() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("time.csv");
        std::fs::write(&path, concat!(
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n",
            "Карта;01.01.2026 10:00:00;100;RUB;Переводы;Пополнение через банк;Да\n",
            "Карта;01.01.2026 18:00:00;100;RUB;Переводы;Пополнение через банк;Да\n",
        )).unwrap();
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        let items = list(db.conn_mut(), Scope::default()).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0].source_stamp.as_deref(),
            Some("2026-01-01T18:00:00")
        );
        assert_eq!(
            items[1].source_stamp.as_deref(),
            Some("2026-01-01T10:00:00")
        );
    }

    #[test]
    fn clarify_one_of_two_identical_credits_without_changing_cash_or_reimport() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.csv");
        let mut db = setup(&path);
        let balance = |db: &Storage| accounts::list(db.conn(), false).unwrap()[0].balance;
        let initial = balance(&db);
        let ordinary = |db: &Storage| {
            transactions::sum_filter(db.conn(), &Default::default())
                .unwrap()
                .income
        };
        let before = ordinary(&db);
        let pending = |db: &mut Storage| {
            list(
                db.conn_mut(),
                Scope {
                    to: Some("2026-01-01".into()),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let items = pending(&mut db);
        assert_eq!(items.len(), 2);
        let item = &items[0];
        let mut journal = undo::Journal::default();
        journal
            .record(db.conn_mut(), "Решение", |c| {
                apply(c, &item.id, &item.revision, Some(true))
            })
            .unwrap();
        assert_eq!(
            pending(&mut db)
                .iter()
                .filter(|v| v.decision == Some(true))
                .count(),
            1
        );
        assert_eq!(ordinary(&db), before - 10_000);
        assert!(apply(db.conn_mut(), &item.id, &item.revision, Some(false)).is_err());
        assert_eq!(balance(&db), initial);
        journal.undo(db.conn()).unwrap();
        assert_eq!(ordinary(&db), before);
        assert!(pending(&mut db).iter().all(|v| v.decision.is_none()));
        journal.redo(db.conn()).unwrap();
        let changes = db.conn().total_changes();
        let repeated = csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        assert_eq!(repeated.added, 0);
        assert_eq!(db.conn().total_changes(), changes);
        assert_eq!(ordinary(&db), before - 10_000);
        assert_eq!(balance(&db), initial);
        transactions::set_unpaired_own_transfer(db.conn(), &item.id, false).unwrap();
        assert_eq!(ordinary(&db), before);
        let updated = pending(&mut db)
            .into_iter()
            .find(|r| r.id == item.id)
            .unwrap();
        assert_eq!(updated.decision, Some(false));
        apply(db.conn_mut(), &updated.id, &updated.revision, None).unwrap();
        assert!(pending(&mut db).iter().all(|v| v.decision.is_none()));
    }

    #[test]
    fn bank_settings_respect_owner_only_for_transfers_and_keep_source_flags() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = setup(&dir.path().join("test.csv"));
        let rows = |db: &mut Storage| list(db.conn_mut(), Scope::default()).unwrap();
        let old = rows(&mut db);
        assert_eq!(old.len(), 4);
        settings::set(db.conn(),"bank_transfer_settings",r#"{"toOwnBank":true,"toMarketplace":true,"toPeople":false,"fromOwnBank":false,"fromPeople":true}"#).unwrap();
        let bank = |db: &Storage, included| {
            bank_analytics::sums(db.conn(), &Default::default(), included)
                .unwrap()
                .sums
        };
        let before = bank(&db, true);
        let hidden = bank(&db, false);
        let old = old.iter().find(|i| i.amount < 0).unwrap();
        assert!(apply(db.conn_mut(), &old.id, &old.revision, Some(false)).is_err());
        for item in rows(&mut db) {
            if !item.bank_transfer {
                assert!(!item.bank_if_own && !item.bank_if_person);
            }
            apply(
                db.conn_mut(),
                &item.id,
                &item.revision,
                Some(item.amount > 0),
            )
            .unwrap();
        }
        assert_eq!(bank(&db, true).income, before.income - 20_000);
        assert_eq!(bank(&db, true).expense, before.expense - 3_500);
        assert_eq!(bank(&db, false).total, hidden.total);
        assert!(rows(&mut db).iter().all(|i| i.decision.is_some()));
    }
}
