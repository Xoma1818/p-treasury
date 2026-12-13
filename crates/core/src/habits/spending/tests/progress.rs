use super::*;

/// Восемь чеков по 300 ₽ и шесть по 350 ₽ уже в первую неделю.
/// Остальные движения нужны для проверки покрытия и не входят в цель.
fn cycle() -> (Storage, String, String) {
    let (mut db, card) = setup();
    let c = db.conn();
    let id = category(c, "Общепит");
    for day in [4, 4, 5, 6, 7, 8, 9, 10] {
        record(
            c,
            &card,
            &format!("2026-10-{day:02}"),
            "Обеды",
            30_000,
            "Кафе",
        );
    }
    record(c, &card, "2026-10-31", "Магазины", 1, "Рынок");
    goal::start(db.conn_mut(), &id, "2026-11-01", 6, "2026-11-01").unwrap();
    let c = db.conn();
    for day in [1, 2, 3, 4, 5, 7] {
        record(
            c,
            &card,
            &format!("2026-11-{day:02}"),
            "Обеды",
            35_000,
            "Кафе",
        );
    }
    for day in [14, 21, 28] {
        record(
            c,
            &card,
            &format!("2026-11-{day:02}"),
            "Магазины",
            1,
            "Рынок",
        );
    }
    (db, card, id)
}

fn read(c: &Connection, date: &str) -> goal::HabitGoal {
    goal::view(c, None, date).unwrap().unwrap()
}

#[test]
fn milestones_compare_completed_days_only_and_explain_the_difference() {
    let (db, card, _) = cycle();
    let c = db.conn();
    let initial = c.total_changes();
    for (day, count) in [(7, 0), (8, 1), (14, 1), (15, 2), (21, 2), (22, 3), (28, 3)] {
        let g = read(c, &format!("2026-11-{day:02}"));
        assert_eq!(g.checkpoints.len(), count);
        assert_eq!(g.met, None);
        for (i, milestone) in g.checkpoints.iter().enumerate() {
            assert_eq!(milestone.days, (i as i64 + 1) * 7);
            assert_eq!(
                milestone.prev_to,
                ["2026-10-10", "2026-10-17", "2026-10-24"][i]
            );
            assert_eq!(
                milestone.through,
                ["2026-11-07", "2026-11-14", "2026-11-21"][i]
            );
            assert_eq!((milestone.previous.count, milestone.current.count), (8, 6));
            assert_eq!(milestone.frequency_effect, Some(-60_000));
            assert_eq!(milestone.average_effect, Some(30_000));
            assert_eq!(milestone.expense_change, Some(-30_000));
        }
    }
    let early = read(c, "2026-11-08");
    assert_eq!(early.remaining, Some(0));
    assert_eq!(early.projected_count, Some(24));
    assert_eq!(early.projected_purchases, Some(840_000));
    let done = read(c, "2026-11-29");
    assert_eq!(
        (done.met, done.frequency_effect),
        (Some(true), Some(-60_000))
    );
    assert_eq!(c.total_changes(), initial);
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -450_004);
}

#[test]
fn each_window_requires_its_own_coverage_and_exchange_rates() {
    let (db, card, _) = cycle();
    let c = db.conn();
    let usd = accounts::create(c, &input("Доллары", "debit", "USD", 0)).unwrap();
    record(c, &usd, "2026-11-11", "Обеды", 250, "Кафе");
    let g = read(c, "2026-11-15");
    assert_eq!(g.checkpoints[0].expense_change, Some(-30_000));
    assert_eq!(g.checkpoints[1].missing_rates, ["USD"]);
    assert_eq!(g.checkpoints[1].expense_change, None);
    assert_eq!((g.remaining, g.projected_count), (None, None));
    let more = accounts::create(c, &input("Другая", "debit", "RUB", 0)).unwrap();
    record(c, &more, "2026-11-02", "Обеды", 20, "Кафе");
    let early = read(c, "2026-11-08");
    assert!(!early.checkpoints[0].covered);
    assert_eq!(early.checkpoints[0].expense_change, None);
    assert_eq!(early.projected_purchases, None);
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -450_004);
}

#[test]
fn pause_excludes_days_and_payments_and_shifts_both_milestones_and_end() {
    let (mut db, card, _) = cycle();
    let id = read(db.conn(), "2026-11-01").id.unwrap();
    let pause = |db: &mut Storage, on, date: &str| {
        goal::pause(db.conn_mut(), &id, on, Some("  отпуск  "), date)
    };
    pause(&mut db, true, "2026-11-01").unwrap();
    let initial = read(db.conn(), "2026-11-01");
    assert_eq!((initial.days, initial.through), (0, None));
    pause(&mut db, false, "2026-11-01").unwrap();
    assert!(read(db.conn(), "2026-11-01").pauses.is_empty());
    pause(&mut db, true, "2026-11-03").unwrap();
    assert!(pause(&mut db, true, "2026-11-04").is_err());
    assert!(pause(&mut db, false, "2026-11-02").is_err());
    assert!(goal::finish(db.conn_mut(), &id, false, "2026-11-04").is_err());
    let paused = read(db.conn(), "2026-12-01");
    assert_eq!(
        (paused.state, paused.days, paused.current.count, paused.met),
        ("paused", 2, 2, None)
    );
    assert_eq!(paused.pauses[0].reason.as_deref(), Some("отпуск"));
    pause(&mut db, false, "2026-11-05").unwrap();
    let c = db.conn();
    record(c, &card, "2026-11-09", "Магазины", 1, "Рынок");
    record(c, &card, "2026-11-30", "Магазины", 1, "Рынок");
    assert!(read(c, "2026-11-09").checkpoints.is_empty());
    let g = read(c, "2026-11-10");
    assert_eq!((g.days, g.current.count, g.remaining), (8, 4, Some(2)));
    assert_eq!(g.checkpoints[0].through, "2026-11-09");
    assert_eq!(g.checkpoints[0].expense_change, Some(-100_000));
    assert_eq!(g.current_payment_ids.unwrap().len(), 4);
    assert_eq!(g.to, "2026-11-30");
    assert_eq!(read(c, "2026-11-30").met, None);
    assert_eq!(read(c, "2026-12-01").met, Some(true));
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -450_006);
}

#[test]
fn repeat_archives_atomically_and_undo_restores_the_original_cycle() {
    let (mut db, card, category) = cycle();
    let day = "2026-11-29";
    let scope = goal::Scope::Category(category);
    let old = read(db.conn(), day).id.unwrap();
    let repeat = |c: &mut Connection| goal::create(c, &scope, day, 4, Some(&old), day);
    let preview = goal::preview(db.conn(), &scope, Some(&old), day).unwrap();
    assert_eq!((preview.state, preview.previous.count), ("preview", 6));
    assert!(goal::history(db.conn()).unwrap().is_empty());
    db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER fail_repeat BEFORE UPDATE ON habit_goal
        BEGIN SELECT RAISE(ABORT,'отказ записи'); END;",
        )
        .unwrap();
    assert!(repeat(db.conn_mut()).is_err());
    assert_eq!(read(db.conn(), day).id.as_ref(), Some(&old));
    assert!(goal::history(db.conn()).unwrap().is_empty());
    assert_eq!(accounts::balance(db.conn(), &card, None).unwrap(), -450_004);
    db.conn().execute_batch("DROP TRIGGER fail_repeat").unwrap();
    let mut undo = crate::undo::Journal::default();
    undo.record(db.conn_mut(), "Повтор", repeat).unwrap();
    let new = read(db.conn(), day).id.unwrap();
    assert_ne!(old, new);
    assert!(repeat(db.conn_mut()).is_err());
    assert!(goal::finish(db.conn_mut(), &old, true, day).is_err());
    let c = db.conn();
    assert_eq!(goal::history(c).unwrap().len(), 1);
    undo.undo(c).unwrap();
    assert_eq!(read(c, day).id.as_ref(), Some(&old));
    assert!(goal::history(c).unwrap().is_empty());
    undo.redo(c).unwrap();
    assert_eq!(read(c, day).id, Some(new));
    record(c, &card, "2026-11-20", "Обеды", 42, "Кафе");
    let saved = goal::history(c).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id.as_ref(), Some(&old));
    assert_eq!(saved[0].expense_change, Some(-30_000));
    assert_eq!(saved[0].checkpoints.len(), 3);
    assert_eq!(read(c, day).previous.total, 210_042);
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -450_046);
}

#[test]
fn repeat_preserves_an_achieved_limit_only_for_the_same_scope_and_cycle() {
    for archived in [false, true] {
        let (mut db, _, category) = cycle();
        let day = "2026-11-29";
        let id = read(db.conn(), day).id.unwrap();
        let scope = goal::Scope::Category(category);
        if archived {
            goal::finish(db.conn_mut(), &id, true, day).unwrap();
        }
        let preview = goal::preview(db.conn(), &scope, Some(&id), day).unwrap();
        assert_eq!(
            (preview.previous.count, preview.repeat_target),
            (6, Some(6))
        );
        let another = goal::Scope::Payee("Кафе".into());
        assert!(goal::create(db.conn_mut(), &another, day, 6, Some(&id), day).is_err());
        assert!(goal::create(db.conn_mut(), &scope, day, 6, Some("wrong"), day).is_err());
        assert!(goal::create(db.conn_mut(), &scope, day, 7, Some(&id), day).is_err());
        assert_eq!(
            goal::history(db.conn()).unwrap().len(),
            usize::from(archived)
        );
        goal::create(db.conn_mut(), &scope, day, 6, Some(&id), day).unwrap();
        assert_eq!(read(db.conn(), day).target, Some(6));
        assert_eq!(goal::history(db.conn()).unwrap().len(), 1);
    }
}

#[test]
fn watchlists_group_split_across_categories_and_include_late_refund_once() {
    for by_payee in [true, false] {
        let (mut db, card) = setup();
        let c = db.conn();
        let tag = crate::tags::ensure(c, "Обед").unwrap();
        let scope = if by_payee {
            goal::Scope::Payee("  КАФЕ  ".into())
        } else {
            goal::Scope::Tag(tag.clone())
        };
        for date in ["2026-10-04", "2026-10-05", "2026-10-31"] {
            let item = record(c, &card, date, "Обеды", 30_000, "Кафе");
            crate::tags::set_for(c, &item, &["Обед".into()]).unwrap();
        }
        goal::create(db.conn_mut(), &scope, "2026-11-01", 2, None, "2026-11-01").unwrap();
        let c = db.conn();
        receipts::create_in(
            c,
            &ReceiptInput {
                date: "2026-11-01".into(),
                account_id: card.clone(),
                payee: Some("Кафе".into()),
                note: None,
                total: 40_000,
                event_id: None,
                tags: vec!["Обед".into()],
                parts: ["Обеды", "Магазины"]
                    .map(|cat| PartInput {
                        category_id: category(c, cat),
                        amount: 20_000,
                        note: None,
                    })
                    .to_vec(),
            },
        )
        .unwrap();
        let of = record(c, &card, "2026-11-05", "Обеды", 10_000, "кафе");
        crate::tags::set_for(c, &of, &["Обед".into()]).unwrap();
        let returned = refunds::create(
            c,
            &RefundInput {
                of,
                date: "2026-12-01".into(),
                amount: 2_500,
                account_id: None,
                in_purchase_month: true,
                note: None,
            },
        )
        .unwrap();
        c.execute(
            "UPDATE transactions SET payee='Банк' WHERE id=?1",
            [&returned],
        )
        .unwrap();
        record(c, &card, "2026-11-28", "Обеды", 1, "Кафе 2");
        let g = read(c, "2026-12-02");
        assert_eq!(
            (g.current.count, g.current.purchases, g.current.refunds),
            (2, 50_000, 2_500)
        );
        assert_eq!((g.current.total, g.met), (47_500, Some(true)));
        assert_eq!(g.checkpoints[0].expense_change, Some(-12_500));
        assert_eq!(g.checkpoints[0].average_effect, Some(-10_000));
        if by_payee {
            assert!(g.current_payment_ids.unwrap().contains(&returned));
        } else {
            crate::tags::delete(db.conn_mut(), &tag).unwrap();
            let removed = read(db.conn(), "2026-12-02");
            assert!(!removed.available);
            assert_eq!(removed.met, None);
        }
    }
}

#[test]
fn paused_days_filter_journal_rows_shares_and_daily_sums() {
    let (mut db, card) = setup();
    let c = db.conn();
    let category = category(c, "Общепит");
    let paid = record(c, &card, "2026-10-15", "Обеды", 30_000, "Запас");
    transactions::set_spread(c, &paid, Some(3)).unwrap();
    goal::start(db.conn_mut(), &category, "2026-11-01", 0, "2026-11-01").unwrap();
    let id = read(db.conn(), "2026-11-01").id.unwrap();
    goal::pause(db.conn_mut(), &id, true, None, "2026-11-14").unwrap();
    goal::pause(db.conn_mut(), &id, false, None, "2026-12-01").unwrap();
    let c = db.conn();
    let g = read(c, "2026-12-16");
    assert_eq!(g.to, "2026-12-15");
    assert_eq!(g.current.total, 10_000);
    let mut filter = transactions::Filter {
        date_from: Some(g.from),
        date_to: g.through,
        counted: true,
        payment_ids: g.current_payment_ids,
        counted_dates: g.counted_dates,
        ..Default::default()
    };
    let rows = transactions::list(c, &filter).unwrap();
    assert_eq!(rows.total, 1);
    let share = rows.items[0].counted_share.as_ref().unwrap();
    assert_eq!((share.amount, share.budget_amount), (10_000, 10_000));
    let sums = transactions::journal_sums(c, &filter, false, true).unwrap();
    assert_eq!(sums.expense, g.current.total);
    let daily = sums.daily.unwrap();
    assert!(!daily.contains_key("2026-11-15"));
    assert_eq!(daily["2026-12-15"].total, -10_000);
    filter.counted_dates = Some(vec![]);
    assert_eq!(transactions::list(c, &filter).unwrap().total, 0);
    filter.counted_dates = None;
    assert_eq!(
        transactions::sum_filter(c, &filter).unwrap().expense,
        20_000
    );
    assert_eq!(accounts::balance(c, &card, None).unwrap(), -30_000);
}

#[test]
fn repeated_zero_target_requires_coverage_but_not_a_previous_average() {
    for archived in [true, false] {
        let (mut db, card) = setup();
        let c = db.conn();
        let category = category(c, "Общепит");
        record(c, &card, "2026-10-04", "Обеды", 30_000, "Кафе");
        record(c, &card, "2026-11-28", "Магазины", 1, "Рынок");
        goal::start(db.conn_mut(), &category, "2026-11-01", 0, "2026-11-01").unwrap();
        let day = "2026-11-29";
        let previous = read(db.conn(), day);
        assert_eq!(previous.met, Some(true));
        let id = previous.id.unwrap();
        if archived {
            goal::finish(db.conn_mut(), &id, true, day).unwrap();
        }
        goal::create(
            db.conn_mut(),
            &goal::Scope::Category(category),
            day,
            0,
            Some(&id),
            day,
        )
        .unwrap();
        let c = db.conn();
        let done = || read(c, "2026-12-27");
        assert_eq!(done().met, None);
        record(c, &card, "2026-12-26", "Магазины", 1, "Рынок");
        assert_eq!(done().met, Some(true));
        record(c, &card, "2026-12-20", "Обеды", 35_000, "Кафе");
        let result = done();
        assert_eq!(
            (result.met, result.expense_change),
            (Some(false), Some(35_000))
        );
        assert_eq!(
            (
                result.expected,
                result.average_effect,
                result.frequency_effect
            ),
            (None, None, None)
        );
    }
}

#[test]
fn migration_keeps_a_44_goal_and_restores_its_copy_after_a_pause() {
    use crate::storage::{OpenOptions, MIGRATIONS};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("habit-44.db");
    let opts = OpenOptions {
        backup_dir: dir.path().join("copies"),
        keep_backups: 3,
    };
    let card = {
        let db = Storage::open_with(&path, &opts, &MIGRATIONS[..44]).unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        let card = accounts::create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        record(c, &card, "2026-10-04", "Обеды", 12_345, "Кафе");
        c.execute(
            "INSERT INTO habit_goal(id, category_id, category_name, start_date, target)
            VALUES ('old',?1,'Общепит','2026-11-01',0)",
            [category(c, "Общепит")],
        )
        .unwrap();
        card
    };
    let mut db = Storage::open(&path, &opts).unwrap();
    let backup = db.pre_migration_backup().unwrap().to_owned();
    let verify = |c: &Connection| {
        let g = read(c, "2026-11-02");
        assert_eq!(
            (g.id.as_deref(), g.target, g.state),
            (Some("old"), Some(0), "active")
        );
        assert!(matches!(g.scope, goal::Scope::Category(_)));
        assert_eq!(g.previous.total, 12_345);
        assert_eq!(accounts::balance(c, &card, None).unwrap(), -12_345);
        assert!(goal::history(c).unwrap().is_empty());
    };
    verify(db.conn());
    goal::pause(db.conn_mut(), "old", true, None, "2026-11-02").unwrap();
    assert_eq!(read(db.conn(), "2026-12-01").state, "paused");
    db.restore_from(&backup, &opts).unwrap();
    verify(db.conn());
}
