use super::*;
use crate::storage::Storage;

const TODAY: &str = "2026-03-01";

fn history() -> Storage {
    let db = Storage::open_in_memory().unwrap();
    db.conn().execute_batch(
        "INSERT INTO accounts(id,name,type,currency_code,opening_date,opening_balance,created_at,updated_at)
            VALUES ('card','Карта','debit','RUB','2026-01-01',1000000,'x','x');
         INSERT INTO categories(id,name,kind,created_at,updated_at) VALUES('cat','Еда','expense','x','x');
         INSERT INTO transactions(id,type,date,account_id,amount,category_id,created_at,updated_at)
         WITH RECURSIVE days(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM days WHERE n<27)
         SELECT 'food'||n,'expense',date('2026-02-01','+'||n||' days'),'card',1000,'cat','x','x' FROM days;",
    ).unwrap();
    db
}

fn split_receipt(c: &Connection) {
    c.execute_batch(
        "INSERT INTO transactions(id,type,date,account_id,amount,category_id,split_id,refund,refund_of,created_at,updated_at) VALUES
            ('p1','expense','2026-02-13','card',30000,'cat','batch',0,NULL,'x','x'),
            ('p2','expense','2026-02-13','card',29000,'cat','batch',0,NULL,'x','x'),
            ('r','income','2026-02-18','card',3000,'cat',NULL,1,'p2','x','x');",
    ).unwrap();
}

#[test]
fn comparison_keeps_cash_and_today_and_removes_net_receipt_once() {
    let db = history();
    let c = db.conn();
    split_receipt(c);
    c.execute_batch(
        "INSERT INTO transactions(id,type,date,account_id,amount,category_id,created_at,updated_at)
         VALUES ('today','expense','2026-03-01','card',500,'cat','x','x');",
    )
    .unwrap();
    let writes = c.total_changes();
    let original = outlook(c, TODAY).unwrap();
    assert!(original.candidates.is_empty() && original.comparison.is_none());
    let picker = outlook_excluding(c, TODAY, &[]).unwrap();
    assert!(picker.comparison.is_none());
    assert_eq!(picker.candidates.len(), 29);
    let big = &picker.candidates[0];
    assert_eq!(big.id, "split:batch");
    assert_eq!((big.amount, big.returned), (56000, 3000));
    assert!(big.suggested);
    assert!(!picker.candidates[1].suggested);
    let result = outlook_excluding(c, TODAY, &[big.id.clone(), big.id.clone()]).unwrap();
    let comparison = result.comparison.unwrap();
    assert_eq!(comparison.removed, 56000);
    let base = result.pace.unwrap();
    let alternative = comparison.pace.unwrap();
    assert_eq!(result.until, "2026-04-01");
    assert_eq!(base.average, original.pace.unwrap().average);
    // 10 000 − 840 − 5 = 9 155 ₽ на карте в обоих сценариях.
    // За март остаётся потратить 31 × 30 − 5 или 31 × 10 − 5 ₽.
    assert_eq!((base.average, base.projected), (3000, 823000));
    assert_eq!((alternative.average, alternative.projected), (1000, 885000));
    assert_eq!(c.total_changes(), writes);
}

#[test]
fn unknown_id_and_too_few_days_do_not_produce_an_estimate() {
    let db = history();
    for selected in [
        vec!["stale".to_string()],
        (0..25).map(|i| format!("food{i}")).collect(),
    ] {
        let out = outlook_excluding(db.conn(), TODAY, &selected).unwrap();
        assert_eq!(out.pace.unwrap().average, 1000);
        let scenario = out.comparison.unwrap();
        assert!(scenario.reason.is_some() && scenario.pace.is_none());
    }
}

#[test]
fn cash_purchase_is_not_a_budget_share_and_exclusions_are_preserved() {
    let db = history();
    let c = db.conn();
    c.execute_batch(
        "INSERT INTO transactions(id,type,date,account_id,amount,category_id,spread_months,spending_excluded,unpaired_own_transfer,created_at,updated_at) VALUES
            ('spread','expense','2026-02-04','card',28000,'cat',3,0,0,'x','x'),
            ('skip','expense','2026-02-04','card',50000,'cat',NULL,1,0,'x','x'),
            ('own','expense','2026-02-04','card',50000,'cat',NULL,0,1,'x','x');",
    ).unwrap();
    let result = outlook_excluding(c, TODAY, &["spread".into()]).unwrap();
    assert_eq!(result.candidates.len(), 29);
    assert_eq!(result.pace.unwrap().average, 2000);
    assert_eq!(result.comparison.unwrap().pace.unwrap().average, 1000);
}

#[test]
fn refund_uses_its_own_exchange_rate_and_missing_rate_prevents_comparison() {
    let db = history();
    let c = db.conn();
    c.execute_batch(
        "INSERT INTO accounts(id,name,type,currency_code,opening_date,opening_balance,created_at,updated_at)
            VALUES ('usd','Доллары','debit','USD','2026-01-01',10000,'x','x');
         INSERT INTO transactions(id,type,date,account_id,amount,category_id,refund,refund_of,created_at,updated_at) VALUES
            ('buy','expense','2026-02-13','usd',350,'cat',0,NULL,'x','x'),
            ('r','income','2026-02-18','usd',100,'cat',1,'buy','x','x');",
    ).unwrap();
    currencies::set_rate(c, "2026-02-18", "USD", "RUB", "84").unwrap();
    let preview = || outlook_excluding(c, TODAY, &["buy".into()]).unwrap();
    let missing = preview();
    assert!(missing.pace.is_none() && missing.comparison.is_none());
    currencies::set_rate(c, "2026-02-13", "USD", "RUB", "80").unwrap();
    let result = preview();
    // 3,50 × 80 − 1 × 84 = 196 ₽.
    let item = &result.candidates[0];
    assert_eq!((item.amount, item.returned), (19600, 8400));
    assert_eq!(result.pace.unwrap().average, 1700);
    assert_eq!(result.comparison.unwrap().pace.unwrap().average, 1000);
}

#[test]
fn weekly_alerts_keep_shared_receipts_and_deduplicate_their_parts() {
    let db = history();
    let c = db.conn();
    split_receipt(c);
    let first = ["split:batch".into(), "p1".into()];
    let second = ["p2".into(), "food0".into()];
    let groups = expand_groups(c, &[&first, &second, &[]]).unwrap();
    assert_eq!(groups[0], ["p1", "p2"]);
    assert_eq!(groups[1], ["food0", "p1", "p2"]);
    assert!(groups[2].is_empty());
    assert_eq!(groups[1], expand_receipts(c, &second).unwrap());
}
