//! Одинаковые признаки выплаты для проведённых операций, планов и напоминаний.
//! Сумма и наличие курса не определяют дату зарплаты.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use chrono::{Duration, NaiveDate};
use regex::Regex;
use rusqlite::{params, Connection};

use super::{Horizon, Plan};
use crate::forecast::{self, ScheduleScope, ScheduledItem};
use crate::{settings, time, Result};

static SALARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(зарплат[аыу]|заработн(ая\s+плата|ой\s+платы|ую\s+плату)|аванса?|з\s*/\s*п|зп|salary|payroll)\b",
    )
    .unwrap()
});

struct Rule {
    automatic: bool,
    categories: HashSet<String>,
}

const SELECTION: &str = "salary_categories";

/// Отметка архивной категории остаётся у её истории. Удалённые категории
/// и ошибочные ссылки на расходы не должны выключать автовыбор.
fn selected(conn: &Connection) -> Result<BTreeSet<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT c.id FROM settings s
         JOIN json_each(CASE WHEN json_valid(s.value) THEN s.value ELSE '[]' END) AS j
         JOIN categories c ON c.id = j.value
         WHERE s.key = ?1 AND c.kind = 'income' AND j.type = 'text'",
    )?;
    let rows = stmt.query_map([SELECTION], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Вызывается до удаления внутри транзакции переноса операций и напоминаний.
pub(crate) fn remap_categories(
    conn: &Connection,
    removed: &[String],
    target: Option<&str>,
) -> Result<()> {
    let mut ids = selected(conn)?;
    let before = ids.len();
    ids.retain(|id| !removed.contains(id));
    if ids.len() != before {
        if let Some(id) = target {
            ids.insert(id.to_owned());
        }
        settings::set(
            conn,
            SELECTION,
            &serde_json::to_string(&ids).expect("список строк"),
        )?;
    }
    Ok(())
}

impl Rule {
    fn read(conn: &Connection) -> Result<Self> {
        let selected = selected(conn)?;
        let automatic = selected.is_empty();
        let mut stmt = conn.prepare_cached(
            "SELECT c.id, c.name, p.id, p.name FROM categories c
             LEFT JOIN categories p ON p.id = c.parent_id WHERE c.kind = 'income'",
        )?;
        let mut categories = HashSet::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let included = if automatic {
                SALARY.is_match(&row.get::<_, String>(1)?)
                    || row
                        .get::<_, Option<String>>(3)?
                        .is_some_and(|s| SALARY.is_match(&s))
            } else {
                selected.contains(&id)
                    || row
                        .get::<_, Option<String>>(2)?
                        .is_some_and(|p| selected.contains(&p))
            };
            if included {
                categories.insert(id);
            }
        }
        Ok(Self {
            automatic,
            categories,
        })
    }

    fn matches(&self, title: &str, category: Option<&str>) -> bool {
        category.is_some_and(|id| self.categories.contains(id))
            || (self.automatic && SALARY.is_match(title))
    }
}

/// В день выплаты зарплата открывает новый период, поэтому её саму и
/// остальные операции этого дня в предыдущий прогноз не включаем.
pub(super) fn schedule(
    conn: &Connection,
    plan: &Plan<'_>,
) -> Result<(Vec<ScheduledItem>, Option<ScheduledItem>)> {
    let (mut items, indices) = with_payday(conn, plan, false)?;
    let salary = indices.first().map(|&i| items.remove(i));
    Ok((items, salary))
}

/// В дневном сценарии все части ближайшей зарплаты переезжают вместе.
/// Отдельно запланированная следующая выплата остаётся на своей дате.
pub(super) fn with_payday(
    conn: &Connection,
    plan: &Plan<'_>,
    include_pending_today: bool,
) -> Result<(Vec<ScheduledItem>, Vec<usize>)> {
    let rule = Rule::read(conn)?;
    let available = plan.accounts.iter().map(|a| a.id.as_str()).collect();
    let mut items = forecast::scheduled_items(
        conn,
        plan.today,
        &plan.last,
        ScheduleScope::Purchase(&available),
    )?;
    // В historical_balance уже есть начальные суммы открытых счетов.
    for account in &plan.accounts {
        if account.opening_date.as_str() > plan.today
            && account.opening_date <= plan.last
            && account.opening_balance != 0
        {
            items.push(ScheduledItem::opening(account));
        }
    }
    items.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.title.cmp(&b.title)));
    let mut indices: Vec<usize> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if indices.first().is_some_and(|&i| item.date != items[i].date) {
            break;
        }
        // Проведённые сегодня уже в остатке и не попадают в scheduled_items.
        // Для переноса берём и ожидаемую сегодня зарплату, тогда как для
        // корзины границей по-прежнему служит следующий день выплаты.
        if item.ordinary_income
            && (item.date.as_str() > plan.today
                || (include_pending_today && item.date == plan.today))
            && item.date <= plan.last
            && rule.matches(&item.title, item.category_id.as_deref())
        {
            indices.push(index);
        }
    }
    Ok((items, indices))
}

pub(crate) fn next(conn: &Connection, today: &str) -> Result<Option<String>> {
    let plan = Plan::new(conn, today, Horizon::Salary)?;
    Ok(schedule(conn, &plan)?.1.map(|item| item.date))
}

pub(crate) fn last(conn: &Connection, on: NaiveDate, days: i64) -> Result<Option<NaiveDate>> {
    let since = (on - Duration::days(days)).to_string();
    dates(conn, &since, &on.to_string())?
        .last()
        .map(|s| time::parse_date(s))
        .transpose()
}

/// Одни даты для «От зарплаты» и отчёта о привычках. Несколько поступлений
/// в один день открывают одно окно покупок.
pub(crate) fn dates(conn: &Connection, from: &str, to: &str) -> Result<BTreeSet<String>> {
    let plan = Plan::new(conn, to, Horizon::Salary)?;
    let rule = Rule::read(conn)?;
    let available: HashSet<_> = plan.accounts.iter().map(|a| a.id.as_str()).collect();
    let mut stmt = conn.prepare_cached(
        "SELECT date, account_id, coalesce(payee, ''), category_id FROM counted_transactions
         WHERE type = 'income' AND status = 'cleared' AND amount > 0
           AND refund = 0 AND debt_id IS NULL AND date BETWEEN ?1 AND ?2",
    )?;
    let mut rows = stmt.query(params![from, to])?;
    let mut dates = BTreeSet::new();
    while let Some(row) = rows.next()? {
        if available.contains(row.get::<_, String>(1)?.as_str())
            && rule.matches(
                &row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?.as_deref(),
            )
        {
            dates.insert(row.get(0)?);
        }
    }
    Ok(dates)
}
