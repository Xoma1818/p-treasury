//! Миграции: нумерованные SQL-файлы, встроенные в приложение.
//!
//! Правила (architecture.md, «Безопасное обновление данных»): только вперёд,
//! только добавляющие изменения, каждая миграция в своей транзакции.
//! Версия схемы хранится в `PRAGMA user_version`.

use rusqlite::Connection;

use crate::{Error, Result};

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../../migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "backups_updates",
        sql: include_str!("../../migrations/0002_backups_updates.sql"),
    },
    Migration {
        version: 3,
        name: "second_wave",
        sql: include_str!("../../migrations/0003_second_wave.sql"),
    },
    Migration {
        version: 4,
        name: "auto_rates",
        sql: include_str!("../../migrations/0004_auto_rates.sql"),
    },
    Migration {
        version: 5,
        name: "investments",
        sql: include_str!("../../migrations/0005_investments.sql"),
    },
    Migration {
        version: 6,
        name: "goals_subscriptions",
        sql: include_str!("../../migrations/0006_goals_subscriptions.sql"),
    },
    Migration {
        version: 7,
        name: "bank_statements",
        sql: include_str!("../../migrations/0007_bank_statements.sql"),
    },
    Migration {
        version: 8,
        name: "vault",
        sql: include_str!("../../migrations/0008_vault.sql"),
    },
    Migration {
        version: 9,
        name: "loans",
        sql: include_str!("../../migrations/0009_loans.sql"),
    },
    Migration {
        version: 10,
        name: "quick_wins",
        sql: include_str!("../../migrations/0010_quick_wins.sql"),
    },
    Migration {
        version: 11,
        name: "forecast",
        sql: include_str!("../../migrations/0011_forecast.sql"),
    },
    Migration {
        version: 12,
        name: "flexible_loans",
        sql: include_str!("../../migrations/0012_flexible_loans.sql"),
    },
    Migration {
        version: 13,
        name: "clear_and_safe",
        sql: include_str!("../../migrations/0013_clear_and_safe.sql"),
    },
    Migration {
        version: 14,
        name: "import_matching",
        sql: include_str!("../../migrations/0014_import_matching.sql"),
    },
    Migration {
        version: 15,
        name: "reminders_ahead",
        sql: include_str!("../../migrations/0015_reminders_ahead.sql"),
    },
    Migration {
        version: 16,
        name: "free_and_reserves",
        sql: include_str!("../../migrations/0016_free_and_reserves.sql"),
    },
    Migration {
        version: 17,
        name: "spread_and_reimport",
        sql: include_str!("../../migrations/0017_spread_and_reimport.sql"),
    },
    Migration {
        version: 18,
        name: "refunds_and_month_review",
        sql: include_str!("../../migrations/0018_refunds_and_month_review.sql"),
    },
    Migration {
        version: 19,
        name: "ui_modules_and_prefs",
        sql: include_str!("../../migrations/0019_ui_modules_and_prefs.sql"),
    },
    Migration {
        version: 20,
        name: "fine_settings",
        sql: include_str!("../../migrations/0020_fine_settings.sql"),
    },
    Migration {
        version: 21,
        name: "txn_history",
        sql: include_str!("../../migrations/0021_txn_history.sql"),
    },
    Migration {
        version: 22,
        name: "account_groups_look",
        sql: include_str!("../../migrations/0022_account_groups_look.sql"),
    },
    Migration {
        version: 23,
        name: "budget_kinds_groups",
        sql: include_str!("../../migrations/0023_budget_kinds_groups.sql"),
    },
    Migration {
        version: 24,
        name: "import_deleted",
        sql: include_str!("../../migrations/0024_import_deleted.sql"),
    },
    Migration {
        version: 25,
        name: "budget_start_provenance",
        sql: include_str!("../../migrations/0025_budget_start_provenance.sql"),
    },
    Migration {
        version: 26,
        name: "account_reconciliations",
        sql: include_str!("../../migrations/0026_account_reconciliations.sql"),
    },
    Migration {
        version: 27,
        name: "reminder_actual_links",
        sql: include_str!("../../migrations/0027_reminder_actual_links.sql"),
    },
    Migration {
        version: 28,
        name: "goal_funding",
        sql: include_str!("../../migrations/0028_goal_funding.sql"),
    },
    Migration {
        version: 29,
        name: "subscription_series",
        sql: include_str!("../../migrations/0029_subscription_series.sql"),
    },
    Migration {
        version: 30,
        name: "reminder_plan_sources",
        sql: include_str!("../../migrations/0030_reminder_plan_sources.sql"),
    },
    Migration {
        version: 31,
        name: "import_refund_counts",
        sql: include_str!("../../migrations/0031_import_refund_counts.sql"),
    },
    Migration {
        version: 32,
        name: "invest_plan_currency",
        sql: include_str!("../../migrations/0032_invest_plan_currency.sql"),
    },
    Migration {
        version: 33,
        name: "spending_exclusions",
        sql: include_str!("../../migrations/0033_spending_exclusions.sql"),
    },
    Migration {
        version: 34,
        name: "home_without_transfers",
        sql: include_str!("../../migrations/0034_home_without_transfers.sql"),
    },
    Migration {
        version: 35,
        name: "home_transfer_turnover",
        sql: include_str!("../../migrations/0035_home_transfer_turnover.sql"),
    },
    Migration {
        version: 36,
        name: "bank_analytics",
        sql: include_str!("../../migrations/0036_bank_analytics.sql"),
    },
    Migration {
        version: 37,
        name: "operation_inclusion",
        sql: include_str!("../../migrations/0037_operation_inclusion.sql"),
    },
    Migration {
        version: 38,
        name: "unpaired_own_transfer",
        sql: include_str!("../../migrations/0038_unpaired_own_transfer.sql"),
    },
    Migration {
        version: 39,
        name: "tbank_roundings",
        sql: include_str!("../../migrations/0039_tbank_roundings.sql"),
    },
    Migration {
        version: 40,
        name: "bank_transfer_settings",
        sql: include_str!("../../migrations/0040_bank_transfer_settings.sql"),
    },
    Migration {
        version: 41,
        name: "statement_repairs",
        sql: include_str!("../../migrations/0041_statement_repairs.sql"),
    },
    Migration {
        version: 42,
        name: "statement_review",
        sql: include_str!("../../migrations/0042_statement_review.sql"),
    },
    Migration {
        version: 43,
        name: "transfer_rules",
        sql: include_str!("../../migrations/0043_transfer_rules.sql"),
    },
    Migration {
        version: 44,
        name: "habit_goal",
        sql: include_str!("../../migrations/0044_habit_goal.sql"),
    },
    Migration {
        version: 45,
        name: "money_review",
        sql: include_str!("../../migrations/0045_money_review.sql"),
    },
    Migration {
        version: 46,
        name: "salary_categories",
        sql: include_str!("../../migrations/0046_salary_categories.sql"),
    },
    Migration {
        version: 47,
        name: "free_view",
        sql: include_str!("../../migrations/0047_free_view.sql"),
    },
    Migration {
        version: 48,
        name: "report_ranges",
        sql: include_str!("../../migrations/0048_report_ranges.sql"),
    },
];

pub const LATEST_VERSION: i64 = MIGRATIONS[MIGRATIONS.len() - 1].version;

/// integrity_check не замечает штатный DROP TABLE в повреждённой копии.
/// После обновления в памяти требуем объекты, поля и ключи текущей схемы,
/// а также сами определения представлений и триггеров.
/// Индексы скорости и дополнительные поля не препятствуют восстановлению.
pub(super) fn check_restored_schema(conn: &Connection) -> Result<()> {
    use std::{collections::BTreeSet, sync::OnceLock};
    type Schema = BTreeSet<(String, String, String)>;
    static REQUIRED: OnceLock<Schema> = OnceLock::new();

    fn describe(c: &Connection) -> Result<Schema> {
        // У составных ключей важны порядок и состав колонок. Имя индекса
        // может различаться. Для частичной уникальности важен также WHERE.
        // foreign_key_check проверяет только существующие связи и пропустит
        // утерянное при пересоздании таблицы ограничение.
        // Миграции в разных сборках могут иметь окончания строк CRLF или LF.
        // Остальной SQL, включая пробелы в строковых литералах, сохраняем.
        let mut stmt = c.prepare(
            r#"SELECT s.type, s.name, json_array(col.name, col.pk)
             FROM main.sqlite_schema s
             LEFT JOIN pragma_table_info(s.name, 'main') col ON s.type IN ('table', 'view')
             WHERE s.type IN ('table', 'view') AND s.name NOT GLOB 'sqlite_*'
             UNION ALL
             SELECT s.type || '_sql', s.name, replace(s.sql, char(13) || char(10), char(10))
             FROM main.sqlite_schema s WHERE s.type IN ('view', 'trigger')
             UNION ALL
             SELECT 'unique', s.name,
                    json_array(json_group_array(col.name ORDER BY col.seqno), i.partial,
                               CASE WHEN i.partial THEN substr(idx.sql, instr(upper(idx.sql), 'WHERE')) END)
             FROM main.sqlite_schema s
             JOIN pragma_index_list(s.name, 'main') i ON i."unique" = 1
             JOIN pragma_index_info(i.name, 'main') col
             LEFT JOIN main.sqlite_schema idx ON idx.type = 'index' AND idx.name = i.name
             WHERE s.type = 'table' AND s.name NOT GLOB 'sqlite_*'
             GROUP BY s.name, i.name
             UNION ALL
             SELECT 'foreign', s.name,
                    json_array(f."table", f.on_update, f.on_delete,
                               json_group_array(json_array(f."from", f."to") ORDER BY f.seq))
             FROM main.sqlite_schema s
             JOIN pragma_foreign_key_list(s.name, 'main') f
             WHERE s.type = 'table' AND s.name NOT GLOB 'sqlite_*'
             GROUP BY s.name, f.id"#,
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    let required = match REQUIRED.get() {
        Some(schema) => schema,
        None => {
            let schema = describe(super::Storage::open_in_memory()?.conn())?;
            REQUIRED.get_or_init(|| schema)
        }
    };
    let actual = describe(conn)?;
    if let Some((_, name, _)) = required.difference(&actual).next() {
        return crate::error::invalid(format!(
            "в копии нарушена структура данных ({name}), рабочий бюджет не изменён"
        ));
    }
    Ok(())
}

/// Применить все миграции новее текущей версии схемы.
pub fn migrate(conn: &mut Connection, migrations: &[Migration]) -> Result<()> {
    debug_assert!(
        migrations
            .windows(2)
            .all(|w| w[1].version == w[0].version + 1),
        "версии миграций должны идти подряд"
    );
    let current = super::schema_version(conn)?;
    for m in migrations.iter().filter(|m| m.version > current) {
        let wrap = |source| Error::Migration {
            version: m.version,
            backup: None,
            source,
        };
        let tx = conn.transaction().map_err(wrap)?;
        tx.execute_batch(m.sql).map_err(wrap)?;
        if m.version == 41 && m.name == "statement_repairs" {
            crate::bank_import::own::repair_legacy(&tx).map_err(wrap)?;
            crate::bank_import::late_refunds::repair_legacy(&tx).map_err(wrap)?;
        }
        tx.pragma_update(None, "user_version", m.version)
            .map_err(wrap)?;
        tx.commit().map_err(wrap)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_schema_covers_columns_views_triggers_and_keys() {
        let db = crate::storage::Storage::open_in_memory().unwrap();
        for sql in [
            "ALTER TABLE habit_goal RENAME COLUMN target TO lost",
            "DROP VIEW txn_by_month",
            "DROP TRIGGER invalidate_transfer_decision",
            "DROP TRIGGER invalidate_transfer_decision;
             CREATE TRIGGER invalidate_transfer_decision AFTER UPDATE ON transactions
             BEGIN SELECT 1; END",
            "DROP INDEX uq_occ_reminder",
            "DROP INDEX idx_import_source_purchase_key",
            "DROP INDEX uq_occ_reminder;
             CREATE UNIQUE INDEX uq_occ_reminder ON reminder_occurrences(reminder_id, scheduled_at)
             WHERE source = 'debt'",
            "CREATE TEMP TABLE copied AS SELECT * FROM operation_inclusion;
             DROP TABLE operation_inclusion;
             CREATE TABLE operation_inclusion AS SELECT * FROM copied",
            "DROP TABLE operation_inclusion;
             CREATE TABLE operation_inclusion(
                 transaction_id TEXT NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
                 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                 included INTEGER NOT NULL, UNIQUE(transaction_id, account_id))",
            "DROP TABLE operation_inclusion;
             CREATE TABLE operation_inclusion(
                 transaction_id TEXT NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
                 account_id TEXT NOT NULL, included INTEGER NOT NULL,
                 PRIMARY KEY(transaction_id, account_id))",
        ] {
            db.conn().execute_batch("SAVEPOINT damage").unwrap();
            db.conn().execute_batch(sql).unwrap();
            assert!(check_restored_schema(db.conn()).is_err(), "{sql}");
            db.conn()
                .execute_batch("ROLLBACK TO damage; RELEASE damage")
                .unwrap();
            check_restored_schema(db.conn()).unwrap();
        }
    }

    #[test]
    fn restored_schema_tolerates_different_line_endings() {
        let db = crate::storage::Storage::open_in_memory().unwrap();
        let conn = db.conn();
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE name='analytics_excluded_transactions'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let lf = sql.replace("\r\n", "\n");
        for definition in [&lf, &lf.replace('\n', "\r\n")] {
            conn.execute_batch("DROP VIEW analytics_excluded_transactions")
                .unwrap();
            conn.execute_batch(definition).unwrap();
            check_restored_schema(conn).unwrap();
        }
    }

    #[test]
    fn restored_schema_ignores_performance_indexes_and_unique_index_names() {
        let db = crate::storage::Storage::open_in_memory().unwrap();
        db.conn()
            .execute_batch(
                "DROP INDEX idx_transactions_date_id;
             DROP INDEX uq_occ_reminder;
             CREATE UNIQUE INDEX another_name ON reminder_occurrences(reminder_id, scheduled_at)
             WHERE source = 'reminder';",
            )
            .unwrap();
        check_restored_schema(db.conn()).unwrap();
    }

    #[test]
    fn missing_unique_key_blocks_verification_and_restore_before_any_write() {
        use crate::storage::{backup_to, OpenOptions, Storage};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.db");
        let opts = OpenOptions {
            backup_dir: dir.path().join("copies"),
            keep_backups: 10,
        };
        let damaged = Storage::open_in_memory().unwrap();
        damaged
            .conn()
            .execute("DROP INDEX idx_import_source_purchase_key", [])
            .unwrap();
        backup_to(damaged.conn(), &path).unwrap();
        crate::backups::check_integrity(&path).unwrap();
        assert!(crate::backups::verify(&path).is_err());
        let mut live = Storage::open_in_memory().unwrap();
        live.conn()
            .execute(
                "INSERT INTO settings (key, value) VALUES ('sentinel', 'saved')",
                [],
            )
            .unwrap();
        assert!(live.restore_from(&path, &opts).is_err());
        assert!(!opts.backup_dir.exists());
        assert_eq!(
            crate::settings::get(live.conn(), "sentinel")
                .unwrap()
                .as_deref(),
            Some("saved")
        );
    }
}
