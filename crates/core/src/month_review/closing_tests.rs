use super::tests::txn;
use super::*;
use crate::accounts::{self, tests::input};
use crate::bank_analytics::{self, BankLeg};
use crate::refunds::{self, RefundInput};
use crate::storage::{migrate, Storage, MIGRATIONS};
use crate::{categories, currencies, settings, transactions, undo};

const MONTH: &str = "2026-11";
const TODAY: &str = "2026-12-10";

fn setup(currency: &str) -> (Storage, String) {
    let db = Storage::open_in_memory().unwrap();
    let c = db.conn();
    categories::seed_defaults(c).unwrap();
    let card = accounts::create(c, &input("Карта", "debit", currency, 2_000_000)).unwrap();
    c.execute(
        "INSERT INTO import_batches(id, created_at, origin, file_name)
         VALUES ('batch','2026-11-30','manual','учебная.csv')",
        [],
    )
    .unwrap();
    (db, card)
}

fn comparison(c: &Connection) -> MonthComparison {
    get(c, MONTH, TODAY).unwrap().comparison.unwrap()
}

fn leg(card: &str, amount: i64, category: &str) -> BankLeg {
    BankLeg {
        account_id: card.into(),
        date: "2026-11-06".into(),
        signed_amount: amount,
        category: category.into(),
        in_analytics: Some(true),
        source_stamp: None,
    }
}

#[test]
fn later_credit_keeps_its_date_and_bank_counts_it_once_at_purchase() {
    let (db, card) = setup("RUB");
    let c = db.conn();
    let purchase = txn(c, "expense", "2026-11-07", &card, 1_000_000);
    let source = leg(&card, -1_000_000, "Покупка");
    bank_analytics::save_leg(c, &purchase, &source, "batch").unwrap();
    c.execute(
        "UPDATE transactions SET payee='Частное имя',note='Личное описание' WHERE id=?1",
        [&purchase],
    )
    .unwrap();
    close(c, MONTH, TODAY, Some("ноябрь")).unwrap();
    let saved: String = c
        .query_row(
            "SELECT closing_snapshot FROM month_reviews WHERE month=?1",
            [MONTH],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!saved.contains("Частное имя") && !saved.contains("Личное описание"));
    let written = c.total_changes();
    bank_analytics::save_leg(c, &purchase, &source, "batch").unwrap();
    assert!(comparison(c).changes.is_empty());
    assert_eq!(c.total_changes(), written, "повтор и чтение не пишут");
    let refund = refunds::create(
        c,
        &RefundInput {
            of: purchase.clone(),
            date: "2026-12-09".into(),
            amount: 100_000,
            account_id: None,
            in_purchase_month: false,
            note: None,
        },
    )
    .unwrap();
    close(c, MONTH, TODAY, Some("повтор")).unwrap();
    let current = comparison(c);
    let old = current.before.unwrap();
    assert_eq!(
        (old.report.expense, old.bank.expense),
        (1_000_000, 1_000_000)
    );
    assert_eq!(
        (current.now.report.expense, current.now.bank.expense),
        (1_000_000, 900_000)
    );
    assert_eq!(current.changes.len(), 1);
    let item = &current.changes[0];
    assert!(item.ids.contains(&purchase) && item.ids.contains(&refund));
    assert_eq!(item.bank_date.as_deref(), Some("2026-11-06"));
    assert_eq!(item.date, "2026-11-07");
    assert_eq!(item.refund_dates, ["2026-12-09"]);
    assert_eq!(
        accounts::balance(c, &card, Some("2026-11-30")).unwrap(),
        1_000_000
    );
    assert_eq!(accounts::balance(c, &card, Some(TODAY)).unwrap(), 1_100_000);
    assert_eq!(
        get(c, MONTH, TODAY).unwrap().note.as_deref(),
        Some("ноябрь")
    );
    reopen(c, MONTH).unwrap();
    assert!(comparison(c).before.is_none());
    close(c, MONTH, TODAY, None).unwrap();
    assert_eq!(comparison(c).before.unwrap().bank.expense, 900_000);
    assert!(comparison(c).changes.is_empty());
}

#[test]
fn categories_and_transfer_rules_explain_changes_without_touching_movements() {
    let (db, card) = setup("RUB");
    let c = db.conn();
    let buy = txn(c, "expense", "2026-11-06", &card, 12345);
    let category = transactions::get(c, &buy).unwrap().category_id.unwrap();
    let payment = txn(c, "income", "2026-11-06", &card, 6001);
    c.execute(
        "UPDATE transactions SET payee='Перевод от другого человека' WHERE id=?1",
        [&payment],
    )
    .unwrap();
    bank_analytics::save_leg(c, &payment, &leg(&card, 6001, "Переводы"), "batch").unwrap();
    close(c, MONTH, TODAY, None).unwrap();
    settings::set(c,"bank_transfer_settings",r#"{"toOwnBank":true,"toPeople":true,"toMarketplace":true,"fromOwnBank":true,"fromPeople":false}"#).unwrap();
    categories::set_spending_excluded(c, &category, true).unwrap();
    let current = comparison(c);
    let old = current.before.unwrap();
    assert_eq!((old.bank.income, current.now.bank.income), (6001, 0));
    assert_eq!((old.report.expense, current.now.report.expense), (12345, 0));
    assert_eq!(current.now.report.income, 6001);
    assert_eq!(current.changes.len(), 2);
    assert!(
        current
            .changes
            .iter()
            .any(|r| r.ids.contains(&payment)
                && r.reasons.contains(&"Изменились настройки переводов"))
    );
    assert!(current
        .changes
        .iter()
        .any(|r| r.ids.contains(&buy) && r.reasons.contains(&"Категория исключена из расходов")));
    assert_eq!(accounts::balance(c, &card, None).unwrap(), 1_993_656);
    transactions::delete(c, &buy).unwrap();
    assert!(comparison(c)
        .changes
        .iter()
        .any(|r| r.ids.is_empty() && r.report_before.expense == 12345));
}

#[test]
fn saved_scope_keeps_selected_accounts_and_budget_dates() {
    let (db, card) = setup("RUB");
    let c = db.conn();
    let other = accounts::create(c, &input("Б", "cash", "RUB", 0)).unwrap();
    settings::set(c, "month_start_day", "25").unwrap();
    txn(c, "expense", "2026-10-25", &card, 101);
    txn(c, "income", "2026-11-24", &card, 400);
    txn(c, "expense", "2026-11-25", &card, 700);
    txn(c, "expense", "2026-10-25", &other, 800);
    let ids = Some(std::slice::from_ref(&card));
    let preview = get_for_accounts(c, MONTH, TODAY, ids).unwrap();
    assert_eq!(preview.expense, 901);
    assert_eq!(preview.comparison.unwrap().now.report.expense, 101);
    close_for_accounts(c, MONTH, TODAY, None, ids).unwrap();
    settings::set(c, "month_start_day", "1").unwrap();
    txn(c, "expense", "2026-11-15", &other, 123);
    let current = comparison(c);
    assert_eq!(current.now.account_ids, [card]);
    assert_eq!(current.now.start, "2026-10-25");
    assert_eq!(current.now.end, "2026-11-24");
    assert_eq!(
        (current.now.report.income, current.now.report.expense),
        (400, 101)
    );
    assert!(current.changes.is_empty());
}

#[test]
fn missing_rate_and_changes_in_rate_follow_the_date_of_each_share() {
    let (db, card) = setup("USD");
    let c = db.conn();
    let purchase = txn(c, "expense", "2026-10-18", &card, 10_001);
    transactions::set_spread(c, &purchase, Some(2)).unwrap();
    close(c, MONTH, TODAY, None).unwrap();
    assert!(comparison(c).before.unwrap().report.incomplete);
    currencies::set_rate(c, "2026-10-18", "USD", "RUB", "90").unwrap();
    currencies::set_rate(c, "2026-11-18", "USD", "RUB", "100").unwrap();
    let current = comparison(c);
    assert!(!current.now.report.incomplete);
    assert_eq!(current.now.report.expense, 500_000);
    assert_eq!(
        current.changes[0].counted_date.as_deref(),
        Some("2026-11-18")
    );
    assert_eq!(current.changes[0].date, "2026-10-18");
    assert_eq!(
        accounts::balance(c, &card, Some("2026-10-18")).unwrap(),
        1_989_999
    );
    assert_eq!(get(c, "2026-10", TODAY).unwrap().expense, 450_090);
    reopen(c, MONTH).unwrap();
    close(c, MONTH, TODAY, None).unwrap();
    currencies::set_rate(c, "2026-11-18", "USD", "RUB", "101").unwrap();
    let current = comparison(c);
    assert_eq!(current.before.unwrap().report.expense, 500_000);
    assert_eq!(current.now.report.expense, 505_000);
    assert_eq!(current.changes.len(), 1);
}

#[test]
fn migration_preserves_closed_month_without_manufacturing_totals() {
    let mut db = Storage::open_in_memory_with(&MIGRATIONS[..44]).unwrap();
    db.conn()
        .execute(
            "INSERT INTO month_reviews(month,closed_at,note) VALUES (?1,'2026-12-01','проверен')",
            [MONTH],
        )
        .unwrap();
    migrate(db.conn_mut(), MIGRATIONS).unwrap();
    let c = db.conn();
    close(c, MONTH, TODAY, None).unwrap();
    let old = get(c, MONTH, TODAY).unwrap();
    assert!(old.comparison.is_none());
    assert_eq!(old.note.as_deref(), Some("проверен"));
    assert_eq!(old.closed_at.as_deref(), Some("2026-12-01"));
    reopen(c, MONTH).unwrap();
    close(c, MONTH, TODAY, None).unwrap();
    assert!(comparison(c).before.is_some());
}

#[test]
fn failed_close_preserves_forecast_and_undo_restores_the_original_snapshot() {
    let (mut db, card) = setup("RUB");
    let c = db.conn_mut();
    txn(c, "expense", "2026-11-06", &card, 1599);
    save_forecast(c, MONTH, 9000, 6000, false, false).unwrap();
    let before = row(c, MONTH).unwrap();
    assert!(close_for_accounts(c, MONTH, TODAY, None, Some(&["missing".into()])).is_err());
    c.execute_batch(
        "CREATE TEMP TRIGGER fail_close BEFORE UPDATE OF closing_snapshot ON month_reviews
        BEGIN SELECT RAISE(ABORT,'отказ записи'); END;",
    )
    .unwrap();
    assert!(close(c, MONTH, TODAY, Some("не сохранять")).is_err());
    assert_eq!(row(c, MONTH).unwrap(), before);
    assert_eq!(get(c, MONTH, TODAY).unwrap().expense, 1599);
    assert!(comparison(c).before.is_none());
    c.execute_batch("DROP TRIGGER fail_close").unwrap();
    let mut journal = undo::Journal::default();
    journal
        .record(c, "закрыть", |conn| close(conn, MONTH, TODAY, None))
        .unwrap();
    journal
        .record(c, "открыть", |conn| reopen(conn, MONTH))
        .unwrap();
    txn(c, "expense", "2026-11-06", &card, 1);
    journal.undo(c).unwrap();
    let current = comparison(c);
    assert_eq!(current.before.unwrap().report.expense, 1599);
    assert_eq!(current.now.report.expense, 1600);
    journal.redo(c).unwrap();
    assert!(comparison(c).before.is_none());
}
