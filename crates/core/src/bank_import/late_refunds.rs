//! Покупка поступила с более поздней загрузкой, чем возврат по ней.
//! Сохраняем дату, счёт, ключ строки и партию зачисления.

use rusqlite::{params, Connection};

/// В старых выписках известны фактические стороны операций и имя до правил.
/// Ручные записи и переводы не участвуют даже при совпадении суммы.
pub(crate) fn repair_legacy(conn: &Connection) -> rusqlite::Result<()> {
    let mut query = conn.prepare(
        "SELECT t.id, b.category, t.payee
         FROM transactions t JOIN import_batches i ON i.id=t.import_id AND i.bank='Т-Банк'
         JOIN import_keys k ON k.transaction_id=t.id AND k.kind='income' AND k.bank_payee=t.payee
         JOIN bank_legs b ON b.transaction_id=t.id AND b.account_id=t.account_id
         WHERE t.type='income' AND NOT t.refund AND NOT t.unpaired_own_transfer
           AND t.created_at=t.updated_at AND t.payee<>'' AND b.category<>''
           AND NOT EXISTS (SELECT 1 FROM txn_history h WHERE h.txn_id=t.id)",
    )?;
    let rows = query.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (id, category, name) = row?;
        if !super::transfer_category(&category)
            && super::broker_label(&category).is_none()
            && super::broker_label(&name).is_none()
            && super::own::external(&name.to_lowercase().replace('ё', "е"), true).is_none()
        {
            remember(conn, &id)?;
        }
    }
    reconcile(conn, None)?;
    Ok(())
}

pub(crate) fn remember(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO statement_refund_credits(credit_id, income_category_id)
         SELECT id, category_id FROM transactions
         WHERE id=?1 AND type='income' AND payee<>'' AND NOT refund AND NOT unpaired_own_transfer
           AND import_id IS NOT NULL AND created_at=updated_at",
        [id],
    )?;
    Ok(())
}

/// Критерии одни для предпросмотра, загрузки и подтверждения.
pub(crate) struct Source<'a> {
    pub account: &'a str,
    pub payee: &'a str,
    pub amount: i64,
    pub date: &'a str,
    pub stamp: Option<&'a str>,
    pub category: &'a str,
}

#[derive(serde::Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Purchase {
    pub id: String,
    pub date: String,
    pub source_stamp: Option<String>,
    pub amount: i64,
    pub remaining: i64,
    #[serde(skip)]
    batch: String,
}

#[derive(serde::Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub import_id: String,
    pub credit_id: String,
    pub account: String,
    pub currency_code: String,
    pub payee: String,
    pub date: String,
    pub amount: i64,
    pub purchases: Vec<Purchase>,
}

struct Credit {
    choice: Choice,
    account_id: String,
    stamp: Option<String>,
    category: String,
    batch: String,
    linked: bool,
}

fn credits(conn: &Connection, decision: &str) -> rusqlite::Result<Vec<Credit>> {
    let mut statement = conn.prepare(
        "SELECT r.id, r.account_id, k.bank_payee, r.amount, r.date, b.source_stamp, b.category,
                r.import_id, a.name, a.currency_code, r.refund
         FROM statement_refund_credits s
         JOIN transactions r ON r.id=s.credit_id
         JOIN accounts a ON a.id=r.account_id
         JOIN bank_legs b ON b.transaction_id=r.id AND b.account_id=r.account_id
              AND b.bank_date=r.date AND b.signed_amount=r.amount
         JOIN import_keys k ON k.transaction_id=r.id AND k.kind='income' AND k.bank_payee<>''
              AND k.bank_amount=r.amount AND k.account_id=r.account_id AND k.bank_date=r.date
         WHERE s.decision=?1 AND r.type='income' AND r.status='cleared'
           AND ((NOT r.refund AND s.purchase_id IS NULL AND r.category_id=s.income_category_id
                 AND NOT r.spending_excluded) OR (r.refund AND r.refund_of=s.purchase_id))
           AND NOT r.unpaired_own_transfer AND r.import_id IS NOT NULL
           AND r.debt_id IS NULL AND r.event_id IS NULL AND r.recurring_rule_id IS NULL
           AND r.count_date IS NULL AND r.note IS NULL AND r.updated_at=r.created_at
           AND r.split_id IS NULL AND b.category<>''
           AND NOT EXISTS (SELECT 1 FROM import_links l WHERE l.transaction_id=r.id)
         ORDER BY r.date DESC, b.source_stamp DESC, r.id",
    )?;
    let rows = statement.query_map([decision], |r| {
        Ok(Credit {
            choice: Choice {
                import_id: r.get(7)?,
                credit_id: r.get(0)?,
                account: r.get(8)?,
                currency_code: r.get(9)?,
                payee: r.get(2)?,
                date: r.get(4)?,
                amount: r.get(3)?,
                purchases: vec![],
            },
            account_id: r.get(1)?,
            stamp: r.get(5)?,
            category: r.get(6)?,
            batch: r.get(7)?,
            linked: r.get(10)?,
        })
    })?;
    rows.collect()
}

impl Credit {
    fn candidates(&self, conn: &Connection) -> rusqlite::Result<Vec<Purchase>> {
        Source {
            account: &self.account_id,
            payee: &self.choice.payee,
            amount: self.choice.amount,
            date: &self.choice.date,
            stamp: self.stamp.as_deref(),
            category: &self.category,
        }
        .purchases(conn, &self.choice.credit_id)
    }
}

// У ручной покупки нет import_id. Её подтверждает первая выписка с этой
// стороной операции. Уточнение аналитики в новом файле не меняет партию.
const PURCHASE_BATCH: &str = "coalesce(p.import_id, (SELECT v.import_id
    FROM bank_leg_versions v WHERE v.transaction_id=p.id AND v.account_id=p.account_id
    ORDER BY v.revision LIMIT 1))";

impl Source<'_> {
    pub(crate) fn purchases(
        &self,
        conn: &Connection,
        except: &str,
    ) -> rusqlite::Result<Vec<Purchase>> {
        let linked_name = super::original_payee_sql("l.bank_payee");
        let mut find = conn.prepare_cached(&format!(
            "WITH sources AS (
                SELECT transaction_id,bank_date,bank_amount FROM import_keys
                WHERE account_id=?1 AND bank_payee=?2 AND kind='expense' AND bank_date<=?4
                UNION ALL
                SELECT m.id,coalesce(l.bank_date,m.date),coalesce(l.bank_amount,m.amount)
                FROM transactions m
                LEFT JOIN import_links l ON l.transaction_id=m.id AND l.account_id=m.account_id
                WHERE m.import_id IS NULL AND m.account_id=?1 AND m.type='expense'
                  AND ((l.kind='expense' AND {linked_name}=?2)
                    OR (l.transaction_id IS NULL AND m.payee=?2))
             )
             SELECT p.id,b.bank_date,b.source_stamp,p.amount,i.id,
                    p.amount-coalesce((SELECT sum(t.amount) FROM transactions t
                      WHERE t.refund_of=p.id AND t.id<>?7),0) AS remaining
             FROM sources k
             JOIN transactions p ON p.id=k.transaction_id AND p.account_id=?1 AND p.amount=k.bank_amount
                  AND (p.import_id IS NULL OR p.date=k.bank_date)
             JOIN import_batches i ON i.id={PURCHASE_BATCH} AND i.bank='Т-Банк'
             JOIN bank_legs b ON b.transaction_id=p.id AND b.account_id=p.account_id
                  AND b.bank_date=k.bank_date AND b.signed_amount=-p.amount AND b.category=?6
             WHERE p.date<=?4 AND b.bank_date<=?4
               AND (?5 IS NULL OR b.source_stamp IS NULL OR b.source_stamp<=?5)
               AND p.type='expense' AND p.status='cleared' AND NOT p.refund AND NOT p.unpaired_own_transfer
               AND p.split_id IS NULL AND p.spread_months IS NULL AND p.debt_id IS NULL AND remaining>=?3
             ORDER BY b.bank_date DESC, b.source_stamp DESC, p.created_at DESC, p.id"
        ))?;
        let rows = find.query_map(
            params![
                self.account,
                self.payee,
                self.amount,
                self.date,
                self.stamp,
                self.category,
                except
            ],
            |r| {
                Ok(Purchase {
                    id: r.get(0)?,
                    date: r.get(1)?,
                    source_stamp: r.get(2)?,
                    amount: r.get(3)?,
                    batch: r.get(4)?,
                    remaining: r.get(5)?,
                })
            },
        )?;
        rows.collect()
    }
}

fn link(conn: &Connection, credit: &str, purchase: &str, decision: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE transactions SET refund=1, refund_of=?2,
           (category_id,spending_excluded)=(SELECT category_id,spending_excluded FROM transactions WHERE id=?2)
         WHERE id=?1",params![credit,purchase])?;
    conn.execute(
        "UPDATE statement_refund_credits SET purchase_id=?2,decision=?3,previous_purchase_id=NULL WHERE credit_id=?1",
        params![credit, purchase, decision],
    )?;
    // Ранее предложенное совпадение двух сторон перевода для возврата уже неверно.
    conn.execute(
        "DELETE FROM import_suggestions WHERE kind='transfer' AND (new_id IN (?1,?2) OR old_id IN (?1,?2))",
        [credit,purchase],
    )?;
    Ok(())
}

fn restore_income(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE transactions SET refund=0,refund_of=NULL,count_date=NULL,spending_excluded=0,
        category_id=(SELECT income_category_id FROM statement_refund_credits WHERE credit_id=?1)
        WHERE id=?1",
        [id],
    )?;
    Ok(())
}

/// Единственная подходящая покупка связывается автоматически. Если в следующей
/// части обнаружилась ещё одна, запрашиваем решение и для прежней автосвязи.
pub(crate) fn reconcile(conn: &Connection, batch: Option<&str>) -> rusqlite::Result<usize> {
    let mut matched = 0;
    for credit in credits(conn, "auto")? {
        let candidates = credit.candidates(conn)?;
        if !candidates.iter().any(|p| {
            p.batch != credit.batch && batch.is_none_or(|b| b == credit.batch || b == p.batch)
        }) {
            continue;
        }
        let id = &credit.choice.credit_id;
        match candidates.as_slice() {
            [purchase] if !credit.linked => {
                link(conn, id, &purchase.id, "auto")?;
                matched += 1;
            }
            [_, _, ..] => {
                if credit.linked {
                    restore_income(conn, id)?;
                }
                conn.execute("UPDATE statement_refund_credits SET decision='ask',previous_purchase_id=purchase_id,
                                    purchase_id=NULL WHERE credit_id=?1",[id])?;
                conn.execute("DELETE FROM import_suggestions WHERE kind='transfer' AND (new_id=?1 OR old_id=?1)",[id])?;
            }
            _ => {}
        }
    }
    Ok(matched)
}

pub fn choices(conn: &Connection) -> crate::Result<Vec<Choice>> {
    let mut result = Vec::new();
    for mut credit in credits(conn, "ask")? {
        credit.choice.purchases = credit.candidates(conn)?;
        if !credit.choice.purchases.is_empty() {
            result.push(credit.choice);
        }
    }
    Ok(result)
}

/// Повторно проверяем допустимую сумму и принадлежность покупки в транзакции.
pub fn resolve(
    conn: &mut Connection,
    credit_id: &str,
    purchase_id: Option<&str>,
) -> crate::Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let choice = choices(&tx)?
        .into_iter()
        .find(|c| c.credit_id == credit_id)
        .ok_or_else(|| {
            crate::Error::Validation(
                "Список возвратов изменился. Проверьте зачисление ещё раз.".into(),
            )
        })?;
    if let Some(id) = purchase_id {
        if !choice.purchases.iter().any(|p| p.id == id) {
            return crate::error::invalid("Покупка больше не подходит для этого возврата.");
        }
        link(&tx, credit_id, id, "confirmed")?;
    } else {
        tx.execute(
            "DELETE FROM statement_refund_credits WHERE credit_id=?1",
            [credit_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Отмена партии покупок возвращает доходу его категорию. Заметки, теги,
/// личный выбор учёта и само зачисление принадлежат прежней партии.
pub(crate) fn undo(conn: &Connection, batch: &str) -> crate::Result<()> {
    // Если отменяют появление второй покупки до решения, восстанавливаем
    // прежнюю автосвязь, только если она снова единственная допустимая.
    for credit in credits(conn, "ask")? {
        let id = &credit.choice.credit_id;
        let previous: Option<String> = conn.query_row(
            "SELECT previous_purchase_id FROM statement_refund_credits WHERE credit_id=?1",
            [id],
            |r| r.get(0),
        )?;
        if let Some(previous) = previous {
            let mut candidates = credit.candidates(conn)?;
            let before = candidates.len();
            candidates.retain(|p| p.batch != batch);
            if before > 1 && candidates.len() == 1 && candidates[0].id == previous {
                link(conn, id, &previous, "auto")?;
            }
        }
    }
    let mut statement = conn.prepare(&format!(
        "SELECT s.credit_id, s.income_category_id FROM statement_refund_credits s
         JOIN transactions p ON p.id=s.purchase_id AND {PURCHASE_BATCH}=?1
         JOIN transactions r ON r.id=s.credit_id AND r.refund_of=p.id"
    ))?;
    let rows = statement
        .query_map([batch], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (credit, category) in rows {
        category.ok_or_else(|| {
            crate::Error::Validation(
                "Нельзя отменить загрузку покупки. Прежняя категория зачисления удалена.".into(),
            )
        })?;
        restore_income(conn, &credit)?;
        conn.execute(
            "UPDATE statement_refund_credits SET purchase_id=NULL,
             decision=CASE WHEN decision='confirmed' THEN 'ask' ELSE 'auto' END WHERE credit_id=?1",
            [credit],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{
        accounts, bank_analytics, categories, csv_import, import_log, storage::Storage,
        transactions,
    };
    use std::{fs, path::Path};

    const HEADER: &str = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n";
    const PURCHASE: &str = "Карта;01.11.2026;-500;RUB;Продукты;Магазин;Да\n";
    const CREDIT: &str = "Карта;03.11.2026;100;RUB;Продукты;Магазин;Да\n";

    fn load(db: &mut Storage, file: &Path, rows: &str) -> import_log::Saved {
        fs::write(file, format!("{HEADER}{rows}")).unwrap();
        csv_import::import(db.conn_mut(), file, false, None).unwrap()
    }

    #[test]
    fn wider_and_non_overlapping_files_preserve_credit_and_can_be_undone() {
        for overlap in [false, true] {
            let mut db = Storage::open_in_memory().unwrap();
            categories::seed_defaults(db.conn()).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("выписка.csv");
            let first = load(&mut db, &file, CREDIT);
            let (id, original): (String, String) = db
                .conn()
                .query_row("SELECT id,category_id FROM transactions", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            let wide = format!("{PURCHASE}{CREDIT}");
            let second = load(&mut db, &file, if overlap { &wide } else { PURCHASE });
            assert_eq!((second.added, second.matched_refunds), (1, 1));
            let c = db.conn();
            let date: String = c.query_row("SELECT date FROM transactions WHERE id=?1 AND refund=1 AND refund_of IS NOT NULL", [&id], |r| r.get(0)).unwrap();
            assert_eq!(date, "2026-11-03");
            let sums = bank_analytics::sums(c, &Default::default(), true)
                .unwrap()
                .sums;
            assert_eq!((sums.expense, sums.income), (40_000, 0));
            let usual = transactions::sum_filter(c, &Default::default()).unwrap();
            assert_eq!((usual.expense, usual.income), (40_000, 0));
            assert_eq!(accounts::list(c, false).unwrap()[0].balance, -40_000);
            let changes = c.total_changes();
            assert_eq!(load(&mut db, &file, &wide).added, 0);
            assert_eq!(db.conn().total_changes(), changes);
            assert_eq!(import_log::undo(db.conn(), &second.import_id).unwrap(), 1);
            let restored: String = db.conn().query_row("SELECT category_id FROM transactions WHERE id=?1 AND NOT refund AND refund_of IS NULL", [&id], |r| r.get(0)).unwrap();
            assert_eq!(restored, original);
            assert_eq!(load(&mut db, &file, PURCHASE).matched_refunds, 1);
            assert_eq!(import_log::undo(db.conn(), &first.import_id).unwrap(), 1);
            assert_eq!(
                accounts::list(db.conn(), false).unwrap()[0].balance,
                -50_000
            );
        }
    }

    #[test]
    fn ambiguous_purchases_wait_for_a_decision_in_either_file_order() {
        let both = format!("{PURCHASE}Карта;02.11.2026;-600;RUB;Продукты;Магазин;Да\n");
        for (first, second) in [(CREDIT, both.as_str()), (both.as_str(), CREDIT)] {
            let mut db = Storage::open_in_memory().unwrap();
            categories::seed_defaults(db.conn()).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("часть.csv");
            load(&mut db, &file, first);
            assert_eq!(load(&mut db, &file, second).matched_refunds, 0);
            let choices = super::choices(db.conn()).unwrap();
            assert_eq!(choices.len(), 1);
            let question = &choices[0];
            assert_eq!(question.purchases.len(), 2);
            let before = accounts::list(db.conn(), false).unwrap()[0].balance;
            let usual = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
            assert_eq!((usual.expense, usual.income), (110_000, 10_000));
            let id = &question.credit_id;
            assert!(super::resolve(db.conn_mut(), id, Some("missing")).is_err());
            let chosen = &question.purchases[1];
            assert_eq!(chosen.amount, 50_000);
            super::resolve(db.conn_mut(), id, Some(&chosen.id)).unwrap();
            assert!(super::resolve(db.conn_mut(), id, None).is_err());
            assert!(super::choices(db.conn()).unwrap().is_empty());
            let usual = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
            assert_eq!((usual.expense, usual.income), (100_000, 0));
            assert_eq!(accounts::list(db.conn(), false).unwrap()[0].balance, before);
            let matched: String = db
                .conn()
                .query_row(
                    "SELECT refund_of FROM transactions WHERE id=?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(matched, chosen.id);
            let changes = db.conn().total_changes();
            assert_eq!(load(&mut db, &file, &format!("{CREDIT}{both}")).added, 0);
            assert_eq!(db.conn().total_changes(), changes);
        }
    }

    #[test]
    fn later_alternative_asks_again_but_explicit_income_is_final() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("часть.csv");
        load(&mut db, &file, CREDIT);
        assert_eq!(load(&mut db, &file, PURCHASE).matched_refunds, 1);
        let extra = load(&mut db, &file, &PURCHASE.replace("01.11", "02.11"));
        assert_eq!(super::choices(db.conn()).unwrap().len(), 1);
        import_log::undo(db.conn(), &extra.import_id).unwrap();
        assert!(super::choices(db.conn()).unwrap().is_empty());
        let usual = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
        assert_eq!((usual.expense, usual.income), (40_000, 0));
        load(&mut db, &file, &PURCHASE.replace("01.11", "02.11"));
        let questions = super::choices(db.conn()).unwrap();
        assert_eq!(questions[0].purchases.len(), 2);
        super::resolve(db.conn_mut(), &questions[0].credit_id, None).unwrap();
        load(&mut db, &file, &PURCHASE.replace("01.11", "31.10"));
        assert!(super::choices(db.conn()).unwrap().is_empty());
        let usual = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
        assert_eq!((usual.expense, usual.income), (150_000, 10_000));
    }

    #[test]
    fn purchase_time_and_manual_income_are_respected() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("часть.csv");
        let first = PURCHASE.replace("01.11.2026", "01.11.2026 11:00");
        let second = first.replace("11:00", "12:00");
        load(&mut db, &file, &format!("{first}{second}"));
        let early = CREDIT.replace("03.11.2026", "01.11.2026 10:00");
        assert_eq!(load(&mut db, &file, &early).matched_refunds, 0);
        assert!(super::choices(db.conn()).unwrap().is_empty());
        db.conn().execute(
            "INSERT INTO transactions(id,type,account_id,amount,date,payee,category_id,created_at,updated_at)
             SELECT 'manual','income',account_id,10000,'2026-11-02','Ручная запись',
                    (SELECT id FROM categories WHERE kind='income' LIMIT 1),'start','start'
             FROM transactions WHERE type='expense' LIMIT 1", []).unwrap();
        let saved = load(&mut db, &file, CREDIT);
        assert_eq!((saved.added, saved.linked), (1, 0));
        let choices = super::choices(db.conn()).unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].purchases.len(), 2);
        assert_eq!(
            accounts::list(db.conn(), false).unwrap()[0].balance,
            -70_000
        );
    }

    #[test]
    fn legacy_parts_and_category_merge_survive_undo() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("часть.csv");
        load(&mut db, &file, CREDIT);
        // В схеме 40 известны только две банковские строки, очереди ещё нет.
        db.conn()
            .execute("DELETE FROM statement_refund_credits", [])
            .unwrap();
        let batch = load(&mut db, &file, PURCHASE);
        assert_eq!(batch.matched_refunds, 0);
        let from: String = db
            .conn()
            .query_row(
                "SELECT category_id FROM transactions WHERE type='income'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let into:String = db.conn().query_row("SELECT id FROM categories WHERE kind='income' AND id<>?1 AND parent_id IS NULL LIMIT 1",[&from],|r|r.get(0)).unwrap();
        super::repair_legacy(db.conn()).unwrap();
        assert_eq!(
            transactions::sum_filter(db.conn(), &Default::default())
                .unwrap()
                .income,
            0
        );
        categories::merge(db.conn_mut(), &from, &into).unwrap();
        assert_eq!(import_log::undo(db.conn(), &batch.import_id).unwrap(), 1);
        let restored: String = db
            .conn()
            .query_row(
                "SELECT category_id FROM transactions WHERE type='income' AND NOT refund",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(restored, into);
    }

    #[test]
    fn skips_edits_transfers_other_accounts_later_dates_and_excess_refunds() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("часть.csv");
        let credits = "Карта;03.11.2026;100;RUB;Продукты;Магазин;Да\n\
            Карта;04.11.2026;200;RUB;Продукты;Магазин;Да\n\
            Карта;05.11.2026;350;RUB;Продукты;Магазин;Да\n\
            Карта;01.11.2026 10:00;50;RUB;Продукты;Магазин;Да\n\
            Карта;05.11.2026;40;RUB;Переводы;Магазин;Да\n\
            Карта;05.11.2026;30;RUB;Продукты;Другой магазин;Да\n\
            Карта;05.11.2026;20;RUB;Аптеки;Магазин;Да\n\
            Резерв;05.11.2026;10;RUB;Продукты;Магазин;Да\n";
        load(&mut db, &file, credits);
        db.conn()
            .execute(
                "UPDATE transactions SET note='Оставить доходом' WHERE amount=10000",
                [],
            )
            .unwrap();
        let got = load(
            &mut db,
            &file,
            &PURCHASE.replace("01.11.2026", "01.11.2026 11:00"),
        );
        assert_eq!(got.matched_refunds, 1);
        let returned: i64 = db
            .conn()
            .query_row(
                "SELECT sum(amount) FROM transactions WHERE refund=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(returned, 35_000);
    }
}
