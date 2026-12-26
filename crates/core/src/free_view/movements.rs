//! Курсор отмечает последнюю правку и конец журнала на момент просмотра.
//! Изменения читаем из существующей txn_history (миграция 0021). Вставки
//! в неё не пишутся, поэтому отдельно проверяем добавленные задним числом.
use super::{exact, Detail, Snapshot};
use crate::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Массовый импорт не должен превращать открытие Главной в выгрузку журнала.
// Строки сверх лимита остаются в суммах и показываются общим остатком.
pub(super) const LIMIT: usize = 100;

#[derive(Deserialize, Serialize)]
pub(super) struct Checkpoint {
    history: i64,
    tail: Option<(i64, String)>,
}

impl Checkpoint {
    pub(super) fn read(conn: &Connection) -> Result<Self> {
        Ok(Self {
            history: crate::history::last_id(conn)?,
            tail: conn
                .query_row(
                    "SELECT rowid, id FROM transactions ORDER BY rowid DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?,
        })
    }

    // rowid служит только границей индексного чтения. Если после удаления
    // или перестройки таблицы граница сменилась, вставки не угадываем.
    fn verified_tail(&self, conn: &Connection) -> Result<Option<i64>> {
        let Some((n, id)) = &self.tail else {
            return Ok(Some(0));
        };
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE rowid=?1 AND id=?2)",
            params![n, id],
            |r| r.get(0),
        )?;
        Ok(exists.then_some(*n))
    }
}

#[derive(Debug, Serialize)]
pub(super) struct Operation {
    pub(super) id: Option<String>,
    pub(super) date: String,
    pub(super) payee: Option<String>,
    pub(super) currency: String,
    // Знак отражает движение на данном счёте, включая вторую сторону перевода.
    pub(super) before: Option<i64>,
    pub(super) after: Option<i64>,
    pub(super) amount: i64,
}

impl Operation {
    fn difference(&self) -> i128 {
        i128::from(self.after.unwrap_or_default()) - i128::from(self.before.unwrap_or_default())
    }
}

pub(super) type Rows = BTreeMap<String, Vec<Operation>>;

/// Пересчёт накопительно, как и для группы. Разница округлений не теряется.
pub(super) fn explain(
    detail: &mut Detail,
    rows: Vec<Operation>,
    running: i128,
    mut last: i128,
    total: i128,
    convert: &mut impl FnMut(i64) -> Result<i128>,
) -> Result<()> {
    let mut value = running;
    let mut remainder = total;
    for mut item in rows {
        value += item.difference();
        let next = convert(exact(value)?)?;
        item.amount = exact(next - last)?;
        remainder -= next - last;
        last = next;
        detail.operations.push(item);
    }
    if remainder != 0 {
        detail.remainder = Some(exact(
            i128::from(detail.remainder.unwrap_or_default()) + remainder,
        )?);
    }
    Ok(())
}

// Поля денежного движения общие для снимка триггера и текущей записи.
// История тегов и разбивок чека без этих полей не заменяет состояние операции.
#[derive(Deserialize)]
struct Posting {
    account_id: String,
    date: String,
    payee: Option<String>,
    status: String,
    r#type: String,
    amount: i64,
    to_account_id: Option<String>,
    to_amount: Option<i64>,
}

impl Posting {
    fn amount_on(&self, account: &str, day: &str) -> Result<Option<i64>> {
        if self.status != "cleared" || self.date.as_str() > day {
            return Ok(None);
        }
        if self.account_id == account {
            return Ok(Some(match self.r#type.as_str() {
                "expense" | "transfer" => exact(-i128::from(self.amount))?,
                _ => exact(i128::from(self.amount))?,
            }));
        }
        Ok(self
            .to_account_id
            .as_deref()
            .filter(|id| *id == account)
            .and(self.to_amount))
    }
}

#[derive(Default)]
pub(super) struct Late {
    pub(super) accounts: Rows,
    pub(super) seen: BTreeSet<String>,
    pub(super) limited: bool,
}

impl Late {
    pub(super) fn read(conn: &Connection, previous: &Snapshot, today: &str) -> Result<Self> {
        let Some(mark) = &previous.checkpoint else {
            return Ok(Self::default());
        };
        let mut result = Self::default();
        let mut edits = BTreeMap::new();
        let mut stmt = conn.prepare_cached(
            "SELECT txn_id, before FROM txn_history WHERE id>?1 ORDER BY id LIMIT ?2",
        )?;
        let mut changes = stmt.query(params![mark.history, LIMIT as i64 + 1])?;
        let mut count = 0;
        while let Some(row) = changes.next()? {
            count += 1;
            if count > LIMIT {
                result.limited = true;
                break;
            }
            let id: String = row.get(0)?;
            // Первое «до» и текущее состояние учитывают цепочку правок ровно один раз.
            if let Ok(before) = serde_json::from_str::<Posting>(&row.get::<_, String>(1)?) {
                edits.entry(id).or_insert(Some(before));
            }
        }
        let old_day = &previous.at.today;
        let tail = mark.verified_tail(conn)?;
        if let Some(n) = tail {
            let mut inserted = conn.prepare_cached(
                "SELECT id, date FROM transactions WHERE rowid>?1 ORDER BY rowid LIMIT ?2",
            )?;
            let mut rows = inserted.query(params![n, LIMIT as i64 + 1])?;
            let mut count = 0;
            while let Some(row) = rows.next()? {
                count += 1;
                if count > LIMIT {
                    result.limited = true;
                    break;
                }
                if row.get::<_, String>(1)? < *old_day {
                    edits.entry(row.get(0)?).or_insert(None);
                }
            }
        }
        let mut current = conn.prepare_cached(
            "SELECT rowid, account_id, date, substr(payee,1,128), status, type, amount,
                    to_account_id, to_amount FROM transactions WHERE id=?1",
        )?;
        for (id, before) in edits {
            let row = current
                .query_row([&id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        Posting {
                            account_id: r.get(1)?,
                            date: r.get(2)?,
                            payee: r.get(3)?,
                            status: r.get(4)?,
                            r#type: r.get(5)?,
                            amount: r.get(6)?,
                            to_account_id: r.get(7)?,
                            to_amount: r.get(8)?,
                        },
                    ))
                })
                .optional()?;
            let new = row.as_ref().map(|(_, p)| p);
            let already_seen = previous.accounts.values().any(|a| a.day.contains(&id));
            let old = before.as_ref().filter(|p| {
                p.status == "cleared"
                    && (already_seen
                        || (p.date < *old_day
                            && !row.as_ref().zip(tail).is_some_and(|((n, _), end)| *n > end)))
            });
            // Первое проведение в интервале учитывает основная выборка.
            if old.is_none() && new.is_none_or(|p| p.date >= *old_day) {
                continue;
            }
            result.seen.insert(id.clone());
            let accounts: BTreeSet<_> = old
                .into_iter()
                .chain(new)
                .flat_map(|p| std::iter::once(&p.account_id).chain(p.to_account_id.iter()))
                .collect();
            for account in accounts {
                let Some(info) = previous.accounts.get(account) else {
                    continue;
                };
                let before = old
                    .map(|p| p.amount_on(account, old_day))
                    .transpose()?
                    .flatten();
                let after = new
                    .map(|p| p.amount_on(account, today))
                    .transpose()?
                    .flatten();
                if before == after {
                    continue;
                }
                let Some(display) = new.or(old) else {
                    continue;
                };
                result
                    .accounts
                    .entry(account.clone())
                    .or_default()
                    .push(Operation {
                        id: new.map(|_| id.clone()),
                        date: display.date.clone(),
                        payee: display
                            .payee
                            .as_ref()
                            .map(|s| s.chars().take(128).collect()),
                        currency: info.currency.clone(),
                        before,
                        after,
                        amount: 0,
                    });
            }
        }
        Ok(result)
    }

    pub(super) fn confirmed(&mut self, account: &str, total: i128) -> Vec<Operation> {
        let rows = self.accounts.remove(account).unwrap_or_default();
        // Нет точного совпадения с фактическим изменением остатка — не
        // приписываем его конкретным строкам, например при неполной истории.
        if rows.iter().map(Operation::difference).sum::<i128>() != total {
            return vec![];
        }
        rows
    }
}
