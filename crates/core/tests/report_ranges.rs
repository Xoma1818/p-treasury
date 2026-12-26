//! Одна учебная база до и после замены представлений в миграции 0048.

use budget_core::storage::{OpenOptions, Storage, MIGRATIONS};
use budget_core::{accounts, guidance, reports, Connection};
use rusqlite::types::Value;

const EXAMPLE: &str = "
UPDATE settings SET value='31' WHERE key='month_start_day';
INSERT INTO accounts(id,name,type,currency_code,opening_date,opening_balance,include_in_total,created_at,updated_at)
VALUES ('card','Card','debit','RUB','2026-01-01',1000000,1,'x','x'),
       ('save','Savings','savings','RUB','2026-01-01',0,1,'x','x'),
       ('eur','Euro','cash','EUR','2026-01-01',5000,1,'x','x'),
       ('usd','Dollar','cash','USD','2026-01-01',0,0,'x','x');
INSERT INTO categories(id,name,kind,parent_id,spending_excluded,created_at,updated_at)
VALUES ('cat','Food','expense',NULL,0,'x','x'), ('pay','Pay','income',NULL,0,'x','x'),
       ('away','Excluded','expense',NULL,1,'x','x'), ('sub','Child','expense','away',0,'x','x');
INSERT INTO exchange_rates(date,from_code,to_code,rate)
VALUES ('2026-02-26','EUR','RUB','100.5'), ('2026-03-01','EUR','RUB','101.5');
INSERT INTO transactions(id,type,date,account_id,amount,category_id,payee,created_at,updated_at)
WITH RECURSIVE d(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM d WHERE i<27)
SELECT 'day'||i,'expense',date('2026-02-02','+'||i||' days'),'card',1000,'cat',
       CASE WHEN i=26 THEN 'Cafe' END,'x','x' FROM d;
INSERT INTO transactions(id,type,date,account_id,amount,category_id,payee,created_at,updated_at)
VALUES ('double','expense','2026-02-28','card',1000,'cat','Cafe','y','y'),
       ('part','expense','2026-01-31','card',10001,'cat',NULL,'x','x'),
       ('out','expense','2026-02-23','card',2000,'sub',NULL,'x','x'),
       ('in','expense','2026-02-25','card',1800,'sub',NULL,'x','x'),
       ('p1','expense','2026-02-27','card',250,'cat',NULL,'x','x'),
       ('p2','expense','2026-02-27','card',250,'cat',NULL,'x','x'),
       ('one','expense','2026-02-27','card',300,'cat',NULL,'x','x'),
       ('a','expense','2026-02-26','eur',1,'cat',NULL,'x','x'),
       ('b','expense','2026-02-26','eur',1,'cat',NULL,'x','x'),
       ('c','expense','2026-03-01','eur',1,'cat',NULL,'x','x'),
       ('usd','income','2026-02-16','usd',6000,'pay',NULL,'x','x'),
       ('adj','adjustment','2026-02-23','card',-400,NULL,NULL,'x','x'),
       ('salary','income','2026-02-16','card',90000,'pay',NULL,'x','x');
INSERT INTO transactions(id,type,date,account_id,amount,category_id,status,created_at,updated_at)
VALUES ('future','expense','2026-02-25','card',5000,'cat','planned','x','x');
UPDATE transactions SET spread_months=3 WHERE id='part';
UPDATE transactions SET split_id='receipt' WHERE id IN ('p1','p2');
UPDATE transactions SET unpaired_own_transfer=1 WHERE id='one';
INSERT INTO transactions(id,type,date,account_id,amount,to_account_id,to_amount,created_at,updated_at)
VALUES ('transfer','transfer','2026-02-16','card',12000,'save',12000,'x','x');
INSERT INTO transactions(id,type,date,account_id,amount,category_id,refund,refund_of,count_date,created_at,updated_at)
VALUES ('later','income','2026-03-01','card',700,'cat',1,'day10','2026-02-12','x','x'),
       ('without','income','2026-02-24','card',100,'cat',1,NULL,NULL,'x','x'),
       ('rout','income','2026-02-24','card',400,'sub',1,'out',NULL,'x','x'),
       ('rin','income','2026-02-26','card',300,'sub',1,'in','2026-02-25','x','x'),
       ('fx','income','2026-03-01','eur',1,'cat',1,'a','2026-02-26','x','x');
INSERT INTO operation_inclusion VALUES ('in','card',1), ('p1','card',0);
INSERT INTO tags VALUES ('tag','Budget');
INSERT INTO transaction_tags VALUES ('part','tag'), ('day10','tag'), ('a','tag');
INSERT INTO reminders(id,title,start_at,amount,account_id,created_at,updated_at)
VALUES ('valid','Valid','2026-02-23T10:00',1000,'card','x','x'),
       ('stale','Stale','2026-02-24T10:00',2000,'card','x','x');
INSERT INTO reminder_occurrences(id,source,reminder_id,scheduled_at,status,transaction_id,linked_actual_amount,linked_actual_date)
VALUES ('v','reminder','valid','2026-02-23T10:00','done','day21',1000,'2026-02-23'),
       ('s','reminder','stale','2026-02-24T10:00','done','day22',2000,'2026-02-24');
";

fn rows(conn: &Connection, sql: &str) -> Vec<Vec<Value>> {
    let mut stmt = conn.prepare(sql).unwrap();
    let columns = stmt.column_count();
    let result = stmt
        .query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
        .unwrap();
    result.collect::<rusqlite::Result<_>>().unwrap()
}

fn reports_on(conn: &Connection) -> serde_json::Value {
    let changes = conn.total_changes();
    let (from, to, today) = ("2026-02-02", "2026-03-01", "2026-03-02");
    let summary = reports::period_summary(conn, from, to).unwrap();
    // 29 000 за обычные покупки, доля 3 333, 1 800 по явному включению,
    // возвраты 700 + 100 + 300. Евроценты по 100,5 округляем отдельно:
    // 101 + 101 + 102 − 101 по дате учёта возврата.
    assert_eq!(summary.expense, 33_236);
    assert_eq!((summary.income, summary.adjustments), (90_000, -400));
    assert_eq!(summary.missing_rates, ["USD"]);
    let filter = reports::ReportFilter {
        account_id: Some("card".into()),
        tag_id: Some("tag".into()),
    };
    let tagged = reports::by_category_in(conn, "expense", from, to, &filter).unwrap();
    assert_eq!(tagged.total, 3_333 + 1_000 - 700);
    let months = reports::by_month_in(conn, "2026-02", "2026-04", &filter).unwrap();
    assert_eq!(
        months.months.iter().map(|m| m.expense).collect::<Vec<_>>(),
        [3_635, 3_333, 3_333]
    );
    let outlook = guidance::outlook(conn, today).unwrap();
    // Движения без бюджетной доли и действующего напоминания. Возврат
    // одного евроцента 1 марта уменьшает фактический расход на 102.
    assert_eq!(outlook.pace.as_ref().unwrap().average, 1_032);
    let digest = guidance::digest(conn, today).unwrap();
    assert_eq!(digest.week.expense, 8_902);
    assert_eq!(digest.week.prev_expense, 7_000);
    assert_eq!(digest.unusual.len(), 1);
    assert_eq!(digest.unusual[0].payment_ids, ["day26", "double"]);
    assert_eq!(accounts::balance(conn, "card", None).unwrap(), 1_035_499);
    assert_eq!(accounts::balance(conn, "save", None).unwrap(), 12_000);
    assert_eq!(conn.total_changes(), changes);
    serde_json::json!([summary, tagged, months, outlook, digest])
}

#[test]
fn report_ranges_keep_rows_reports_and_old_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reports.db");
    let options = OpenOptions {
        backup_dir: dir.path().join("backups"),
        keep_backups: 1,
    };
    let old = Storage::open_with(&path, &options, &MIGRATIONS[..47]).unwrap();
    old.conn().execute_batch(EXAMPLE).unwrap();
    let before = reports_on(old.conn());
    drop(old);

    let new = Storage::open_with(&path, &options, &MIGRATIONS[..48]).unwrap();
    assert_eq!(new.schema_version().unwrap(), 48);
    let backup = new.pre_migration_backup().unwrap();
    let copy = Storage::open_with(backup, &options, &MIGRATIONS[..47]).unwrap();
    assert_eq!(copy.schema_version().unwrap(), 47);
    for query in [
        "SELECT * FROM transactions ORDER BY id",
        "SELECT * FROM analytics_excluded_transactions ORDER BY id",
        "SELECT * FROM valid_reminder_actual_links ORDER BY occurrence_id",
        "SELECT * FROM txn_by_month ORDER BY id, part",
    ] {
        assert_eq!(rows(new.conn(), query), rows(copy.conn(), query), "{query}");
    }
    assert_eq!(reports_on(new.conn()), before);
    drop(new);
    let reopened = Storage::open_with(&path, &options, &MIGRATIONS[..48]).unwrap();
    assert!(reopened.pre_migration_backup().is_none());
    assert_eq!(reports_on(reopened.conn()), before);
}
