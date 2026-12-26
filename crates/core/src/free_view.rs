//! Последний показ свободной суммы на Главной. Помимо агрегатов сохраняем
//! идентификаторы операций только за день просмотра, чтобы узнать уже виденные.
use crate::{currencies, error::invalid, free_money, settings, Error, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Expected {
    today: String,
    until: String,
    base_currency: String,
    free: i64,
    liquid: i64,
    payments_total: i64,
    inflow_total: i64,
    reserved_total: i64,
}

impl From<&free_money::FreeMoney> for Expected {
    fn from(p: &free_money::FreeMoney) -> Self {
        Self {
            today: p.today.clone(),
            until: p.until.clone(),
            base_currency: p.base_currency.clone(),
            free: p.free,
            liquid: p.liquid,
            payments_total: p.payments_total,
            inflow_total: p.inflow_total,
            reserved_total: p.reserved_total,
        }
    }
}

type Totals = BTreeMap<String, i64>;

#[derive(Deserialize, Serialize)]
struct Account {
    currency: String,
    balance: i64,
    converted: i64,
    opening: i64,
    day: BTreeSet<String>,
}

#[derive(Deserialize, Serialize)]
struct Snapshot {
    at: Expected,
    accounts: BTreeMap<String, Account>,
    planned: Totals,
    reserves: Totals,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    previous_date: Option<String>,
    previous_amount: Option<i64>,
    previous_until: Option<String>,
    current: i64,
    delta: Option<i64>,
    changes: Vec<Change>,
    reset: bool,
}

#[derive(Debug, Serialize)]
struct Change {
    title: String,
    amount: i64,
    details: Vec<Detail>,
}

#[derive(Debug, Serialize)]
struct Detail {
    name: String,
    amount: i64,
}

fn exact(n: i128) -> Result<i64> {
    if !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&n) {
        return invalid("Сумма слишком велика для точного сравнения");
    }
    Ok(n as i64)
}

fn add(values: &mut Totals, key: String, delta: i128) -> Result<()> {
    let v = values.entry(key).or_default();
    *v = exact(i128::from(*v) + delta)?;
    Ok(())
}

#[derive(Default)]
struct Breakdown(BTreeMap<String, Totals>);

impl Breakdown {
    fn line(&mut self, title: &str, name: &str, delta: i128) -> Result<()> {
        if delta != 0 {
            add(self.0.entry(title.into()).or_default(), name.into(), delta)?;
        }
        Ok(())
    }

    fn diff(&mut self, title: &str, previous: &Totals, now: &Totals) -> Result<()> {
        for (key, value) in previous {
            self.line(title, key, -i128::from(*value))?;
        }
        for (key, value) in now {
            self.line(title, key, i128::from(*value))?;
        }
        Ok(())
    }

    fn finish(self, delta: i64) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        let mut rest = i128::from(delta);
        for (title, items) in self.0 {
            let details: Vec<_> = items
                .into_iter()
                .filter(|(_, amount)| *amount != 0)
                .map(|(name, amount)| Detail { name, amount })
                .collect();
            if details.is_empty() {
                continue;
            }
            let amount = exact(details.iter().map(|d| i128::from(d.amount)).sum())?;
            rest -= i128::from(amount);
            changes.push(Change {
                title,
                amount,
                details,
            });
        }
        if rest != 0 {
            changes.push(Change {
                title: "Не удалось объяснить".into(),
                amount: exact(rest)?,
                details: vec![],
            });
        }
        Ok(changes)
    }
}

// Читаем обе стороны перевода по индексам счёта и даты. Это движение денег,
// поэтому отметки аналитики, разбивка по категориям и дата покупки при возврате
// не меняют фактическое списание или зачисление.
fn movements(
    conn: &Connection,
    id: &str,
    from: &str,
    to: &str,
    seen: &BTreeSet<&str>,
) -> Result<(Totals, BTreeSet<String>)> {
    let mut stmt = conn.prepare_cached(
        "SELECT date, CASE WHEN debt_id IS NOT NULL THEN 'Займы и долги'
                           WHEN refund THEN 'Возвраты'
                           WHEN type='transfer' OR unpaired_own_transfer THEN 'Переводы'
                           WHEN type='adjustment' THEN 'Корректировки'
                           WHEN type='income' THEN 'Поступления'
                           ELSE 'Покупки' END,
                CASE WHEN type IN ('income','adjustment') THEN amount ELSE -amount END, id
         FROM transactions WHERE account_id=?1 AND status='cleared' AND date BETWEEN ?2 AND ?3
         UNION ALL
         SELECT date, CASE WHEN debt_id IS NOT NULL THEN 'Займы и долги' ELSE 'Переводы' END, to_amount, id
         FROM transactions WHERE to_account_id=?1 AND type='transfer' AND status='cleared'
         AND date BETWEEN ?2 AND ?3")?;
    let mut rows = stmt.query(params![id, from, to])?;
    let (mut since, mut day) = (Totals::new(), BTreeSet::new());
    while let Some(row) = rows.next()? {
        let kind: String = row.get(1)?;
        let value = i128::from(row.get::<_, i64>(2)?);
        let txn: String = row.get(3)?;
        if !seen.contains(txn.as_str()) {
            add(&mut since, kind, value)?;
        }
        if row.get_ref(0)?.as_str().ok() == Some(to) {
            day.insert(txn);
        }
    }
    Ok((since, day))
}

fn snapshot(
    conn: &Connection,
    plan: &free_money::PurchasePreview,
    previous: Option<&Snapshot>,
    parts: &mut Breakdown,
) -> Result<Snapshot> {
    let at = Expected::from(&plan.before);
    let mut accounts = BTreeMap::new();
    let seen: BTreeSet<_> = previous
        .into_iter()
        .flat_map(|s| s.accounts.values())
        .flat_map(|a| a.day.iter().map(String::as_str))
        .collect();
    let mut rates = currencies::PeriodRates::new(&at.base_currency);
    for line in &plan.account_forecast.accounts {
        if line.outside_period {
            continue;
        }
        let old = previous.and_then(|s| s.accounts.get(&line.id));
        let from = previous
            .filter(|_| old.is_some())
            .map_or(&at.today, |s| &s.at.today);
        let (mut since, day) = movements(conn, &line.id, from, &at.today, &seen)?;
        let opening: i64 = conn.query_row(
            "SELECT CASE WHEN opening_date<=?2 THEN opening_balance ELSE 0 END FROM accounts WHERE id=?1",
            params![line.id,at.today], |r|r.get(0))?;
        let mut convert = |balance: i64| -> Result<i128> {
            rates
                .convert(conn, balance, &line.currency_code, &at.today)?
                .map(i128::from)
                .ok_or_else(|| Error::Validation("Нужен курс для сравнения остатков".into()))
        };
        let balance = line.before.start;
        let converted = exact(convert(balance)?)?;
        let name = &line.name;
        if let Some(old) = old.filter(|a| a.currency == line.currency_code) {
            // Отделяем переоценку остатка от движения средств. Разности считаем
            // в валюте счёта и конвертируем нарастающий итог, сохраняя копейки.
            let mut last = convert(old.balance)?;
            parts.line("Изменение курсов", name, last - i128::from(old.converted))?;
            add(
                &mut since,
                "Начальные остатки".into(),
                i128::from(opening) - i128::from(old.opening),
            )?;
            let mut running = i128::from(old.balance);
            let late = i128::from(balance)
                - running
                - since.values().map(|v| i128::from(*v)).sum::<i128>();
            add(&mut since, "Поздние правки".into(), late)?;
            for (kind, change) in since {
                running += i128::from(change);
                let next = convert(exact(running)?)?;
                parts.line(&kind, name, next - last)?;
                last = next;
            }
        } else if previous.is_some() {
            let before = old.map_or(0, |v| v.converted);
            parts.line(
                "Состав счетов",
                name,
                i128::from(converted) - i128::from(before),
            )?;
        }
        accounts.insert(
            line.id.clone(),
            Account {
                currency: line.currency_code.clone(),
                balance,
                converted,
                opening,
                day,
            },
        );
    }
    let mut planned = Totals::new();
    for (item, sign) in plan
        .before
        .payments
        .iter()
        .map(|i| (i, -1i128))
        .chain(plan.inflows.iter().map(|i| (i, 1i128)))
    {
        let key = format!("{} · {}", item.date, item.title);
        add(&mut planned, key, sign * i128::from(item.amount))?;
    }
    let mut reserves = Totals::new();
    for part in &plan.before.reserves {
        add(
            &mut reserves,
            format!("{} · {}", part.account, part.name),
            -i128::from(part.amount),
        )?;
    }
    if let Some(old) = previous {
        for (id, a) in &old.accounts {
            if !accounts.contains_key(id) {
                parts.line(
                    "Состав счетов",
                    "Больше не участвуют",
                    -i128::from(a.converted),
                )?;
            }
        }
        parts.diff("Предстоящие платежи и поступления", &old.planned, &planned)?;
        parts.diff("Резервы", &old.reserves, &reserves)?;
    }
    Ok(Snapshot {
        at,
        accounts,
        planned,
        reserves,
    })
}

/// Записываем только подтверждённое отображение текущего плана. При смене
/// бюджета, курса, даты или суммы за время показа устаревшие данные отбрасываем.
pub fn observe(
    conn: &mut Connection,
    today: &str,
    expected: &Expected,
) -> Result<Option<Comparison>> {
    let tx = conn.transaction()?;
    if expected.today != today || settings::get(&tx, "hide_amounts")?.as_deref() != Some("0") {
        return Ok(None);
    }
    let plan = free_money::preview_purchase(&tx, today, None, None)?;
    if !plan.before.missing_rates.is_empty() || &Expected::from(&plan.before) != expected {
        return Ok(None);
    }
    let stored: Option<String> = tx
        .query_row(
            "SELECT snapshot FROM home_free_view WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let old: Option<Snapshot> = stored.as_deref().and_then(|s| serde_json::from_str(s).ok());
    let previous = old
        .as_ref()
        .filter(|s| s.at.base_currency == expected.base_currency && s.at.today.as_str() <= today);
    let mut parts = Breakdown::default();
    let next = snapshot(&tx, &plan, previous, &mut parts)?;
    let delta = previous
        .map(|s| exact(i128::from(expected.free) - i128::from(s.at.free)))
        .transpose()?;
    let comparison = Comparison {
        previous_date: previous.map(|s| s.at.today.clone()),
        previous_amount: previous.map(|s| s.at.free),
        previous_until: previous.map(|s| s.at.until.clone()),
        current: expected.free,
        delta,
        changes: parts.finish(delta.unwrap_or_default())?,
        reset: previous.is_none() && stored.is_some(),
    };
    let encoded = serde_json::to_string(&next)
        .map_err(|_| Error::Validation("Не удалось сохранить точку сравнения".into()))?;
    if stored.as_ref() != Some(&encoded) {
        tx.execute(
            "INSERT INTO home_free_view(singleton, snapshot) VALUES(1, ?1)
                    ON CONFLICT(singleton) DO UPDATE SET snapshot=excluded.snapshot",
            [encoded],
        )?;
    }
    tx.commit()?;
    Ok(Some(comparison))
}
