//! Факт на день завершения месяца. В базе только идентификаторы, условия
//! расчёта, суммы и даты. Нет выписки, получателей и комментариев.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::error::invalid;
use crate::{bank_analytics, budgets, currencies, settings, transactions, Error, Result};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Amounts {
    pub income: i64,
    pub expense: i64,
    pub incomplete: bool,
}

fn exact(value: i128) -> Result<i64> {
    if !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&value) {
        return invalid("Сумма слишком велика для точного сравнения итогов месяца.");
    }
    Ok(value as i64)
}

impl Amounts {
    fn empty(&self) -> bool {
        *self == Self::default()
    }

    fn add(&mut self, income: bool, value: Option<i64>) -> Result<()> {
        if let Some(value) = value {
            let total = if income {
                &mut self.income
            } else {
                &mut self.expense
            };
            *total = exact(i128::from(*total) + i128::from(value))?;
        } else {
            self.incomplete = true;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub start: String,
    pub end: String,
    pub start_day: u32,
    pub account_ids: Vec<String>,
    pub base_currency: String,
    pub currency_symbol: String,
    pub minor_units: u32,
    pub without_transfers: bool,
    pub transfer_settings: BTreeMap<String, bool>,
    pub report: Amounts,
    pub bank: Amounts,
    #[serde(default)]
    pub bank_rows: usize,
    pub report_missing: BTreeSet<String>,
    pub bank_missing: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub ids: Vec<String>,
    pub reasons: Vec<&'static str>,
    pub date: String,
    pub previous_date: Option<String>,
    pub counted_date: Option<String>,
    pub bank_date: Option<String>,
    pub refund_dates: Vec<String>,
    pub report_before: Amounts,
    pub report_now: Amounts,
    pub bank_before: Amounts,
    pub bank_now: Amounts,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthComparison {
    pub before: Option<Totals>,
    pub now: Totals,
    pub changes: Vec<Change>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    totals: Totals,
    rows: BTreeMap<String, Entry>,
}

#[derive(Serialize, Deserialize, Default)]
struct Entry {
    #[serde(default, skip_serializing_if = "Amounts::empty")]
    report: Amounts,
    #[serde(default, skip_serializing_if = "Amounts::empty")]
    bank: Amounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    counted_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bank_date: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    refunds: BTreeMap<String, Refund>,
    source: Source,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Refund {
    amount: i64,
    date: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Source {
    date: String,
    account: String,
    amount: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<String>,
    category_excluded: bool,
    excluded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    spread: Option<i64>,
    refund: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    purchase: Option<String>,
    transfer: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    bank_legs: BTreeMap<String, (i64, Option<bool>)>,
}

fn json_error(_: serde_json::Error) -> Error {
    Error::Validation(
        "Не удалось прочитать данные сравнения месяца. Проверьте копию бюджета.".into(),
    )
}

/// Как в period_summary, с отбором счетов и вкладом каждой исходной
/// операции. Даты и округление долей задаёт txn_by_month.
fn report(conn: &Connection, snapshot: &mut Snapshot, selected: &str, preview: bool) -> Result<()> {
    let totals = &mut snapshot.totals;
    let mut rates = currencies::PeriodRates::new(&totals.base_currency);
    let mut stmt = conn.prepare(
        "SELECT t.id, t.type='income', t.date, t.amount, a.currency_code
         FROM txn_by_month t JOIN accounts a ON a.id=t.account_id
         WHERE t.status='cleared' AND t.type IN ('income','expense')
           AND t.date BETWEEN ?1 AND ?2 AND t.account_id IN (SELECT value FROM json_each(?3))",
    )?;
    let mut rows = stmt.query(params![totals.start, totals.end, selected])?;
    while let Some(row) = rows.next()? {
        let date: String = row.get(2)?;
        let code: String = row.get(4)?;
        let income = row.get(1)?;
        let amount = rates.convert(conn, row.get(3)?, &code, &date)?;
        if amount.is_none() {
            totals.report_missing.insert(code);
        }
        totals.report.add(income, amount)?;
        if preview {
            continue;
        }
        let entry = snapshot.rows.entry(row.get(0)?).or_default();
        entry.report.add(income, amount)?;
        if entry.counted_date.as_ref().is_none_or(|d| d > &date) {
            entry.counted_date = Some(date);
        }
    }
    Ok(())
}

fn bank(conn: &Connection, snapshot: &mut Snapshot, selected: &str, preview: bool) -> Result<()> {
    let totals = &mut snapshot.totals;
    let filter = transactions::Filter {
        date_from: Some(totals.start.clone()),
        date_to: Some(totals.end.clone()),
        ..Default::default()
    };
    let (bank, parts) = bank_analytics::for_month(
        conn,
        &filter,
        !totals.without_transfers,
        selected.into(),
        !preview,
    )?;
    totals.bank_rows = bank.counted_rows + bank.manual_rows;
    let bank = bank.sums;
    totals.bank_missing.extend(bank.missing_rates);
    totals.bank = Amounts {
        income: exact(bank.income.into())?,
        expense: exact(bank.expense.into())?,
        incomplete: !totals.bank_missing.is_empty(),
    };
    if preview {
        return Ok(());
    }
    for (id, part) in parts {
        snapshot.rows.entry(id).or_default().bank = Amounts {
            income: exact(part.income.into())?,
            expense: exact(part.expense.into())?,
            incomplete: part.missing_rate,
        };
    }

    if !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM transactions WHERE refund_of IS NOT NULL)",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }

    // Учитываем ровно те возвраты, которые уменьшили исходную покупку.
    // Дату проводки на счёте берём из журнала, даже если банк показывает
    // её в другом месяце. Счёт возврата может не входить в выборку.
    let mut stmt = conn.prepare(&format!(
        "{} SELECT r.anchor,r.id,t.date,r.signed_amount,p.bank_date
         FROM included_refunds r JOIN transactions t ON t.id=r.id
         JOIN bank_analytics_legs p ON p.transaction_id=r.anchor AND p.account_id=r.account_id
         WHERE p.bank_date BETWEEN ?1 AND ?2 AND r.account_id IN (SELECT value FROM json_each(?3))",
        bank_analytics::included_refunds()
    ))?;
    let mut rows = stmt.query(params![totals.start, totals.end, selected])?;
    while let Some(row) = rows.next()? {
        if let Some(entry) = snapshot.rows.get_mut(&row.get::<_, String>(0)?) {
            entry.bank_date = row.get(4)?;
            entry.refunds.insert(
                row.get(1)?,
                Refund {
                    date: row.get(2)?,
                    amount: row.get(3)?,
                },
            );
        }
    }
    Ok(())
}

/// В том числе перечитываем прежние записи, которые теперь исключены
/// категорией или перенесены за границы месяца. Отсутствие вклада само
/// по себе не означает удаление операции.
fn sources(
    conn: &Connection,
    snapshot: &mut Snapshot,
    selected: &str,
    before: Option<&Snapshot>,
) -> Result<()> {
    let totals = &snapshot.totals;
    let ids = snapshot
        .rows
        .keys()
        .chain(before.into_iter().flat_map(|s| s.rows.keys()))
        .collect::<BTreeSet<_>>();
    if ids.is_empty() {
        return Ok(());
    }
    let keys = serde_json::to_string(&ids).map_err(json_error)?;
    let mut stmt = conn.prepare(
        "SELECT t.id,t.date,t.account_id,t.amount,t.category_id,
                COALESCE(c.spending_excluded,0) OR COALESCE(p.spending_excluded,0),
                t.unpaired_own_transfer OR t.id IN (SELECT id FROM analytics_excluded_transactions),
                t.spread_months,t.refund,t.refund_of,t.type='transfer',
                b.account_id,b.bank_date,b.signed_amount,COALESCE(o.included,b.in_analytics),COALESCE(b.category,c.name,'')
         FROM transactions t LEFT JOIN categories c ON c.id=t.category_id
         LEFT JOIN categories p ON p.id=c.parent_id
         LEFT JOIN bank_legs b ON b.transaction_id=t.id AND b.bank_date BETWEEN ?1 AND ?2
            AND b.account_id IN (SELECT value FROM json_each(?3))
         LEFT JOIN operation_inclusion o ON o.transaction_id=t.id AND o.account_id=COALESCE(b.account_id,t.account_id)
         WHERE t.id IN (SELECT value FROM json_each(?4)) AND t.status='cleared'
         ORDER BY t.id,b.bank_date,b.account_id",
    )?;
    let mut rows = stmt.query(params![totals.start, totals.end, selected, keys])?;
    while let Some(row) = rows.next()? {
        let entry = snapshot.rows.entry(row.get(0)?).or_default();
        let source = &mut entry.source;
        if source.date.is_empty() {
            *source = Source {
                date: row.get(1)?,
                account: row.get(2)?,
                amount: row.get(3)?,
                category: row.get(4)?,
                category_excluded: row.get(5)?,
                excluded: row.get(6)?,
                spread: row.get(7)?,
                refund: row.get(8)?,
                purchase: row.get(9)?,
                transfer: row.get(10)?,
                bank_legs: BTreeMap::new(),
            };
        }
        source.transfer |= bank_analytics::is_transfer(&row.get::<_, String>(15)?);
        if let Some(account) = row.get::<_, Option<String>>(11)? {
            entry.bank_date.get_or_insert(row.get(12)?);
            source
                .bank_legs
                .insert(account, (row.get(13)?, row.get(14)?));
        }
    }
    Ok(())
}

fn account_ids(conn: &Connection, ids: Option<&[String]>) -> Result<Vec<String>> {
    let all = conn
        .prepare("SELECT id FROM accounts WHERE type<>'debt' ORDER BY id")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let Some(ids) = ids else { return Ok(all) };
    let chosen = ids.iter().collect::<BTreeSet<_>>();
    if ids.is_empty()
        || chosen.len() != ids.len()
        || ids.iter().any(|id| all.binary_search(id).is_err())
    {
        return invalid("Проверьте выбранные счета и повторите расчёт месяца.");
    }
    Ok(chosen.into_iter().cloned().collect())
}

fn capture(
    conn: &Connection,
    period: &budgets::Period,
    ids: Option<&[String]>,
    before: Option<&Snapshot>,
    preview: bool,
) -> Result<Snapshot> {
    // Новые счета не добавляем в отбор задним числом. Отсутствие
    // прежнего счёта не мешает видеть его исходные суммы.
    let (start, end, accounts) = match before {
        Some(s) => (
            s.totals.start.clone(),
            s.totals.end.clone(),
            s.totals.account_ids.clone(),
        ),
        None => (
            period.start.clone(),
            period.end.clone(),
            account_ids(conn, ids)?,
        ),
    };
    let selected = serde_json::to_string(&accounts).map_err(json_error)?;
    let base = currencies::get(conn, &currencies::base_currency(conn)?)?;
    let transfer_settings = settings::get(conn, "bank_transfer_settings")?.unwrap_or_default();
    let totals = Totals {
        start,
        end,
        start_day: budgets::start_day(conn)?,
        account_ids: accounts,
        base_currency: base.code,
        currency_symbol: base.symbol,
        minor_units: base.minor_units,
        without_transfers: settings::get(conn, "home_bank_without_transfers")?.as_deref()
            == Some("1"),
        transfer_settings: serde_json::from_str(&transfer_settings).map_err(json_error)?,
        report: Amounts::default(),
        bank: Amounts::default(),
        bank_rows: 0,
        report_missing: BTreeSet::new(),
        bank_missing: BTreeSet::new(),
    };
    let mut snapshot = Snapshot {
        totals,
        rows: BTreeMap::new(),
    };
    report(conn, &mut snapshot, &selected, preview)?;
    bank(conn, &mut snapshot, &selected, preview)?;
    if !preview {
        sources(conn, &mut snapshot, &selected, before)?;
    }
    Ok(snapshot)
}

fn reasons(old: &Entry, new: &Entry, before: &Totals, now: &Totals) -> Vec<&'static str> {
    let (a, b) = (&old.source, &new.source);
    let mut why = Vec::new();
    if b.date.is_empty() {
        why.push("В журнале больше нет проведённой операции");
    } else if a.date.is_empty() {
        why.push(if b.refund {
            "Возврат покупки"
        } else {
            "Операция вошла в расчёт"
        });
    } else {
        if a.category != b.category {
            why.push("Изменилась категория операции");
        }
        if a.category_excluded != b.category_excluded {
            why.push(if b.category_excluded {
                "Категория исключена из расходов"
            } else {
                "Категория снова входит в расходы"
            });
        } else if a.excluded != b.excluded {
            why.push("Изменился учёт операции в Kazna");
        }
        if a.account != b.account {
            why.push("Изменился счёт операции");
        }
        if a.date != b.date
            || (old.bank_date.is_some()
                && new.bank_date.is_some()
                && old.bank_date != new.bank_date)
        {
            why.push("Изменилась дата операции");
        }
        if a.amount != b.amount {
            why.push("Изменилась сумма операции");
        }
        if a.spread != b.spread
            || ((a.spread.is_some() || b.spread.is_some()) && old.counted_date != new.counted_date)
        {
            why.push("Изменилось распределение по месяцам");
        }
        if (a.refund || b.refund)
            && (a.purchase != b.purchase || old.counted_date != new.counted_date)
        {
            why.push("Изменился учёт возврата в Kazna");
        }
        if old.refunds != new.refunds {
            why.push("В банковском итоге изменился возврат за покупку");
        }
        if old.bank != new.bank {
            if a.bank_legs != b.bank_legs {
                why.push("Изменилась строка банка или её учёт");
            }
            if (a.transfer || b.transfer)
                && (before.without_transfers != now.without_transfers
                    || before.transfer_settings != now.transfer_settings)
            {
                why.push("Изменились настройки переводов");
            }
        }
        if before.base_currency != now.base_currency {
            why.push("Изменилась основная валюта");
        } else if old.report.incomplete != new.report.incomplete
            || old.bank.incomplete != new.bank.incomplete
        {
            why.push("Изменилась доступность курса");
        }
        if why.is_empty() {
            why.push("Изменился курс или порядок учёта операции");
        }
    }
    why
}

fn changes(conn: &Connection, before: &Snapshot, now: &Snapshot) -> Result<Vec<Change>> {
    let mut result = Vec::new();
    let empty = Entry::default();
    let ids = before
        .rows
        .keys()
        .chain(now.rows.keys())
        .collect::<BTreeSet<_>>();
    for id in ids {
        let old = before.rows.get(id).unwrap_or(&empty);
        let new = now.rows.get(id).unwrap_or(&empty);
        let changed_category = !old.source.date.is_empty()
            && !new.source.date.is_empty()
            && old.source.category != new.source.category;
        if old.report == new.report && old.bank == new.bank && !changed_category {
            continue;
        }
        let date = if new.source.date.is_empty() {
            &old.source.date
        } else {
            &new.source.date
        };
        let mut ids = BTreeSet::from([id.clone()]);
        let mut refunds = BTreeSet::new();
        for (row, other) in [(old, new), (new, old)] {
            ids.extend(row.source.purchase.iter().cloned());
            for (key, refund) in &row.refunds {
                if other.refunds.get(key) != Some(refund) {
                    ids.insert(key.clone());
                    refunds.insert(refund.date.clone());
                }
            }
        }
        result.push(Change {
            ids: ids.into_iter().collect(),
            reasons: reasons(old, new, &before.totals, &now.totals),
            date: date.clone(),
            previous_date: (!old.source.date.is_empty() && old.source.date != *date)
                .then(|| old.source.date.clone()),
            counted_date: new
                .counted_date
                .clone()
                .or_else(|| old.counted_date.clone()),
            bank_date: new.bank_date.clone().or_else(|| old.bank_date.clone()),
            refund_dates: refunds.into_iter().collect(),
            report_before: old.report,
            report_now: new.report,
            bank_before: old.bank,
            bank_now: new.bank,
        });
    }
    if !result.is_empty() {
        // Не ведём в пустой журнал после удаления. Проверка одним запросом
        // охватывает и связанные записи с датами за пределами периода.
        let keys = result
            .iter()
            .flat_map(|row| row.ids.iter())
            .collect::<BTreeSet<_>>();
        let selected = serde_json::to_string(&keys).map_err(json_error)?;
        let existing = conn.prepare(
            "SELECT id FROM transactions WHERE status='cleared' AND id IN (SELECT value FROM json_each(?1))"
        )?.query_map([selected], |r|r.get::<_,String>(0))?.collect::<rusqlite::Result<BTreeSet<_>>>()?;
        for row in &mut result {
            row.ids.retain(|id| existing.contains(id));
        }
        result.sort_by(|a, b| b.date.cmp(&a.date));
    }
    Ok(result)
}

pub(super) fn save(
    conn: &Connection,
    p: &budgets::Period,
    ids: Option<&[String]>,
) -> Result<String> {
    serde_json::to_string(&capture(conn, p, ids, None, false)?).map_err(json_error)
}

pub(super) fn comparison(
    conn: &Connection,
    p: &budgets::Period,
    ids: Option<&[String]>,
    closed: bool,
    ended: bool,
) -> Result<Option<MonthComparison>> {
    let before = if closed {
        let saved: Option<String> = conn.query_row(
            "SELECT closing_snapshot FROM month_reviews WHERE month=?1",
            [&p.month],
            |r| r.get(0),
        )?;
        let Some(saved) = saved else { return Ok(None) };
        Some(serde_json::from_str::<Snapshot>(&saved).map_err(json_error)?)
    } else if ended {
        None
    } else {
        return Ok(None);
    };
    let now = capture(conn, p, ids, before.as_ref(), !closed)?;
    let changes = match &before {
        Some(old) => changes(conn, old, &now)?,
        None => Vec::new(),
    };
    Ok(Some(MonthComparison {
        before: before.map(|s| s.totals),
        now: now.totals,
        changes,
    }))
}
