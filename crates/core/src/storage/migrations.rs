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
];

pub const LATEST_VERSION: i64 = MIGRATIONS[MIGRATIONS.len() - 1].version;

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
