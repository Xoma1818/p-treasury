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
    set_in_tx(&tx, id, account_id, included)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn set_in_tx(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    account_id: Option<&str>,
    included: Option<bool>,
) -> Result<()> {
    let anchor = crate::bank_analytics::anchor_id(tx, id)?;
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
    // В старой базе после смены типа могли остаться правила удалённой стороны.
    discard_obsolete(tx, &anchor)?;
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
    Ok(())
}

/// При смене типа сохраняем выбор оставшихся счетов и сторон исходной выписки.
pub(crate) fn discard_obsolete(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM operation_inclusion AS o WHERE o.transaction_id = ?1
         AND NOT EXISTS (SELECT 1 FROM transactions t WHERE t.id = ?1
                         AND (o.account_id = t.account_id OR o.account_id = t.to_account_id))
         AND NOT EXISTS (SELECT 1 FROM bank_leg_versions b
                         WHERE b.transaction_id = ?1 AND b.account_id = o.account_id)",
        [id],
    )?;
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
    change_accounts(conn, id, &[(from, to)])
}

/// Вызывается внутри транзакции правки. Сначала читаем обе исходные отметки,
/// иначе при А → Б, исправленном на Б → В, зачисление унаследует выбор списания.
pub(crate) fn change_accounts(conn: &Connection, id: &str, moves: &[(&str, &str)]) -> Result<()> {
    let mut rules = Vec::new();
    for &(from, to) in moves {
        if from == to {
            continue;
        }
        // На счёте назначения может сохраняться отметка исходной выписки.
        // Для неё и текущей стороны один ключ, поэтому даже перенос «по
        // умолчанию» на место явного исключения изменил бы решение пользователя.
        let (included, historical): (Option<bool>, Option<bool>) = conn.query_row(
            "SELECT (SELECT included FROM operation_inclusion
                     WHERE transaction_id=?1 AND account_id=?2),
                    (SELECT included FROM operation_inclusion
                     WHERE transaction_id=?1 AND account_id=?3
                       AND EXISTS (SELECT 1 FROM bank_leg_versions
                                   WHERE transaction_id=?1 AND account_id=?3))",
            params![id, from, to],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if historical.is_some() && historical != included {
            return crate::error::invalid(
                "На новом счёте у этой операции другой выбор учёта по выписке. В журнале выберите «Все счета», нажмите «По умолчанию» у операции и повторите изменение.",
            );
        }
        rules.push((from, to, included));
    }
    // У освобождённого счёта может остаться исходная сторона выписки.
    // Её решение сохраняется и при последующем возврате на этот счёт.
    // На новом счёте также могло остаться старое ручное правило. Даже перенос
    // выбора «По умолчанию» должен заменить его, не затрагивая выписку.
    for &(from, to, _) in &rules {
        conn.execute(
            "DELETE FROM operation_inclusion AS o WHERE o.transaction_id=?1 AND o.account_id IN (?2,?3)
             AND NOT EXISTS (SELECT 1 FROM bank_leg_versions b WHERE b.transaction_id=?1 AND b.account_id=o.account_id)",
            params![id, from, to],
        )?;
    }
    for (_, to, included) in rules {
        let Some(included) = included else { continue };
        conn.execute(
            "INSERT INTO operation_inclusion(transaction_id,account_id,included) VALUES (?1,?2,?3)
             ON CONFLICT(transaction_id,account_id) DO NOTHING",
            params![id, to, included],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{accounts, bank_analytics, storage::Storage, transactions};

    #[test]
    fn historical_choice_cannot_leak_to_the_other_side_of_an_edited_transfer() {
        let transfer = |from: &str, to: &str| transactions::TxnInput {
            kind: "transfer".into(),
            date: "2026-11-01".into(),
            account_id: from.into(),
            to_account_id: Some(to.into()),
            amount: 10_000,
            to_amount: None,
            category_id: None,
            payee: None,
            note: None,
        };
        for credit in [true, false] {
            let mut db = Storage::open_in_memory().unwrap();
            let conn = db.conn_mut();
            let [a, b, c] = ["А", "Б", "В"].map(|name| {
                accounts::create(conn, &accounts::tests::input(name, "debit", "RUB", 100_000))
                    .unwrap()
            });
            let original = transfer(&a, &b);
            let id = transactions::create(conn, &original).unwrap();
            conn.execute("INSERT INTO import_batches(id,created_at,origin,file_name) VALUES ('one','2026-11-01','manual','учебная.csv')", []).unwrap();
            let (bank_side, other, amount, edited) = if credit {
                (&b, &a, 10_000, transfer(&b, &c))
            } else {
                (&a, &b, -10_000, transfer(&c, &a))
            };
            bank_analytics::save_leg(
                conn,
                &id,
                &bank_analytics::BankLeg {
                    account_id: bank_side.clone(),
                    date: original.date.clone(),
                    signed_amount: amount,
                    category: "Переводы".into(),
                    in_analytics: Some(true),
                    source_stamp: None,
                },
                "one",
            )
            .unwrap();
            set(conn, &id, Some(bank_side), Some(false)).unwrap();
            for other_choice in [None, Some(true)] {
                set(conn, &id, Some(other), other_choice).unwrap();
                let error =
                    transactions::update_with_event(conn, &id, &edited, &Default::default(), None)
                        .unwrap_err();
                assert!(
                    matches!(error, crate::Error::Validation(message) if message.contains("По умолчанию"))
                );
                let row = transactions::get(conn, &id).unwrap();
                assert_eq!(row.account_id, a);
                assert_eq!(row.to_account_id.as_deref(), Some(b.as_str()));
                let choices = (row.inclusion_override, row.to_inclusion_override);
                assert_eq!(
                    choices,
                    if credit {
                        (other_choice, Some(false))
                    } else {
                        (Some(false), other_choice)
                    }
                );
                let totals =
                    transactions::sum_filter_with_transfers(conn, &Default::default(), true)
                        .unwrap();
                assert_eq!(
                    (totals.income, totals.expense),
                    if credit { (0, 10_000) } else { (10_000, 0) }
                );
                assert_eq!(accounts::balance(conn, &c, None).unwrap(), 100_000);
            }
            // Согласованные решения не мешают переносу. После сброса личного
            // выбора обе стороны снова доступны для правки по умолчанию.
            set(conn, &id, Some(other), Some(false)).unwrap();
            transactions::update(conn, &id, &edited).unwrap();
            set(conn, &id, None, None).unwrap();
            transactions::update(conn, &id, &original).unwrap();
            transactions::update(conn, &id, &edited).unwrap();
            let row = transactions::get(conn, &id).unwrap();
            assert_eq!(
                (row.inclusion_override, row.to_inclusion_override),
                (None, None)
            );
        }
    }
}
