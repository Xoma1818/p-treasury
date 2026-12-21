//! Ядро приложения Kazna.
//!
//! UI вызывает только команды ядра и никогда не пишет SQL; модули ядра
//! обращаются к базе только через [`storage`].

pub mod account_groups;
pub mod accounts;
pub mod assets;
pub mod auto_import;
pub mod backups;
pub mod balance_change;
pub mod bank_analytics;
pub mod bank_import;
pub mod bank_inclusion;
pub mod budget_alerts;
pub mod budget_groups;
pub mod budgets;
pub mod bulk;
pub mod calendar;
pub mod categories;
pub mod cbr;
pub mod checks;
pub mod compare;
pub mod csv_import;
pub mod currencies;
pub mod debts;
pub mod demo;
pub mod error;
pub mod events;
pub mod explain;
pub mod export;
pub mod forecast;
pub mod free_money;
pub mod free_view;
pub mod goals;
pub mod guidance;
pub mod habits;
pub mod history;
pub mod home_figures;
pub mod ids;
pub mod import_log;
pub mod invest;
pub mod loan_calc;
pub mod loan_export;
pub mod money;
pub mod month_review;
pub mod net_worth;
pub mod notes;
pub mod ofx;
pub mod onboarding;
pub mod payoff;
pub mod pdf;
pub mod quick;
pub mod receipts;
pub mod reconciliation;
pub mod refunds;
pub mod reminders;
pub mod reports;
pub mod rules;
pub mod search;
pub mod settings;
pub mod split;
pub mod storage;
pub mod subscriptions;
pub mod tags;
pub mod templates;
pub mod time;
pub mod transactions;
pub mod undo;
pub mod usual;
pub mod vault;
pub mod views;
pub mod wealth;
pub mod year;

pub use error::{Error, Result};
/// Соединение SQLite: тип нужен оболочке приложения для журнала отмены.
pub use rusqlite::Connection;
