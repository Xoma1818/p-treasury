//! Переводы себе за пределы выписки. Известна только одна сторона движения.

use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;

pub(crate) enum External {
    Bank,
    Marketplace,
}

static MARKETPLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^себе (?:в|на) (?:озон|ozon|вайлдберриз|wildberries|wb|яндекс|yandex)(?: банк| пэй| pay)?$").unwrap()
});

/// Одинаковые явные признаки владельца для импорта и банковских итогов.
/// Входная подпись приведена к нижнему регистру, «ё» заменена на «е».
pub(crate) fn external(normalized: &str, income: bool) -> Option<External> {
    let label = normalized.strip_prefix("перевод ").unwrap_or(normalized);
    match label {
        "себе из другого банка" | "со своего счета в другом банке" if income => {
            Some(External::Bank)
        }
        "себе в другой банк" | "себе в другие банки" | "себе на ип" if !income => {
            Some(External::Bank)
        }
        _ if !income && MARKETPLACE.is_match(label) => Some(External::Marketplace),
        _ => None,
    }
}

/// Миграция 41. Исправляем только неизменённые движения из выписки Т-Банка.
/// При последующих импортах сохранённый в журнале выбор всегда важнее догадки.
pub(crate) fn repair_legacy(conn: &Connection) -> rusqlite::Result<()> {
    let mut statement = conn.prepare(
        "SELECT t.id, k.bank_payee, t.type='income'
         FROM transactions t
         JOIN import_batches i ON i.id=t.import_id AND i.bank='Т-Банк'
         JOIN import_keys k ON k.transaction_id=t.id AND k.account_id=t.account_id
              AND k.bank_amount=t.amount AND k.bank_date=t.date AND k.kind=t.type AND k.bank_payee=t.payee
         JOIN bank_legs b ON b.transaction_id=t.id AND b.account_id=t.account_id
              AND b.bank_date=t.date AND b.signed_amount=CASE t.type WHEN 'income' THEN t.amount ELSE -t.amount END
         WHERE t.type IN ('income','expense') AND t.status='cleared' AND t.updated_at=t.created_at
           AND NOT t.unpaired_own_transfer AND NOT t.spending_excluded AND NOT t.refund
           AND t.debt_id IS NULL AND t.split_id IS NULL AND t.spread_months IS NULL
           AND t.event_id IS NULL AND t.recurring_rule_id IS NULL AND t.count_date IS NULL AND t.note IS NULL
           AND NOT EXISTS (SELECT 1 FROM txn_history h WHERE h.txn_id=t.id)
           AND NOT EXISTS (SELECT 1 FROM import_links l WHERE l.transaction_id=t.id)
           AND NOT EXISTS (SELECT 1 FROM operation_inclusion o WHERE o.transaction_id=t.id)
           AND NOT EXISTS (SELECT 1 FROM transactions r WHERE r.refund_of=t.id)
           AND NOT EXISTS (SELECT 1 FROM tbank_roundings x WHERE x.purchase_id=t.id)",
    )?;
    let mut ids = Vec::new();
    for row in statement.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, bool>(2)?,
        ))
    })? {
        // «Ваша категория» меняет банковскую аналитику, но не владельца денег.
        let (id, name, income) = row?;
        let normalized = name.trim().to_lowercase().replace('ё', "е");
        let label = normalized.strip_prefix("перевод ").unwrap_or(&normalized);
        // Эти формулировки уже распознавались раньше. Обычный доход/расход
        // у такой строки мог быть выбран человеком в предпросмотре.
        if matches!(
            label,
            "себе в другой банк" | "со своего счета в другом банке"
        ) {
            continue;
        }
        if external(&normalized, income).is_some() {
            ids.push(id);
        }
    }
    let mut update = conn.prepare("UPDATE transactions SET unpaired_own_transfer=1 WHERE id=?1")?;
    for id in ids {
        update.execute([id])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::storage::{migrate, OpenOptions, Storage, MIGRATIONS};
    use crate::{accounts, bank_analytics, categories, csv_import, transactions};
    use rusqlite::params;

    const HEADER: &str = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n";

    #[test]
    fn own_external_flows_keep_one_bank_side_and_preserve_manual_changes() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("переводы.csv");
        let rows = "Карта;01.11.2026;100;RUB;Переводы;Себе из другого банка;Нет\n\
                    Вклад;01.11.2026;-100;RUB;Переводы;Себе на ИП;Да\n\
                    Карта;02.11.2026;-20;RUB;Переводы;Перевод себе на WB;Да\n\
                    Карта;03.11.2026;30;RUB;Переводы;Пополнение через банк;Да\n\
                    Карта;04.11.2026;-40;RUB;Переводы;Перевод ИП;Да\n\
                    Карта;05.11.2026;50;RUB;Переводы;Ирина А.;Да\n\
                    Карта;06.11.2026;-60;RUB;Покупки;Озон;Да\n";
        std::fs::write(&path, format!("{HEADER}{rows}")).unwrap();
        let preview = csv_import::preview(db.conn(), &path, None).unwrap();
        assert_eq!(
            preview
                .rows
                .iter()
                .map(|r| r.unpaired_own_transfer)
                .collect::<Vec<_>>(),
            [true, true, true, false, false, false, false]
        );
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            7
        );
        let c = db.conn();
        let ordinary = transactions::sum_filter(c, &Default::default()).unwrap();
        assert_eq!((ordinary.income, ordinary.expense), (8_000, 10_000));
        let bank = bank_analytics::sums(c, &Default::default(), true).unwrap();
        assert_eq!((bank.sums.income, bank.sums.expense), (8_000, 22_000));
        let mut balances: Vec<_> = accounts::list(c, false)
            .unwrap()
            .iter()
            .map(|a| a.balance)
            .collect();
        balances.sort();
        assert_eq!(balances, [-10_000, 6_000]);
        let id: String = c
            .query_row(
                "SELECT id FROM transactions WHERE payee='Себе из другого банка'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        transactions::set_unpaired_own_transfer(c, &id, false).unwrap();
        let repeated = csv_import::preview(c, &path, None).unwrap();
        assert_eq!((repeated.duplicates, repeated.to_transfers), (7, 0));
        assert!(!repeated.rows[0].unpaired_own_transfer);
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            0
        );
        assert_eq!(
            transactions::sum_filter(db.conn(), &Default::default())
                .unwrap()
                .income,
            18_000
        );
    }

    #[test]
    fn personal_category_preserves_bank_totals_for_new_and_migrated_transfers() {
        let mut db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("переводы.csv");
        std::fs::write(&path, concat!(
            "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Ваша категория;Описание;Учёт в аналитике\n",
            "Карта;01.11.2026;100;RUB;Переводы;Работа;Себе из другого банка;Да\n",
            "Карта;02.11.2026;30;RUB;Переводы;Работа;Пополнение через банк;Да\n",
        )).unwrap();
        assert_eq!(
            csv_import::import(db.conn_mut(), &path, false, None)
                .unwrap()
                .added,
            2
        );
        let c = db.conn();
        let verify = || {
            let ordinary = transactions::sum_filter(c, &Default::default()).unwrap();
            assert_eq!(ordinary.income, 3_000);
            let bank = bank_analytics::sums(c, &Default::default(), false).unwrap();
            assert_eq!(bank.sums.income, 13_000);
            assert_eq!(accounts::list(c, false).unwrap()[0].balance, 13_000);
        };
        verify();
        // До обновления оба зачисления были записаны доходами без ручной правки.
        c.execute(
            "UPDATE transactions SET unpaired_own_transfer=0, updated_at=created_at",
            [],
        )
        .unwrap();
        super::repair_legacy(c).unwrap();
        verify();
        assert_eq!(csv_import::preview(c, &path, None).unwrap().duplicates, 2);
    }

    #[test]
    fn migration_corrects_only_unchanged_tbank_rows_with_new_labels() {
        for version in [39, 40] {
            let dir = tempfile::tempdir().unwrap();
            let opts = OpenOptions {
                backup_dir: dir.path().join("copies"),
                keep_backups: 1,
            };
            let mut db =
                Storage::open_with(&dir.path().join("old.db"), &opts, &MIGRATIONS[..version])
                    .unwrap();
            let c = db.conn();
            categories::seed_defaults(c).unwrap();
            let card =
                accounts::create(c, &accounts::tests::input("Карта", "debit", "RUB", 0)).unwrap();
            c.execute(
                "INSERT INTO import_batches(id,created_at,origin,file_name,bank)
                       VALUES ('batch','2026-11-02','manual','пример.csv','Т-Банк')",
                [],
            )
            .unwrap();
            for (id, amount, name) in [
                ("credit", 100, "Себе из другого банка"),
                ("business", -200, "Себе на ИП"),
                ("old_label", -300, "Себе в другой банк"),
                ("edited", 400, "Себе из другого банка"),
                ("included", 500, "Себе из другого банка"),
                ("unknown", 600, "Пополнение через банк"),
            ] {
                let kind = if amount > 0 { "income" } else { "expense" };
                c.execute(
                    "INSERT INTO transactions(id,type,account_id,amount,date,payee,category_id,created_at,updated_at,import_id)
                     VALUES(?1,?2,?3,abs(?4),'2026-11-01',?5,(SELECT id FROM categories WHERE kind=?2 LIMIT 1),'start','start','batch')",
                    params![id, kind, card, amount, name],
                ).unwrap();
                c.execute(
                    "INSERT INTO import_keys(transaction_id,account_id,kind,bank_date,bank_amount,bank_payee)
                     SELECT id,account_id,type,date,amount,payee FROM transactions WHERE id=?1", [id],
                ).unwrap();
                c.execute(
                    "INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
                     VALUES(?1,?2,'batch','2026-11-01',?3,'Переводы',1)", params![id, card, amount],
                ).unwrap();
            }
            c.execute(
                "UPDATE transactions SET updated_at='edited' WHERE id='edited'",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO operation_inclusion VALUES ('included',?1,1)",
                [&card],
            )
            .unwrap();
            let before = accounts::balance(c, &card, None).unwrap();
            if version == 40 {
                // Ошибка второй правки не оставляет ни первой отметки, ни новой схемы.
                c.execute_batch(
                    "CREATE TRIGGER deny_second_update BEFORE UPDATE OF unpaired_own_transfer ON transactions
                     WHEN EXISTS (SELECT 1 FROM transactions WHERE unpaired_own_transfer)
                     BEGIN SELECT RAISE(ABORT, 'test migration rollback'); END;",
                ).unwrap();
                assert!(migrate(db.conn_mut(), MIGRATIONS).is_err());
                assert_eq!(db.schema_version().unwrap(), 40);
                let changed: i64 = db
                    .conn()
                    .query_row(
                        "SELECT count(*) FROM transactions WHERE unpaired_own_transfer",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(changed, 0);
                db.conn()
                    .execute_batch("DROP TRIGGER deny_second_update")
                    .unwrap();
            }
            migrate(db.conn_mut(), MIGRATIONS).unwrap();
            let c = db.conn();
            assert_eq!(accounts::balance(c, &card, None).unwrap(), before);
            let flagged = c
                .prepare("SELECT id FROM transactions WHERE unpaired_own_transfer ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert_eq!(flagged, ["business", "credit"]);
            let ordinary = transactions::sum_filter(c, &Default::default()).unwrap();
            assert_eq!((ordinary.income, ordinary.expense), (1_500, 300));
            let bank = bank_analytics::sums(c, &Default::default(), true).unwrap();
            assert_eq!((bank.sums.income, bank.sums.expense), (1_600, 500));
        }
    }
}
