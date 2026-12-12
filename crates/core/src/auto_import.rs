//! Импорт из папки: приложение само забирает новые выписки Сбера и Т-Банка и
//! CSV по шаблону операций (например, из «Загрузок»). Каждый файл разбирается
//! один раз; операции, которые уже есть (та же дата, счёт, тип, сумма и
//! получатель), пропускаются. Выписка идёт на счёт, запомненный при ручном
//! импорте выписки этого банка; пока счёта нет, файл ждёт и берётся, когда он
//! выбран.

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::bank_import;
use crate::{csv_import, import_log, time, Error, Result};

/// Выписка банка, для которого ещё не выбран счёт. Такой файл берётся снова,
/// когда счёт выбран.
const NO_ACCOUNT: &str = "не выбран счёт: загрузите эту выписку один раз через «Импорт операций»";
const NEEDS_ROUNDING_BROKER: &str = "выберите брокерский счёт для округлений в «Импорте операций»";
const NEEDS_REVIEW: &str = "есть возможные совпадения: откройте выписку через «Импорт операций»";

/// Чужой файл: не выписка и не шаблон. Больше не читается.
const NOT_OURS: &str = "чужой файл";
/// Прежние отметки чужого файла: до 0.30 и до новой выгрузки Т-Банка
/// «Operations …» (столбец «Сумма в валюте счёта»). Такие файлы смотрим ещё раз.
const OLD_NOT_OURS: [&str; 2] = ["не выписка", "не выписка и не шаблон"];

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileResult {
    pub name: String,
    pub added: usize,
    /// Строки, связанные с записанными вручную операциями.
    pub linked: usize,
    /// Возможные совпадения на подтверждение.
    pub suggested: usize,
    pub skipped: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub files: Vec<FileResult>,
    pub added: usize,
}

/// Первая строка похожа на шаблон операций: есть «Дата», «Тип», «Счёт», «Сумма».
/// Так узнаётся и CSV, и Excel, в том числе выгрузка операций самой программы.
fn looks_like_template(path: &Path) -> bool {
    use std::io::Read;
    let is_csv = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    let first: Vec<String> = if is_csv {
        // Хватает начала файла: в «Загрузках» бывают файлы на сотни мегабайт.
        let mut bytes = Vec::new();
        let Ok(file) = fs::File::open(path) else {
            return false;
        };
        if file.take(4096).read_to_end(&mut bytes).is_err() {
            return false;
        }
        let text = String::from_utf8_lossy(&bytes);
        let line = text
            .lines()
            .next()
            .unwrap_or("")
            .trim_start_matches('\u{feff}')
            .to_lowercase();
        line.split([';', ','])
            .map(|h| h.trim().trim_matches('"').to_string())
            .collect()
    } else if path
        .extension()
        .is_some_and(|e| ["xlsx", "xls"].iter().any(|x| e.eq_ignore_ascii_case(x)))
    {
        match csv_import::read_table(path) {
            Ok(rows) => rows
                .into_iter()
                .next()
                .unwrap_or_default()
                .iter()
                .map(|h| h.trim().to_lowercase())
                .collect(),
            Err(_) => return false,
        }
    } else {
        return false;
    };
    ["дата", "тип", "счёт", "сумма"]
        .iter()
        .all(|h| first.iter().any(|c| c == h))
}

/// Разобрать новые файлы папки `dir`. Чужие файлы запоминаются и больше не
/// читаются, но в итог не попадают.
pub fn scan(conn: &mut Connection, dir: &Path) -> Result<ScanResult> {
    let mut out = ScanResult::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(out);
    };
    let mut files: Vec<_> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().is_some_and(|x| {
                    ["csv", "pdf", "xlsx", "xls"]
                        .iter()
                        .any(|e| x.eq_ignore_ascii_case(e))
                })
        })
        .collect();
    files.sort();
    for path in files {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let size = meta.len() as i64;
        let modified = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs().to_string())
            .unwrap_or_default();
        let key = path.to_string_lossy().to_string();
        let seen: Option<(Option<String>, bool)> = conn
            .query_row(
                "SELECT error,rounding_checked FROM import_files WHERE path = ?1 AND size = ?2 AND modified = ?3",
                params![key, size, modified],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let mut previous_statement = None;
        let mut res = FileResult {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ..Default::default()
        };
        let retry = match seen.as_ref() {
            None => None,
            Some((Some(e), _))
                if matches!(
                    e.as_str(),
                    NO_ACCOUNT | bank_import::NEED_TRANSFER_CHOICE | NEEDS_ROUNDING_BROKER
                ) =>
            {
                Some(e.as_str())
            }
            // Отмечен до того, как программа научилась читать Excel по
            // шаблону и новую выгрузку Т-Банка: смотрим ещё раз, один раз.
            Some((Some(e), _)) if OLD_NOT_OURS.contains(&e.as_str()) => None,
            Some((None, false)) => {
                if !path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
                {
                    match bank_import::read(&path) {
                        Ok(statement) => {
                            previous_statement = statement.filter(|(bank, ops)| {
                                *bank == bank_import::Bank::Tbank
                                    && ops.iter().any(|op| op.rounding.is_some())
                            });
                        }
                        Err(error) => {
                            res.error = Some(format!("не удалось проверить округления: {error}. Повторим при следующей проверке папки"));
                            out.files.push(res);
                            continue;
                        }
                    }
                }
                if previous_statement.is_none() {
                    conn.execute("UPDATE import_files SET rounding_checked=1 WHERE path=?1 AND size=?2 AND modified=?3", params![key, size, modified])?;
                    continue;
                }
                None
            }
            Some(_) => continue,
        };
        let template = looks_like_template(&path);
        let parsed = if template {
            csv_import::parse(conn, &path).map(|(p, refunds)| {
                Some((
                    None,
                    p,
                    csv_import::Extra {
                        refunds,
                        ..Default::default()
                    },
                ))
            })
        } else {
            match previous_statement
                .map_or_else(|| bank_import::read(&path), |found| Ok(Some(found)))
            {
                Ok(Some((bank, ops))) => bank_import::to_parsed(conn, bank, &ops, None, None)
                    .map(|(p, extra)| Some((Some((bank, ops)), p, extra))),
                Err(Error::Io(error)) => {
                    res.error = Some(format!(
                        "не удалось прочитать файл: {error}. Повторим при следующей проверке папки"
                    ));
                    out.files.push(res);
                    continue;
                }
                // Успешно прочитали файл, но среди поддерживаемых выписок его нет.
                Ok(None) | Err(_) => Ok(None),
            }
        };
        let known = !matches!(parsed, Ok(None));
        match parsed {
            // Файл по шаблону: повторы и возвраты разобраны при чтении.
            Ok(Some((None, parsed, extra))) => {
                res.skipped = parsed.iter().filter(|p| p.input.is_none()).count();
                let tx = conn.transaction()?;
                let s = csv_import::save_rows(
                    &tx,
                    import_log::Origin::Folder,
                    &res.name,
                    None,
                    parsed,
                    &extra.refunds,
                    res.skipped,
                )?;
                tx.commit()?;
                res.added = s.added;
                res.linked = s.linked;
                res.suggested = s.suggested;
            }
            Ok(Some((bank, mut parsed, extra))) => {
                let no_account = parsed
                    .iter()
                    .any(|p| p.row.account_id.is_none() && p.row.error.is_some());
                let waiting_for = if no_account {
                    Some(NO_ACCOUNT)
                } else if parsed
                    .iter()
                    .any(|p| p.row.rounding_currency.is_some() && p.row.error.is_some())
                {
                    Some(NEEDS_ROUNDING_BROKER)
                } else {
                    None
                };
                let rounding_issue = parsed
                    .iter()
                    .find_map(|p| {
                        p.row
                            .error
                            .as_ref()
                            .filter(|message| message.contains("округлен"))
                    })
                    .cloned();
                // Пока решение не изменилось, не повторяем уведомление.
                let has_work = parsed
                    .iter()
                    .any(|p| p.input.is_some() || p.rounding.is_some() || !p.bank_legs.is_empty());
                if !has_work && retry.is_some() && retry == waiting_for {
                    continue;
                }
                // Повторы уже отмечены при разборе: N-я одинаковая строка файла —
                // повтор, только если таких операций записано не меньше N.
                res.skipped = parsed.iter().filter(|p| p.input.is_none()).count();
                if has_work {
                    let tx = conn.transaction()?;
                    bank_import::create_accounts(&tx, &extra.planned_accounts)?;
                    csv_import::create_categories(&tx, &mut parsed, &extra.categories)?;
                    if let Some((bank, ops)) = &bank {
                        bank_import::remember(&tx, *bank, ops, &parsed, None)?;
                    }
                    let complete = extra.all_movements_valid(&parsed);
                    let saved = csv_import::save_rows(
                        &tx,
                        import_log::Origin::Folder,
                        &res.name,
                        bank.as_ref().map(|(b, _)| b.title()),
                        parsed,
                        &extra.refunds,
                        res.skipped,
                    );
                    match saved {
                        Ok(s) => {
                            crate::reconciliation::record_import(
                                &tx,
                                &s,
                                &extra.planned_accounts,
                                complete,
                            )?;
                            tx.commit()?;
                            res.added = s.added;
                            res.linked = s.linked;
                            res.suggested = s.suggested;
                        }
                        Err(Error::Validation(message))
                            if message == import_log::BANK_REVIEW_REQUIRED =>
                        {
                            tx.rollback()?;
                            res.error = Some(NEEDS_REVIEW.into());
                        }
                        Err(e) => return Err(e),
                    }
                }
                if res.error.is_none() {
                    res.error = waiting_for.map(String::from).or(rounding_issue);
                }
            }
            Ok(None) => {}
            Err(e) => res.error = Some(e.to_string()),
        }
        conn.execute(
            "INSERT OR REPLACE INTO import_files (path, size, modified, imported_at, added, skipped, error,rounding_checked)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7,1)",
            params![
                key,
                size,
                modified,
                time::now_utc(),
                res.added as i64,
                res.skipped as i64,
                if known {
                    res.error.clone()
                } else {
                    Some(NOT_OURS.into())
                }
            ],
        )?;
        if known {
            out.added += res.added;
            out.files.push(res);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, AccountInput};
    use crate::storage::Storage;

    #[test]
    fn imports_new_template_files_once_and_skips_duplicates() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        c.execute(
            "INSERT INTO categories (id, name, kind, created_at, updated_at) VALUES ('food', 'Питание', 'expense', '', '')",
            [],
        )
        .unwrap();
        accounts::create(
            c,
            &AccountInput {
                name: "Карта".into(),
                kind: "debit".into(),
                currency_code: "RUB".into(),
                opening_balance: 0,
                opening_date: "2026-01-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap();
        let dir = std::env::temp_dir().join(format!("pt-auto-{}", crate::ids::new_id()));
        fs::create_dir_all(&dir).unwrap();
        let head = "Дата;Тип;Счёт;Сумма;Категория;Получатель\n";
        fs::write(dir.join("a.csv"), format!("{head}01.10.2026;Расход;Карта;100;Продукты;Магнит\n02.10.2026;Расход;Сейф;50;Продукты;X\n")).unwrap();
        fs::write(dir.join("other.csv"), "name,price\nчай,10\n").unwrap();
        fs::write(dir.join("notes.txt"), head).unwrap();

        let r = scan(c, &dir).unwrap();
        assert_eq!(r.added, 1);
        assert_eq!(r.files.len(), 1, "чужой CSV не показывается");
        assert_eq!((r.files[0].added, r.files[0].skipped), (1, 1));
        assert!(
            scan(c, &dir).unwrap().files.is_empty(),
            "второй раз файл не берётся"
        );

        // Та же операция в новом файле — дубль.
        fs::write(
            dir.join("b.csv"),
            format!("{head}01.10.2026;Расход;Карта;100;Продукты;Магнит\n"),
        )
        .unwrap();
        let r = scan(c, &dir).unwrap();
        assert_eq!((r.added, r.files[0].skipped), (0, 1));
        let n: i64 = c
            .query_row("SELECT count(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);

        // Две одинаковые поездки в один день в одном файле — две операции,
        // как при ручном импорте; уже загруженные из прошлого файла — дубли.
        fs::write(
            dir.join("c.csv"),
            format!("{head}03.10.2026;Расход;Карта;65;Продукты;Метро\n03.10.2026;Расход;Карта;65;Продукты;Метро\n01.10.2026;Расход;Карта;100;Продукты;Магнит\n"),
        )
        .unwrap();
        let r = scan(c, &dir).unwrap();
        assert_eq!((r.added, r.files[0].skipped), (2, 1));

        // Excel по шаблону (например, выгрузка «Операций») тоже берётся.
        let sheet = crate::export::Sheet {
            name: "Операции".into(),
            headers: crate::export::TXN_HEADERS
                .iter()
                .map(|h| h.to_string())
                .collect(),
            rows: vec![vec![
                crate::export::Cell::Date("2026-10-05".into()),
                crate::export::Cell::Text("Расход".into()),
                crate::export::Cell::Text("Карта".into()),
                crate::export::Cell::Text("Питание".into()),
                crate::export::Cell::Text("Пятёрочка".into()),
                crate::export::Cell::Empty,
                crate::export::Cell::Money(-12_345, 2),
            ]],
        };
        crate::export::write_xlsx(&dir.join("Operations.xlsx"), &[sheet]).unwrap();
        let r = scan(c, &dir).unwrap();
        assert_eq!(r.files.len(), 1, "{:?}", r.files);
        assert_eq!((r.added, r.files[0].error.clone()), (1, None));
        let amount: i64 = c
            .query_row(
                "SELECT amount FROM transactions WHERE payee = 'Пятёрочка'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(amount, 12_345);

        // Выгрузка всех операций, брошенная в папку той же базы, ничего не удваивает.
        let all = crate::export::transactions_sheet(c, &Default::default()).unwrap();
        crate::export::write_xlsx(&dir.join("Все.xlsx"), &[all]).unwrap();
        let r = scan(c, &dir).unwrap();
        assert_eq!((r.added, r.files[0].skipped), (0, 4), "{:?}", r.files);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bank_statement_goes_to_remembered_account() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        crate::categories::seed_defaults(c).unwrap();
        let card = accounts::create(
            c,
            &AccountInput {
                name: "Т-Банк".into(),
                kind: "debit".into(),
                currency_code: "RUB".into(),
                opening_balance: 0,
                opening_date: "2026-01-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
        fs::copy(src.join("tbank.csv"), dir.path().join("operations.csv")).unwrap();
        fs::copy(src.join("sber-card.pdf"), dir.path().join("Выписка.pdf")).unwrap();
        fs::write(dir.path().join("book.pdf"), b"%PDF-1.4 not a statement").unwrap();

        // Счёт для Т-Банка выбран раньше, для Сбера — нет.
        crate::settings::set(c, "bank_accounts", &format!(r#"{{"tbank":"{card}"}}"#)).unwrap();
        let r = scan(c, dir.path()).unwrap();
        let files: Vec<_> = r
            .files
            .iter()
            .map(|f| (f.name.as_str(), f.added, f.error.is_some()))
            .collect();
        assert_eq!(
            files,
            [("operations.csv", 4, false), ("Выписка.pdf", 0, true)],
            "чужой PDF не показывается"
        );

        // Пока счёт для Сбера не выбран, выписка не берётся и не показывается снова.
        assert!(scan(c, dir.path()).unwrap().files.is_empty());

        // Счёт выбран: та же выписка загружается сама.
        crate::settings::set(
            c,
            "bank_accounts",
            &format!(r#"{{"tbank":"{card}","sber":"{card}"}}"#),
        )
        .unwrap();
        let r = scan(c, dir.path()).unwrap();
        assert_eq!(r.files.len(), 1);
        assert_eq!(r.files[0].name, "Выписка.pdf");
        assert!(r.files[0].added > 0 && r.files[0].error.is_none());
        assert!(
            scan(c, dir.path()).unwrap().files.is_empty(),
            "второй раз не берётся"
        );
    }
}
