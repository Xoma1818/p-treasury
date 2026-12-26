//! Т-Банк иногда меняет описание той же строки при выгрузке части счетов.
use super::{original_payee_sql, Op, Parsed, RepeatSource, StatementTimes};
use crate::csv_import::{RefundRow, TimeConflict};
use crate::Result;
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};

/// Только однозначная сторона уже записанного двухстороннего перевода.
/// Обе служебные подписи встречаются в выписках разного охвата.
pub(super) fn paired_alias(
    conn: &Connection,
    id: &str,
    account: &str,
    other: &str,
    op: &Op,
    times: &StatementTimes,
) -> Result<bool> {
    let previous = match op.payee.as_str() {
        "Перевод между счетами" => "Между своими счетами",
        "Между своими счетами" => "Перевод между счетами",
        _ => return Ok(false),
    };
    if op.in_analytics != Some(false)
        || times.matches_transfer_payee(id, account, previous) != Some(true)
    {
        return Ok(false);
    }
    Ok(conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM bank_legs b WHERE b.transaction_id=?1
           AND b.account_id=?2 AND b.category=?3 AND b.in_analytics=0 AND
           EXISTS(SELECT 1 FROM bank_legs o WHERE o.transaction_id=b.transaction_id AND o.account_id=?4))",
    )?.query_row(params![id,account,op.category,other], |r| r.get(0))?)
}

/// Совпадения по секунде и сумме недостаточно, чтобы удалить покупку или
/// заменить перевод человеку своим. Сначала распределены точные повторы
/// всего файла. Спорные строки требуют отдельного решения перед записью.
pub(super) fn mark_changed_descriptions(
    conn: &Connection,
    rows: &mut [Parsed],
    ops: &[Op],
    times: &StatementTimes,
    seen: &HashMap<String, HashSet<RepeatSource>>,
    refunds: &[RefundRow],
) -> Result<()> {
    let excluded: HashSet<_> = refunds.iter().map(|r| r.index).collect();
    let mut incoming = HashMap::new();
    for (i, (row, op)) in rows.iter().zip(ops).enumerate() {
        let (Some(t), Some(stamp)) = (&row.input, &op.source_stamp) else {
            continue;
        };
        if t.kind == "transfer"
            || row.convert.is_some()
            || excluded.contains(&i)
            || op.payee.is_empty()
            || !(matches!(row.row.transfer_group, None | Some("other"))
                || (row.row.transfer_group == Some("own")
                    && matches!(
                        op.payee.as_str(),
                        "Между своими счетами" | "Перевод между счетами"
                    )))
        {
            continue;
        }
        incoming
            .entry(t.account_id.as_str())
            .or_insert_with(HashMap::new)
            .entry(stamp.as_str())
            .or_insert_with(Vec::new)
            .push(i);
    }
    if incoming.is_empty() {
        return Ok(());
    }
    let mut lookup = conn.prepare_cached(&format!(
        "SELECT b.signed_amount, coalesce(
                (SELECT {} FROM import_links l WHERE l.account_id=b.account_id AND l.transaction_id=t.id LIMIT 1),
                (SELECT {} FROM import_keys k WHERE k.account_id=b.account_id AND k.transaction_id=t.id LIMIT 1)), 0
         FROM transactions t JOIN bank_legs b ON b.transaction_id=t.id
         WHERE (t.id=?1 OR t.split_id=?1) AND b.account_id=?2 AND b.source_stamp=?3
         UNION ALL
         SELECT CASE WHEN d.kind='income' THEN d.bank_amount ELSE -d.bank_amount END, {}, 1
         FROM import_deleted d WHERE d.id=?1 AND d.account_id=?2 AND d.source_stamp=?3
              AND d.kind IN ('expense','income')",
        original_payee_sql("l.bank_payee"), original_payee_sql("k.bank_payee"),original_payee_sql("d.bank_payee")
    ))?;
    let mut candidates: HashMap<usize, Vec<(String, String, bool)>> = HashMap::new();
    for (account, requested) in incoming {
        let Some(stamps) = times.stamps.get(account) else {
            continue;
        };
        for (source, stamp) in stamps {
            let Some(indices) = requested.get(stamp.as_str()) else {
                continue;
            };
            if seen.get(account).is_some_and(|used| {
                [false, true].into_iter().any(|deleted| {
                    used.contains(&RepeatSource {
                        id: source.clone(),
                        deleted,
                    })
                })
            }) {
                continue;
            }
            let mut stored = lookup.query(params![source, account, stamp])?;
            while let Some(old) = stored.next()? {
                let Some(payee) = old.get::<_, Option<String>>(1)? else {
                    continue;
                };
                let signed = old.get::<_, i64>(0)?;
                let deleted = old.get(2)?;
                for &i in indices {
                    let input = rows[i].input.as_ref().expect("из проверенной строки");
                    let amount = if ops[i].income {
                        input.amount
                    } else {
                        -input.amount
                    };
                    if signed == amount && payee != ops[i].payee {
                        candidates.entry(i).or_default().push((
                            source.clone(),
                            payee.clone(),
                            deleted,
                        ));
                    }
                }
            }
        }
    }
    for (i, mut matches) in candidates {
        matches.sort_unstable();
        matches.dedup();
        let stamp = ops[i]
            .source_stamp
            .clone()
            .expect("отобраны только строки со временем");
        let mut sources = Vec::new();
        let mut existing_payees = Vec::new();
        let mut existing_deleted = Vec::new();
        for (id, payee, deleted) in matches {
            sources.push(id);
            existing_payees.push(payee);
            existing_deleted.push(deleted);
        }
        rows[i].row.time_conflict = Some(TimeConflict {
            remembered: false,
            can_remember: false,
            fingerprint: None,
            existing_stamp: stamp.clone(),
            existing_stamps: vec![stamp.clone(); sources.len()],
            existing_payees,
            existing_deleted,
            incoming_stamp: stamp,
            payee: ops[i].payee.clone(),
            sources,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{
        accounts, categories,
        csv_import::{self, BankImportDecision},
        storage::Storage,
    };

    const HEADER: &str = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Статус;Категория;Описание;Учёт в аналитике\n";

    #[test]
    fn narrower_statement_recognises_only_proven_sides_and_requires_named_decisions() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("банк.csv");
        let raw = |account, hour, amount, description, analytics| {
            format!(
            "{account};02.03.2026 {hour}:00:33;{amount};RUB;Ок;Переводы;{description};{analytics}\n"
        )
        };
        let mut original = HEADER.to_owned();
        for hour in ["10", "11", "12"] {
            original += &raw("Карта", hour, "-130", "Между своими счетами", "Нет");
            original += &raw("Другая", hour, "130", "Между своими счетами", "Нет");
        }
        std::fs::write(&path, original).unwrap();
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            3
        );
        let balances = accounts::totals(db.conn(), "2026-03-03")
            .unwrap()
            .balances_on_date;
        std::fs::write(
            &path,
            format!(
                "{HEADER}{}{}{}",
                raw("Карта", "10", "-130", "Перевод между счетами", "Нет"),
                raw("Карта", "11", "-130", "Получатель А.", "Да"),
                raw("Карта", "12", "-130", "Перевод между счетами", "Да"),
            ),
        )
        .unwrap();
        for _ in 0..2 {
            let p = csv_import::preview(db.conn(), &path, None).unwrap();
            assert_eq!(p.duplicates, 1);
            assert!(p.rows[0].duplicate);
            for row in &p.rows[1..] {
                let conflict = row.time_conflict.as_ref().unwrap();
                assert_eq!(conflict.existing_payees, ["Между своими счетами"]);
                assert_eq!(conflict.existing_stamp, conflict.incoming_stamp);
            }
            let before = db.conn().total_changes();
            let digest = p.bank_plan_digest.as_deref();
            assert!(csv_import::import_with_decisions(
                db.conn_mut(),
                &path,
                true,
                None,
                None,
                digest,
                &Default::default()
            )
            .is_err());
            let skip = p.rows[1..]
                .iter()
                .map(|r| (r.line, BankImportDecision::Skip))
                .collect();
            let saved = csv_import::import_with_decisions(
                db.conn_mut(),
                &path,
                false,
                None,
                None,
                digest,
                &skip,
            )
            .unwrap();
            assert_eq!(saved.added, 0);
            assert_eq!(db.conn().total_changes(), before);
            assert_eq!(
                accounts::totals(db.conn(), "2026-03-03")
                    .unwrap()
                    .balances_on_date,
                balances
            );
        }
    }

    #[test]
    fn renamed_purchase_can_be_distinct_exact_rows_keep_priority() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("банк.csv");
        let first = "Карта;03.03.2026 10:00:30;-10;RUB;Ок;Продукты;Магазин;Да\n";
        let other = first.replace("Магазин", "Киоск");
        std::fs::write(&path, format!("{HEADER}{first}")).unwrap();
        csv_import::import(db.conn_mut(), &path, false, None).unwrap();
        std::fs::write(&path, format!("{HEADER}{other}{first}")).unwrap();
        let p = csv_import::preview(db.conn(), &path, None).unwrap();
        assert!(p.rows[0].time_conflict.is_none() && !p.rows[0].duplicate && p.rows[1].duplicate);
        std::fs::write(&path, format!("{HEADER}{other}")).unwrap();
        let p = csv_import::preview(db.conn(), &path, None).unwrap();
        assert_eq!(
            p.rows[0].time_conflict.as_ref().unwrap().existing_payees,
            ["Магазин"]
        );
        let choices = [(p.rows[0].line, BankImportDecision::Add)].into();
        let saved = csv_import::import_with_decisions(
            db.conn_mut(),
            &path,
            false,
            None,
            None,
            p.bank_plan_digest.as_deref(),
            &choices,
        )
        .unwrap();
        assert_eq!(saved.added, 1);
        assert_eq!(
            csv_import::preview(db.conn(), &path, None)
                .unwrap()
                .duplicates,
            1
        );
    }
}
