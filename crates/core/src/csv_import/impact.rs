//! Изменение журнала Kazna и фактических остатков при загрузке правильных строк.
//! Применяем обычный план на изолированной копии. Повтор и новая
//! операция сравниваются на одном и том же состоянии, без служебных записей в базе.

use super::{profiles, BankImportDecision, BankImportDecisions, BankReview};
use crate::{accounts, bank_analytics, settings, storage::Storage, transactions, Error, Result};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountChange {
    pub id: String,
    pub name: String,
    pub currency_code: String,
    pub minor_units: u32,
    pub before: i64,
    pub after: i64,
    pub delta: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankChanges {
    pub income: i64,
    pub expense: i64,
    pub missing_rates: Vec<String>,
    pub without_transfers: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    pub accounts: Vec<AccountChange>,
    pub base_currency: String,
    pub income: i64,
    pub expense: i64,
    pub missing_rates: Vec<String>,
    pub bank: Option<BankChanges>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Impact {
    /// От исходного бюджета до итога по файлу с принятыми решениями.
    pub totals: Changes,
    /// Выбор по одной строке относительно её пропуска. До выбора показываем
    /// пример добавления, но в общий итог его пока не включаем.
    pub row: Option<Changes>,
}

struct Snapshot {
    accounts: Vec<accounts::Account>,
    sums: transactions::Sums,
    bank: Option<(bool, transactions::Sums)>,
}

fn difference(after: i64, before: i64) -> Result<i64> {
    // В WebView передаём только целые значения, представимые без потери копеек.
    const MAX_SAFE: u64 = (1 << 53) - 1;
    after
        .checked_sub(before)
        .filter(|value| {
            [before, after, *value]
                .iter()
                .all(|n| n.unsigned_abs() <= MAX_SAFE)
        })
        .ok_or_else(|| Error::Validation("Сумма превышает точность предпросмотра".into()))
}

fn missing_rates(before: &transactions::Sums, after: &transactions::Sums) -> Vec<String> {
    let mut rates = before.missing_rates.clone();
    rates.extend_from_slice(&after.missing_rates);
    rates.sort();
    rates.dedup();
    rates
}

impl Snapshot {
    fn read(conn: &Connection, statement: bool) -> Result<Self> {
        let filter = transactions::Filter::default();
        let bank = if statement {
            // Сверяемся с режимом Главной за всё время. Этот же расчёт
            // учитывает личные исключения, переводы и связанные возвраты.
            let without =
                settings::get(conn, "home_bank_without_transfers")?.as_deref() == Some("1");
            Some((without, bank_analytics::sums(conn, &filter, !without)?.sums))
        } else {
            None
        };
        Ok(Self {
            accounts: accounts::list(conn, true)?,
            // Как в журнале «За всё время» без переводов. Возврат уменьшает
            // расход. Связи с покупками из старых загрузок тоже меняют итог.
            sums: transactions::sum_filter(conn, &filter)?,
            bank,
        })
    }

    fn changes(&self, next: &Self) -> Result<Changes> {
        let balances: BTreeMap<_, _> = self.accounts.iter().map(|a| (&a.id, a.balance)).collect();
        let mut accounts = Vec::new();
        for a in &next.accounts {
            let previous = balances.get(&a.id).copied();
            if previous == Some(a.balance) {
                continue;
            }
            let before = previous.unwrap_or(0);
            accounts.push(AccountChange {
                id: a.id.clone(),
                name: a.name.clone(),
                currency_code: a.currency_code.clone(),
                minor_units: a.minor_units,
                before,
                after: a.balance,
                delta: difference(a.balance, before)?,
            });
        }
        let bank = match (&self.bank, &next.bank) {
            (Some((_, before)), Some((without, after))) => Some(BankChanges {
                income: difference(after.income, before.income)?,
                expense: difference(after.expense, before.expense)?,
                missing_rates: missing_rates(before, after),
                without_transfers: *without,
            }),
            _ => None,
        };
        Ok(Changes {
            accounts,
            base_currency: next.sums.base_currency.clone(),
            income: difference(next.sums.income, self.sums.income)?,
            expense: difference(next.sums.expense, self.sums.expense)?,
            missing_rates: missing_rates(&self.sums, &next.sums),
            bank,
        })
    }
}

fn preview_error(error: Error) -> Error {
    use rusqlite::ErrorCode::{CannotOpen, DiskFull, SystemIoFailure};
    let Error::Db(cause) = &error else {
        return error;
    };
    match cause.sqlite_error_code() {
        Some(DiskFull) => Error::Validation(
            "Недостаточно места для временной копии бюджета. Освободите место на диске и повторите расчёт.".into(),
        ),
        Some(CannotOpen | SystemIoFailure) => Error::Validation(
            "Ошибка доступа к диску. Проверьте доступ к временной папке и повторите расчёт.".into(),
        ),
        _ => error,
    }
}

/// Держим блокировку рабочей базы только до окончания копирования. Долгий
/// разбор выписки и пересчёт журнала выполняются уже без неё.
pub struct Simulation(Connection);

impl Simulation {
    pub fn capture(db: &Storage) -> Result<Self> {
        Self::capture_with_limit(db, 256 * 1024 * 1024)
    }

    fn capture_with_limit(db: &Storage, memory_limit: i64) -> Result<Self> {
        let scratch = db.working_copy(memory_limit).map_err(preview_error)?;
        transactions::register_lower(&scratch)?;
        Ok(Self(scratch))
    }

    pub fn estimate(
        mut self,
        path: &Path,
        account_id: Option<&str>,
        self_id: Option<&str>,
        mapping: Option<&profiles::CsvMapping>,
        review: BankReview<'_>,
        review_line: Option<usize>,
    ) -> Result<Impact> {
        let statement = review.expected_plan.is_some() && mapping.is_none();
        let before = Snapshot::read(&self.0, statement).map_err(preview_error)?;
        let mut decisions = review.decisions.clone();
        if let Some(line) = review_line {
            decisions.entry(line).or_insert(BankImportDecision::Skip);
        }
        let mut simulate = |choices: &BankImportDecisions| -> Result<Snapshot> {
            let tx = self.0.transaction()?;
            if let Some(mapping) = mapping {
                let account =
                    account_id.ok_or_else(|| Error::Validation("Выберите счёт для CSV".into()))?;
                let options = profiles::CsvImportOptions {
                    mapping: mapping.clone(),
                    decisions: choices
                        .iter()
                        .map(|(&line, d)| (line, matches!(d, BankImportDecision::Add)))
                        .collect(),
                };
                let parsed = profiles::reviewed_file(&tx, path, account, &options)?;
                super::apply_parsed(
                    &tx,
                    path,
                    true,
                    parsed,
                    None,
                    None,
                    &BankImportDecisions::new(),
                )?;
            } else {
                let plan = BankReview {
                    decisions: choices,
                    ..review
                };
                let parsed = super::reviewed_file(&tx, path, account_id, self_id, &plan)?;
                let choices = super::repeat_choice::resolve(&tx, &parsed.0, choices)?;
                super::apply_parsed(&tx, path, true, parsed, account_id, self_id, &choices)?;
            }
            let after = Snapshot::read(&tx, statement)?;
            tx.rollback()?;
            Ok(after)
        };
        let current = simulate(&decisions).map_err(preview_error)?;
        let row = if let Some(line) = review_line {
            Some(match review.decisions.get(&line) {
                None => {
                    decisions.insert(line, BankImportDecision::Add);
                    current.changes(&simulate(&decisions).map_err(preview_error)?)?
                }
                Some(BankImportDecision::Skip | BankImportDecision::RememberSkip) => {
                    current.changes(&current)?
                }
                Some(BankImportDecision::Add | BankImportDecision::Link { .. }) => {
                    decisions.insert(line, BankImportDecision::Skip);
                    simulate(&decisions)
                        .map_err(preview_error)?
                        .changes(&current)?
                }
            })
        } else {
            None
        };
        Ok(Impact {
            totals: before.changes(&current)?,
            row,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{accounts::tests::input, categories, csv_import, currencies};
    use std::fs;

    fn setup() -> Storage {
        let db = Storage::open_in_memory().unwrap();
        categories::seed_defaults(db.conn()).unwrap();
        db
    }

    fn estimate(
        db: &Storage,
        file: &Path,
        expected_plan: Option<&str>,
        decisions: &BankImportDecisions,
        review_line: Option<usize>,
    ) -> Result<Impact> {
        let changes = db.conn().total_changes();
        let result = Simulation::capture(db)?.estimate(
            file,
            None,
            None,
            None,
            BankReview {
                restore_archived_accounts: false,
                expected_plan,
                decisions,
                overrides: &BTreeMap::new(),
            },
            review_line,
        );
        assert_eq!(db.conn().total_changes(), changes);
        result
    }

    #[test]
    fn both_copies_preserve_page_size_and_read_committed_wal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("budget.sqlite");
        Connection::open(&path)
            .unwrap()
            .execute_batch("PRAGMA page_size=8192; VACUUM;")
            .unwrap();
        let options = crate::storage::OpenOptions {
            backup_dir: dir.path().to_path_buf(),
            keep_backups: 1,
        };
        let db = Storage::open(&path, &options).unwrap();
        db.conn()
            .execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        let disk = fs::read(&path).unwrap();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 80_000)).unwrap();
        for (limit, mode) in [(i64::MAX, "memory"), (0, "delete")] {
            let copy = Simulation::capture_with_limit(&db, limit).unwrap();
            let size: i64 = copy
                .0
                .query_row("PRAGMA page_size", [], |r| r.get(0))
                .unwrap();
            let journal: String = copy
                .0
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(size, 8192);
            assert_eq!(journal, mode);
            assert_eq!(accounts::balance(&copy.0, &card, None).unwrap(), 80_000);
            assert!(db.conn().is_autocommit());
        }
        assert_eq!(fs::read(path).unwrap(), disk);
    }

    // Уменьшаем порог только в тесте. Оставляем несколько страниц для обычных
    // вставок. Триггер на выбранном шаге вызывает настоящий SQLITE_FULL.
    fn full_copy(db: &Storage, target: &str) -> Simulation {
        let copy = Simulation::capture_with_limit(db, 0).unwrap();
        let pages: i64 = copy
            .0
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .unwrap();
        copy.0
            .execute_batch(&format!(
                "CREATE TABLE padding(value BLOB);
                 CREATE TRIGGER fill_copy AFTER INSERT ON {target} BEGIN
                     INSERT INTO padding VALUES (zeroblob(1048576));
                 END;
                 PRAGMA max_page_count={};",
                pages + 8
            ))
            .unwrap();
        copy
    }

    fn estimate_file(
        copy: Simulation,
        file: &Path,
        self_id: Option<&str>,
        expected_plan: Option<&str>,
    ) -> Result<Impact> {
        copy.estimate(
            file,
            None,
            self_id,
            None,
            BankReview {
                restore_archived_accounts: false,
                expected_plan,
                decisions: &BTreeMap::new(),
                overrides: &BTreeMap::new(),
            },
            None,
        )
    }

    #[test]
    fn disk_full_during_estimate_leaves_source_intact_and_allows_retry() {
        let db = setup();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 80_000)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("операции.csv");
        fs::write(
            &file,
            "Дата;Тип;Счёт;Сумма;Категория;Получатель;Счёт зачисления\n\
            01.10.2026;Расход;Карта;100;Питание;Маркет;\n\
            02.10.2026;Возврат;Карта;25;Питание;Маркет;\n",
        )
        .unwrap();
        let changes = db.conn().total_changes();
        let run = |copy| estimate_file(copy, &file, None, None);
        for target in [
            "transactions WHEN NEW.refund=0",
            "transactions WHEN NEW.refund=1",
        ] {
            let error = run(full_copy(&db, target)).unwrap_err();
            assert!(error.to_string().contains("Недостаточно места"), "{error}");
            assert_eq!(db.conn().total_changes(), changes);
            assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), 80_000);
            assert!(crate::import_log::history(db.conn(), 1).unwrap().is_empty());
        }
        let retry = run(Simulation::capture_with_limit(&db, 0).unwrap()).unwrap();
        assert_eq!((retry.totals.expense, retry.totals.income), (7_500, 0));
        assert_eq!(retry.totals.accounts[0].after, 72_500);
        assert_eq!(db.conn().total_changes(), changes);
        assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), 80_000);
    }

    #[test]
    fn disk_full_while_converting_existing_rows_preserves_import_history() {
        let mut db = setup();
        accounts::create(db.conn(), &input("Premium", "debit", "RUB", 0)).unwrap();
        let savings =
            accounts::create(db.conn(), &input("Накопительный", "debit", "RUB", 0)).unwrap();
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tbank-operations-analytics.csv");
        let saved = csv_import::import_with(db.conn_mut(), &file, false, None, Some("")).unwrap();
        let changes = db.conn().total_changes();
        let plan = csv_import::preview_with(db.conn(), &file, None, Some(&savings)).unwrap();
        assert_eq!(plan.to_transfers, 3);
        let digest = plan.bank_plan_digest.as_deref();
        let run = |copy| estimate_file(copy, &file, Some(&savings), digest);
        let error = run(full_copy(&db, "import_converts")).unwrap_err();
        assert!(error.to_string().contains("Недостаточно места"), "{error}");
        let history = crate::import_log::history(db.conn(), 2).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, saved.import_id);
        assert_eq!(history[0].present, 9);
        assert_eq!(accounts::balance(db.conn(), &savings, None).unwrap(), 0);
        let retry = run(Simulation::capture_with_limit(&db, 0).unwrap()).unwrap();
        assert_eq!(retry.totals.accounts.len(), 1);
        assert_eq!(retry.totals.accounts[0].id, savings);
        assert_eq!(retry.totals.accounts[0].delta, 7_252_100);
        assert_eq!(db.conn().total_changes(), changes);
    }

    #[test]
    fn estimate_matches_actual_transfer_refund_and_rows_without_errors() {
        let mut db = setup();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 80_000)).unwrap();
        let cash = accounts::create(db.conn(), &input("Кошелёк", "cash", "RUB", 0)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("операции.csv");
        fs::write(
            &file,
            "Дата;Тип;Счёт;Сумма;Категория;Получатель;Счёт зачисления\n\
            01.10.2026;Расход;Карта;100;Питание;Маркет;\n\
            02.10.2026;Возврат;Карта;25;Питание;Маркет;\n\
            03.10.2026;Перевод;Карта;30;;;Кошелёк\n\
            04.10.2026;Доход;Карта;50;Зарплата;;\n\
            31.09.2026;Расход;Карта;600;Питание;Маркет;",
        )
        .unwrap();
        let plan = csv_import::preview(db.conn(), &file, None).unwrap();
        assert_eq!(plan.errors, 1);
        let impact = estimate(&db, &file, None, &BTreeMap::new(), None)
            .unwrap()
            .totals;
        assert!(impact.bank.is_none());
        assert_eq!((impact.expense, impact.income), (7_500, 5_000));
        assert_eq!(impact.accounts.len(), 2);
        let row = impact.accounts.iter().find(|a| a.id == card).unwrap();
        assert_eq!((row.before, row.after, row.delta), (80_000, 74_500, -5_500));
        assert_eq!(
            impact.accounts.iter().find(|a| a.id == cash).unwrap().delta,
            3_000
        );
        assert!(csv_import::import(db.conn_mut(), &file, false, None).is_err());
        let saved = csv_import::import(db.conn_mut(), &file, true, None).unwrap();
        assert_eq!(saved.added, 4);
        for a in impact.accounts {
            assert_eq!(accounts::balance(db.conn(), &a.id, None).unwrap(), a.after);
        }
        let repeat = estimate(&db, &file, None, &BTreeMap::new(), None)
            .unwrap()
            .totals;
        assert_eq!((repeat.income, repeat.expense), (0, 0));
        assert!(repeat.accounts.is_empty());
    }

    #[test]
    fn time_conflict_choices_include_the_rounding_only_when_added() {
        let mut db = setup();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("выписка.csv");
        let text = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике;Округление;Сумма операции с округлением\n\
            Карта;04.10.2026 10:59:59;-73,60;RUB;Кафе;Кофейня;Ок;Да;26,40;-100,00\n";
        fs::write(&file, text).unwrap();
        csv_import::import(db.conn_mut(), &file, false, None).unwrap();
        fs::write(&file, text.replace("10:59:59", "11:00:00")).unwrap();
        let plan = csv_import::preview(db.conn(), &file, None).unwrap();
        let digest = plan.bank_plan_digest.as_deref();
        let line = plan.rows[0].line;
        let impact = estimate(&db, &file, digest, &BTreeMap::new(), Some(line)).unwrap();
        assert!(impact.totals.accounts.is_empty());
        assert_eq!(impact.totals.expense, 0);
        let added = impact.row.unwrap();
        assert_eq!(added.expense, 7_360);
        assert_eq!(added.accounts.len(), 2);
        assert!(added.accounts.iter().any(|a| a.delta == -10_000));
        assert!(added.accounts.iter().any(|a| a.delta == 2_640));
        let remembered = [(line, BankImportDecision::RememberSkip)].into();
        let skipped = estimate(&db, &file, digest, &remembered, Some(line)).unwrap();
        assert!(skipped.totals.accounts.is_empty());
        assert_eq!(skipped.row.unwrap().expense, 0);
        assert_eq!(
            db.conn()
                .query_row("SELECT count(*) FROM statement_skip", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        let decision = [(line, BankImportDecision::Add)].into();
        let total = estimate(&db, &file, digest, &decision, None)
            .unwrap()
            .totals;
        assert_eq!(total.expense, added.expense);
        assert!(estimate(&db, &file, Some("устарел"), &decision, None).is_err());
        csv_import::import_with_decisions(
            db.conn_mut(),
            &file,
            false,
            None,
            None,
            digest,
            &decision,
        )
        .unwrap();
        for a in total.accounts {
            assert_eq!(accounts::balance(db.conn(), &a.id, None).unwrap(), a.after);
        }
    }

    #[test]
    fn manual_purchase_choice_changes_only_the_selected_row_against_skip() {
        let mut db = setup();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 100_000)).unwrap();
        let manual = transactions::TxnInput {
            account_id: card.clone(),
            kind: "expense".into(),
            date: "2026-10-04".into(),
            amount: 7_360,
            category_id: Some(
                db.conn()
                    .query_row(
                        "SELECT id FROM categories WHERE name='Питание' LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap(),
            ),
            payee: Some("Кофе".into()),
            note: None,
            to_account_id: None,
            to_amount: None,
        };
        let id = transactions::create(db.conn(), &manual).unwrap();
        transactions::create(db.conn(), &manual).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("связать.csv");
        fs::write(&file, "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике;Округление;Сумма операции с округлением\n\
            Карта;04.10.2026 10:00:00;-73,60;RUB;Кафе;Кофейня;Ок;Да;26,40;-100,00\n\
            Карта;05.10.2026 10:00:00;25,20;RUB;Доход;Премия;Ок;Да;;\n").unwrap();
        let plan = csv_import::preview(db.conn(), &file, None).unwrap();
        let digest = plan.bank_plan_digest.as_deref();
        let line = plan.rows[0].line;
        assert_eq!((plan.doubtful, plan.rows[0].maybe), (1, 2));
        let choice = |action| estimate(&db, &file, digest, &[(line, action)].into(), Some(line));
        let skip = choice(BankImportDecision::Skip).unwrap();
        assert_eq!((skip.totals.income, skip.totals.expense), (2_520, 0));
        let row = skip.row.unwrap();
        assert!(row.accounts.is_empty());
        assert_eq!(
            (row.income, row.expense, row.bank.unwrap().expense),
            (0, 0, 0)
        );

        let add = choice(BankImportDecision::Add).unwrap();
        let row = add.row.unwrap();
        assert_eq!(
            (row.income, row.expense, row.bank.unwrap().expense),
            (0, 7_360, 7_360)
        );
        assert!(row
            .accounts
            .iter()
            .any(|a| a.id == card && a.delta == -10_000));
        assert!(row.accounts.iter().any(|a| a.delta == 2_640));
        assert_eq!((add.totals.income, add.totals.expense), (2_520, 7_360));

        let link = BankImportDecision::Link { transaction_id: id };
        let linked = choice(link.clone()).unwrap();
        let row = linked.row.unwrap();
        assert_eq!(
            (row.income, row.expense, row.bank.unwrap().expense),
            (0, 0, 7_360)
        );
        assert_eq!(row.accounts.len(), 2);
        assert!(row
            .accounts
            .iter()
            .any(|a| a.id == card && a.delta == -2_640));
        assert!(row.accounts.iter().any(|a| a.delta == 2_640));
        assert_eq!((linked.totals.income, linked.totals.expense), (2_520, 0));
        assert!(linked
            .totals
            .accounts
            .iter()
            .any(|a| a.id == card && a.delta == -120));

        let invalid = BankImportDecision::Link {
            transaction_id: "missing".into(),
        };
        assert!(choice(invalid.clone()).is_err());
        assert!(csv_import::import_with_decisions(
            db.conn_mut(),
            &file,
            false,
            None,
            None,
            digest,
            &[(line, invalid)].into()
        )
        .is_err());
        assert_eq!(accounts::list(db.conn(), true).unwrap().len(), 1);
        assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), 85_280);
        assert_eq!(
            db.conn()
                .query_row("SELECT count(*) FROM import_batches", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );

        let saved = csv_import::import_with_decisions(
            db.conn_mut(),
            &file,
            false,
            None,
            None,
            digest,
            &[(line, link)].into(),
        )
        .unwrap();
        assert_eq!((saved.linked, saved.added), (1, 2));
        for a in linked.totals.accounts {
            assert_eq!(accounts::balance(db.conn(), &a.id, None).unwrap(), a.after);
        }
        let journal = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
        assert_eq!((journal.income, journal.expense), (2_520, 14_720));
        let bank = bank_analytics::sums(db.conn(), &Default::default(), true)
            .unwrap()
            .sums;
        assert_eq!((bank.income, bank.expense), (2_520, 7_360));
    }

    #[test]
    fn updating_statement_flags_changes_bank_only_and_respects_personal_exclusions() {
        let mut db = setup();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("отметки.csv");
        let original = "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике\n\
            Карта;04.10.2026 10:00:00;-73,60;RUB;Кафе;Кофейня;Ок;Да\n\
            Карта;05.10.2026 11:00:00;125;RUB;Доход;Премия;Ок;Нет\n\
            Карта;06.10.2026 12:00:00;-30;RUB;Кафе;Пекарня;Ок;Нет\n";
        fs::write(&file, original).unwrap();
        csv_import::import(db.conn_mut(), &file, false, None).unwrap();
        let excluded: String = db
            .conn()
            .query_row("SELECT id FROM transactions WHERE amount=3000", [], |row| {
                row.get(0)
            })
            .unwrap();
        crate::bank_inclusion::set(db.conn_mut(), &excluded, None, Some(false)).unwrap();
        settings::set(db.conn(), "home_bank_without_transfers", "1").unwrap();
        fs::write(
            &file,
            original
                .replace(";Нет", ";Да")
                .replace("Кофейня;Ок;Да", "Кофейня;Ок;Нет"),
        )
        .unwrap();
        let plan = csv_import::preview(db.conn(), &file, None).unwrap();
        assert_eq!((plan.duplicates, plan.analytics_rows), (3, 3));
        let digest = plan.bank_plan_digest.as_deref();
        let delta = estimate(&db, &file, digest, &BTreeMap::new(), None)
            .unwrap()
            .totals;
        assert!(delta.accounts.is_empty());
        assert_eq!((delta.expense, delta.income), (0, 0));
        let bank = delta.bank.unwrap();
        assert!(bank.without_transfers);
        assert_eq!((bank.expense, bank.income), (-7_360, 12_500));
        let read = |db: &Storage| {
            let ordinary = transactions::sum_filter(db.conn(), &Default::default()).unwrap();
            let bank = bank_analytics::sums(db.conn(), &Default::default(), false)
                .unwrap()
                .sums;
            (ordinary.expense, ordinary.income, bank.expense, bank.income)
        };
        assert_eq!(read(&db), (7_360, 12_500, 7_360, 0));
        let saved = csv_import::import_with_review(db.conn_mut(), &file, false, None, None, digest)
            .unwrap();
        assert_eq!((saved.added, saved.analytics_rows), (0, 3));
        assert_eq!(read(&db), (7_360, 12_500, 0, 12_500));
        let repeated = csv_import::preview(db.conn(), &file, None).unwrap();
        let delta = estimate(
            &db,
            &file,
            repeated.bank_plan_digest.as_deref(),
            &BTreeMap::new(),
            None,
        )
        .unwrap()
        .totals;
        let bank = delta.bank.unwrap();
        assert_eq!((bank.expense, bank.income), (0, 0));
    }

    #[test]
    fn bank_changes_use_original_currency_scale_and_rate_on_the_statement_date() {
        let db = setup();
        accounts::create(db.conn(), &input("Иены", "debit", "JPY", 0)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("иены.csv");
        fs::write(&file, "Имя счёта;Дата операции;Сумма в валюте счёта;Валюта счёта;Категория;Описание;Статус;Учёт в аналитике\n\
            Иены;04.10.2026 10:00:00;-123;JPY;Кафе;Обед;Ок;Да\n").unwrap();
        let plan = csv_import::preview(db.conn(), &file, None).unwrap();
        let delta = || {
            estimate(
                &db,
                &file,
                plan.bank_plan_digest.as_deref(),
                &BTreeMap::new(),
                None,
            )
            .unwrap()
            .totals
        };
        let missing = delta();
        assert_eq!(missing.bank.unwrap().missing_rates, ["JPY"]);
        assert_eq!(
            (missing.accounts[0].minor_units, missing.accounts[0].delta),
            (0, -123)
        );
        currencies::set_rate(db.conn(), "2026-10-04", "JPY", "RUB", "0.60").unwrap();
        currencies::set_rate(db.conn(), "2026-10-05", "JPY", "RUB", "0.70").unwrap();
        let known = delta();
        let bank = known.bank.unwrap();
        assert!(bank.missing_rates.is_empty());
        assert_eq!((known.expense, bank.expense), (7_380, 7_380));
    }

    #[test]
    fn both_legs_move_account_balances_once_without_spending() {
        let db = setup();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("перевод.csv");
        fs::write(&file, "Имя счёта;Номер карты;Дата операции;Сумма в валюте счёта;Валюта счёта;Статус;Категория;Описание;Учёт в аналитике\n\
            Карта;*1001;01.10.2026 10:00:00;-300;RUB;Ок;Переводы;Между своими счетами;Да\n\
            Резерв;*1002;01.10.2026 10:00:00;300;RUB;Ок;Переводы;Между своими счетами;Да").unwrap();
        let plan = csv_import::preview(db.conn(), &file, None).unwrap();
        let impact = estimate(
            &db,
            &file,
            plan.bank_plan_digest.as_deref(),
            &BTreeMap::new(),
            None,
        )
        .unwrap()
        .totals;
        assert_eq!((impact.expense, impact.income), (0, 0));
        settings::set(db.conn(), "home_bank_without_transfers", "1").unwrap();
        let without = estimate(
            &db,
            &file,
            plan.bank_plan_digest.as_deref(),
            &BTreeMap::new(),
            None,
        )
        .unwrap()
        .totals
        .bank
        .unwrap();
        assert!(without.without_transfers);
        assert_eq!((without.expense, without.income), (0, 0));
        assert_eq!(impact.accounts.len(), 2);
        assert!(impact
            .accounts
            .iter()
            .any(|a| a.name == "Карта" && a.delta == -30_000));
        assert!(impact
            .accounts
            .iter()
            .any(|a| a.name == "Резерв" && a.delta == 30_000));
        assert!(accounts::list(db.conn(), true).unwrap().is_empty());
    }

    #[test]
    fn mapped_csv_respects_a_previous_choice_when_previewing_the_next_row() {
        let mut db = setup();
        let card = accounts::create(db.conn(), &input("Карта", "debit", "RUB", 0)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("первая.csv");
        let next = dir.path().join("вторая.csv");
        fs::write(
            &file,
            "Дата;Сумма;Заметка\n05.10.2026;-500;Такси\n06.10.2026;-100;Кофе\n",
        )
        .unwrap();
        fs::copy(&file, &next).unwrap();
        let sample = profiles::inspect(&file, None, None).unwrap();
        let options = profiles::CsvImportOptions {
            mapping: profiles::CsvMapping {
                headers: sample.headers,
                encoding: sample.encoding,
                delimiter: sample.delimiter,
                date_format: profiles::DateFormat::Standard,
                date: 0,
                amount: profiles::AmountColumn::Signed { column: 1 },
                payee: None,
                note: Some(2),
                currency: None,
            },
            decisions: BTreeMap::new(),
        };
        profiles::import(db.conn_mut(), &file, false, &card, &options).unwrap();
        let plan = profiles::preview(db.conn(), &next, &card, &options.mapping).unwrap();
        assert_eq!(plan.doubtful, 2);
        let impact = Simulation::capture(&db)
            .unwrap()
            .estimate(
                &next,
                Some(&card),
                None,
                Some(&options.mapping),
                BankReview {
                    decisions: &[(plan.rows[0].line, BankImportDecision::Add)].into(),
                    overrides: &BTreeMap::new(),
                    expected_plan: None,
                    restore_archived_accounts: false,
                },
                Some(plan.rows[1].line),
            )
            .unwrap();
        assert_eq!(impact.totals.expense, 50_000);
        assert_eq!(impact.row.unwrap().expense, 10_000);
        assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), -60_000);
    }

    #[test]
    fn currency_without_rate_keeps_native_balance_and_flags_incomplete_totals() {
        let db = setup();
        accounts::create(db.conn(), &input("Валюта", "debit", "USD", 0)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("валюта.csv");
        fs::write(
            &file,
            "Дата;Тип;Счёт;Сумма;Категория;Валюта\n\
            01.10.2026;Расход;Валюта;20;Питание;USD\n",
        )
        .unwrap();
        let total = || {
            estimate(&db, &file, None, &BTreeMap::new(), None)
                .unwrap()
                .totals
        };
        let missing = total();
        assert_eq!(missing.missing_rates, ["USD"]);
        assert_eq!(missing.accounts[0].delta, -2_000);
        currencies::set_rate(db.conn(), "2026-10-01", "USD", "RUB", "90").unwrap();
        let with_rate = total();
        assert!(with_rate.missing_rates.is_empty());
        assert_eq!(with_rate.expense, 180_000);
        assert_eq!(with_rate.accounts[0].delta, -2_000);
    }
}
