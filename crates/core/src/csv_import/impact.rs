//! Изменение журнала Kazna и фактических остатков при загрузке правильных строк.
//! Применяем обычный план на изолированной копии в памяти. Повтор и новая
//! операция сравниваются на одном и том же состоянии, без служебных записей в базе.

use super::{profiles, BankImportDecision, BankImportDecisions, BankReview};
use crate::{accounts, error::invalid, storage::Storage, transactions, Error, Result};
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
pub struct Changes {
    pub accounts: Vec<AccountChange>,
    pub base_currency: String,
    pub income: i64,
    pub expense: i64,
    pub missing_rates: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Impact {
    /// От исходного бюджета до итога по файлу. В разборе текущую строку пропускаем.
    pub totals: Changes,
    /// Разница между добавлением и пропуском одной спорной строки.
    pub if_added: Option<Changes>,
}

struct Snapshot {
    accounts: Vec<accounts::Account>,
    sums: transactions::Sums,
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

impl Snapshot {
    fn read(conn: &Connection) -> Result<Self> {
        Ok(Self {
            accounts: accounts::list(conn, true)?,
            // Как в журнале «За всё время» без переводов. Возврат уменьшает
            // расход. Связи с покупками из старых загрузок тоже меняют итог.
            sums: transactions::sum_filter(conn, &transactions::Filter::default())?,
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
        let mut missing_rates = self.sums.missing_rates.clone();
        missing_rates.extend_from_slice(&next.sums.missing_rates);
        missing_rates.sort();
        missing_rates.dedup();
        Ok(Changes {
            accounts,
            base_currency: next.sums.base_currency.clone(),
            income: difference(next.sums.income, self.sums.income)?,
            expense: difference(next.sums.expense, self.sums.expense)?,
            missing_rates,
        })
    }
}

/// Держим блокировку рабочей базы только до окончания копирования. Долгий
/// разбор выписки и пересчёт журнала выполняются уже без неё.
pub struct Simulation(Storage);

impl Simulation {
    pub fn capture(db: &Storage) -> Result<Self> {
        let bytes: i64 = db.conn().query_row(
            "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
            [],
            |r| r.get(0),
        )?;
        if bytes > 256 * 1024 * 1024 {
            return invalid("Бюджет слишком большой для расчёта на временной копии");
        }
        let scratch = db.working_copy()?;
        scratch.conn().pragma_update(None, "temp_store", "MEMORY")?;
        transactions::register_lower(scratch.conn())?;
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
        let before = Snapshot::read(self.0.conn())?;
        let mut decisions = review.decisions.clone();
        if let Some(line) = review_line {
            decisions.insert(line, BankImportDecision::Skip);
        }
        let mut simulate = |choices: &BankImportDecisions| -> Result<Snapshot> {
            let tx = self.0.conn_mut().transaction()?;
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
            let after = Snapshot::read(&tx)?;
            tx.rollback()?;
            Ok(after)
        };
        let current = simulate(&decisions)?;
        let if_added = if let Some(line) = review_line {
            decisions.insert(line, BankImportDecision::Add);
            Some(current.changes(&simulate(&decisions)?)?)
        } else {
            None
        };
        Ok(Impact {
            totals: before.changes(&current)?,
            if_added,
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
    fn preview_accepts_nondefault_database_page_size() {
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
        let copy = Simulation::capture(&db).unwrap();
        let size: i64 = copy
            .0
            .conn()
            .query_row("PRAGMA page_size", [], |r| r.get(0))
            .unwrap();
        assert_eq!(size, 8192);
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
        let added = impact.if_added.unwrap();
        assert_eq!(added.expense, 7_360);
        assert_eq!(added.accounts.len(), 2);
        assert!(added.accounts.iter().any(|a| a.delta == -10_000));
        assert!(added.accounts.iter().any(|a| a.delta == 2_640));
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
        assert_eq!(impact.if_added.unwrap().expense, 10_000);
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
