use super::*;
use crate::{
    accounts::{create, tests::input},
    storage::Storage,
};

fn budget() -> Storage {
    let db = Storage::open_in_memory().unwrap();
    crate::categories::seed_defaults(db.conn()).unwrap();
    create(db.conn(), &input("Карта", "debit", "RUB", 4_510_000)).unwrap();
    add_item(db.conn(), "old", "2026-10-25", 10_000, false, false);
    db
}

fn add_item(c: &Connection, id: &str, date: &str, amount: i64, planned: bool, refund: bool) {
    c.execute("INSERT INTO transactions (id,type,date,account_id,amount,category_id,status,created_at,updated_at,refund)
     VALUES (?1,?2,?3,(SELECT id FROM accounts LIMIT 1),?4,(SELECT id FROM categories WHERE kind='expense' LIMIT 1),?5,?3,?3,?6)",
     params![id,if refund {"income"} else {"expense"},date,amount,if planned {"planned"} else {"cleared"},refund]).unwrap();
}

fn shown(c: &Connection, day: &str) -> Expected {
    Expected::from(
        &free_money::preview_purchase(c, day, None, None)
            .unwrap()
            .before,
    )
}
fn visit(db: &mut Storage, day: &str) -> Comparison {
    let request = shown(db.conn(), day);
    observe(db.conn_mut(), day, &request).unwrap().unwrap()
}

#[test]
fn edits_of_seen_rows_are_distinct_from_new_purchases_on_that_same_day() {
    let mut db = budget();
    let day = "2026-11-02";
    add_item(db.conn(), "seen", day, 10_000, false, false);
    let other = create(db.conn(), &input("Карта 2", "debit", "RUB", 0)).unwrap();
    visit(&mut db, day);
    db.conn()
        .execute(
            "UPDATE transactions SET amount=20000,account_id=?1 WHERE id='seen'",
            [other],
        )
        .unwrap();
    add_item(db.conn(), "after", day, 777, false, false);
    let change = visit(&mut db, "2026-11-05");
    let edits = change
        .changes
        .iter()
        .find(|line| line.title == "Поздние правки")
        .unwrap();
    assert_eq!(edits.details.len(), 2);
    let left = &edits.details[0].operations[0];
    let right = &edits.details[1].operations[0];
    assert_eq!(
        (left.before, left.after, left.amount),
        (Some(-10_000), None, 10_000)
    );
    assert_eq!(
        (right.before, right.after, right.amount),
        (None, Some(-20_000), -20_000)
    );
    assert_eq!(left.id.as_deref(), Some("seen"));
    assert_eq!(right.id, left.id);
    let lines: BTreeMap<_, _> = change
        .changes
        .into_iter()
        .map(|line| (line.title, line.amount))
        .collect();
    assert_eq!(lines["Покупки"], -777);
    assert_eq!(lines["Поздние правки"], -10_000);
    assert_eq!(change.delta, Some(-10_777));
}

#[test]
fn history_uses_first_before_and_last_after_even_after_moving_into_current_window() {
    let mut db = budget();
    visit(&mut db, "2026-11-02");
    let c = db.conn();
    c.execute(
        "UPDATE transactions SET date='2026-11-03', amount=30000 WHERE id='old'",
        [],
    )
    .unwrap();
    c.execute("UPDATE transactions SET amount=9999 WHERE id='old'", [])
        .unwrap();
    let shown = visit(&mut db, "2026-11-04");
    assert_eq!(shown.changes.len(), 1);
    assert_eq!(shown.changes[0].title, "Поздние правки");
    assert_eq!(shown.delta, Some(1));
    let details = &shown.changes[0].details[0];
    assert_eq!(details.operations.len(), 1);
    assert_eq!(details.remainder, None);
    let edit = &details.operations[0];
    assert_eq!(edit.id.as_deref(), Some("old"));
    assert_eq!(
        (edit.before, edit.after, edit.amount),
        (Some(-10_000), Some(-9_999), 1)
    );
    assert!(visit(&mut db, "2026-11-04").changes.is_empty());
}

#[test]
fn backdated_insert_and_deletion_use_actual_movements_and_only_existing_links() {
    let mut db = budget();
    let day = "2026-11-02";
    visit(&mut db, day);
    add_item(db.conn(), "late", "2026-10-25", 10_500, false, false);
    db.conn()
        .execute(
            "UPDATE transactions SET amount=10001, payee='Чай' WHERE id='late'",
            [],
        )
        .unwrap();
    let added = visit(&mut db, day);
    let op = &added.changes[0].details[0].operations[0];
    assert_eq!(op.id.as_deref(), Some("late"));
    assert_eq!(op.payee.as_deref(), Some("Чай"));
    assert_eq!(
        (op.before, op.after, op.amount),
        (None, Some(-10_001), -10_001)
    );
    db.conn()
        .execute("DELETE FROM transactions WHERE id='late'", [])
        .unwrap();
    let removed = visit(&mut db, day);
    let op = &removed.changes[0].details[0].operations[0];
    assert!(op.id.is_none());
    assert_eq!(
        (op.before, op.after, op.amount),
        (Some(-10_001), None, 10_001)
    );
    assert_eq!(removed.delta, Some(10_001));
}

#[test]
fn old_snapshot_preserves_totals_without_inventing_operation_details() {
    let mut db = budget();
    let day = "2026-11-02";
    visit(&mut db, day);
    db.conn()
        .execute(
            "UPDATE home_free_view SET snapshot=json_remove(snapshot,'$.checkpoint')",
            [],
        )
        .unwrap();
    db.conn()
        .execute("UPDATE transactions SET amount=17555 WHERE id='old'", [])
        .unwrap();
    let change = visit(&mut db, day);
    assert!(!change.reset);
    assert_eq!(change.delta, Some(-7_555));
    let detail = &change.changes[0].details[0];
    assert!(detail.operations.is_empty());
    assert_eq!(detail.remainder, Some(-7_555));
    db.conn()
        .execute("UPDATE transactions SET amount=17554 WHERE id='old'", [])
        .unwrap();
    let next = visit(&mut db, day);
    assert_eq!(
        next.changes[0].details[0].operations[0].before,
        Some(-17_555)
    );
}

#[test]
fn bounded_drilldown_reconciles_every_cent_of_a_large_batch() {
    let mut db = budget();
    let day = "2026-11-02";
    visit(&mut db, day);
    for i in 0..103 {
        add_item(db.conn(), &format!("t{i}"), day, 123, false, false);
    }
    let change = visit(&mut db, day);
    let detail = &change.changes[0].details[0];
    assert!(change.limited);
    assert_eq!(detail.operations.len(), movements::LIMIT);
    let shown: i64 = detail.operations.iter().map(|op| op.amount).sum();
    assert_eq!(detail.remainder, Some(-369));
    assert_eq!(shown + detail.remainder.unwrap(), -12_669);
    assert_eq!(change.delta, Some(-12_669));
    let again = visit(&mut db, day);
    assert!(again.changes.is_empty());
    assert!(!again.limited);
}

#[test]
fn separates_historical_corrections_and_released_payments() {
    let mut db = budget();
    let first = visit(&mut db, "2026-11-02");
    assert_eq!((first.previous_date, first.current), (None, 4_500_000));
    let c = db.conn();
    add_item(c, "shopping", "2026-11-03", 240_000, false, false);
    add_item(c, "rent", "2026-11-06", 150_000, true, false);
    add_item(c, "return", "2026-11-05", 70_000, false, true);
    c.execute("UPDATE transactions SET amount=20000 WHERE id='old'", [])
        .unwrap();
    let next = visit(&mut db, "2026-11-05");
    assert_eq!(next.previous_date.as_deref(), Some("2026-11-02"));
    assert_eq!(next.current, 4_170_000);
    let entries: BTreeMap<_, _> = next
        .changes
        .iter()
        .map(|line| (line.title.as_str(), line.amount))
        .collect();
    assert_eq!(entries["Поздние правки"], -10_000);
    assert_eq!(entries["Покупки"], -240_000);
    assert_eq!(entries["Возвраты"], 70_000);
    assert_eq!(entries["Предстоящие платежи и поступления"], -150_000);
    assert_eq!(entries.len(), 4);
    db.conn()
        .execute(
            "UPDATE transactions SET status='cleared' WHERE id='rent'",
            [],
        )
        .unwrap();
    let paid = visit(&mut db, "2026-11-06");
    assert_eq!(paid.delta, Some(0));
    assert_eq!(paid.changes.len(), 2);
    assert_eq!(paid.changes.iter().map(|v| v.amount).sum::<i64>(), 0);
    assert!(visit(&mut db, "2026-11-06").changes.is_empty());
    assert_eq!(
        db.conn()
            .query_row("SELECT count(*) FROM home_free_view", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn hidden_stale_and_wrong_day_never_advance_the_snapshot() {
    let mut db = budget();
    let day = "2026-11-02";
    let stale = shown(db.conn(), day);
    visit(&mut db, day);
    add_item(db.conn(), "same", day, 125, false, false);
    let fresh = shown(db.conn(), day);
    assert!(observe(db.conn_mut(), day, &stale).unwrap().is_none());
    assert!(observe(db.conn_mut(), "2026-11-03", &fresh)
        .unwrap()
        .is_none());
    settings::set(db.conn(), "hide_amounts", "1").unwrap();
    assert!(observe(db.conn_mut(), day, &fresh).unwrap().is_none());
    settings::set(db.conn(), "hide_amounts", "0").unwrap();
    let actual = visit(&mut db, day);
    assert_eq!(actual.delta, Some(-125));
    assert_eq!(actual.changes[0].title, "Покупки");
    assert_eq!(Breakdown::default().finish(7).unwrap()[0].amount, 7);
}
