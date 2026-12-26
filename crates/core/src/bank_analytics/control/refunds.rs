//! Показать влияние уже связанных возвратов, не меняя ни одной строки.
//! Предложение относится к конкретным сторонам выписки и текущему выбору.
use super::{comparison, display_units, safe, snapshot, Input, Mode, ResultView, Snapshot};
use crate::bank_analytics::{included_refunds, INCLUDED};
use crate::reconciliation::edits::{self, Destination, Selection};
use crate::{bank_inclusion, currencies, error::invalid, settings, Error, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Refund {
    pub id: String,
    pub ids: Vec<String>,
    pub account_id: String,
    pub amount: i64,
    pub currency: String,
    pub date: String,
    pub payee: String,
    pub bank_flag: Option<bool>,
    pub reason: &'static str,
    pub blocked: Option<&'static str>,
    pub purchase_id: String,
    pub purchase_account_id: String,
    pub purchase_date: String,
    pub purchase_currency: String,
    pub purchase_payee: String,
    pub purchase: i64,
    pub remaining: i64,
    pub after: i64,
    #[serde(skip)]
    anchor: String,
    #[serde(skip)]
    version: String,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    // Для таблицы сохраняем полную точность независимо от вида карточек.
    pub income: i64,
    pub expense: i64,
    pub after_expense: i64,
    pub missing: Vec<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub result: ResultView,
    pub other: Option<ResultView>,
    pub other_after_gap: Option<i64>,
    pub with_transfers: Totals,
    pub without_transfers: Totals,
    pub after_gap: i64,
    pub refunds: Vec<Refund>,
    pub revision: String,
}

fn candidates(tx: &Connection, input: &Input, data: &Snapshot) -> Result<Vec<Refund>> {
    // Отбор по покупке, даже если деньги зачислили на другую карту позже.
    // Находим только существующую связь refund_of. Сумма не создаёт связь.
    let mut statement = tx.prepare(&format!(
        "{}, returned AS (
             SELECT anchor, account_id, SUM(signed_amount) AS amount
             FROM included_refunds GROUP BY anchor, account_id
         )
         SELECT t.id, b.account_id, b.signed_amount, dest.currency_code, t.date,
                coalesce(t.payee,''), b.in_analytics, b.inclusion_override, b.is_manual,
                p.anchor, p.id, p.account_id, orig.bank_date, a.currency_code, coalesce(paid.payee,''),
                orig.signed_amount, coalesce(r.amount,0), paid.split_id IS NOT NULL,
                orig.inclusion_override, orig.in_analytics, orig.is_manual,
                t.type='income' AND t.refund AND t.amount=b.signed_amount
                    AND t.account_id=b.account_id AND t.date=b.bank_date AND t.split_id IS NULL
                    AND t.debt_id IS NULL AND paid.type='expense' AND paid.status='cleared',
                json_array(b.revision,orig.revision,t.updated_at,paid.updated_at,
                    b.source_stamp,orig.source_stamp,b.category,orig.category)
         FROM transactions t JOIN purchases p ON p.id=t.refund_of
         JOIN transactions paid ON paid.id=p.id
         JOIN bank_analytics_legs b ON b.transaction_id=t.id
         JOIN bank_analytics_legs orig ON orig.transaction_id=p.anchor AND orig.account_id=p.account_id
         JOIN accounts a ON a.id=p.account_id JOIN accounts dest ON dest.id=b.account_id
         LEFT JOIN returned r ON r.anchor=p.anchor AND r.account_id=p.account_id
         WHERE t.status='cleared' AND b.signed_amount>0 AND NOT ({INCLUDED})
           AND orig.bank_date BETWEEN ?1 AND ?2
           AND p.account_id IN (SELECT value FROM json_each(?3))
         ORDER BY orig.bank_date DESC,p.anchor,t.date,t.id,b.account_id",
        included_refunds()
    ))?;
    let mut rows = statement.query(params![input.from, input.to, data.accounts])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let currency: String = row.get(3)?;
        let bank_flag: Option<bool> = row.get(6)?;
        let anchor: String = row.get(9)?;
        let purchase_currency: String = row.get(13)?;
        let purchase = safe(-i128::from(row.get::<_, i64>(15)?))?;
        let remaining = (purchase - row.get::<_, i64>(16)?).max(0);
        let reason = if row.get::<_, Option<bool>>(7)? == Some(false) {
            "Возврат исключён вручную"
        } else if row.get::<_, bool>(8)? {
            "Нет отдельной строки возврата в выписке"
        } else if bank_flag == Some(false) {
            "Банк исключил возврат из аналитики"
        } else {
            "В выписке нет отметки об учёте возврата"
        };
        let part = data.with.parts.get(&anchor);
        let blocked = if currency != purchase_currency {
            Some("Валюты покупки и возврата различаются.")
        } else if !row.get::<_, bool>(21)? {
            Some("Реквизиты операции изменились. Проверьте записи в журнале.")
        } else if remaining == 0 {
            Some("Покупка уже полностью возвращена.")
        } else if row.get::<_, Option<bool>>(18)? == Some(false) {
            Some("Сама покупка исключена вручную.")
        } else if row.get::<_, Option<bool>>(18)?.is_none()
            && row.get::<_, Option<bool>>(19)? != Some(true)
        {
            Some(if row.get::<_, bool>(20)? {
                "Покупка без строки выписки не включена в аналитику."
            } else {
                "Банк не отметил саму покупку для учёта."
            })
        } else if part.is_some_and(|p| p.missing_rate) {
            Some("Нет курса на дату покупки.")
        } else if part.is_none_or(|p| p.expense <= 0) {
            Some("Покупка не входит в траты с текущими настройками переводов.")
        } else {
            None
        };
        let ids = if row.get::<_, bool>(17)? {
            crate::guidance::expand_receipts(tx, &[anchor.clone(), id.clone()])?
        } else {
            vec![anchor.clone(), id.clone()]
        };
        result.push(Refund {
            id,
            ids,
            account_id: row.get(1)?,
            amount: safe(i128::from(row.get::<_, i64>(2)?))?,
            currency,
            date: row.get(4)?,
            payee: row.get(5)?,
            bank_flag,
            reason,
            blocked,
            anchor,
            purchase_id: row.get(10)?,
            purchase_account_id: row.get(11)?,
            purchase_date: row.get(12)?,
            purchase_currency,
            purchase_payee: row.get(14)?,
            purchase,
            remaining,
            after: remaining,
            version: row.get(22)?,
        });
    }
    Ok(result)
}

pub(super) struct Reduction {
    pub amount: i128,
    pub ids: Vec<String>,
    after: i64,
}

type Reductions = BTreeMap<String, Reduction>;

// У частей одного чека общий вычет. Конвертируем остатки до и после,
// чтобы частичные возвраты не округлялись по отдельности.
pub(super) fn reductions(
    tx: &Connection,
    base: &str,
    rows: &[Refund],
    selection: Option<&BTreeSet<&String>>,
) -> Result<Reductions> {
    let mut groups = BTreeMap::new();
    for row in rows {
        if row.blocked.is_some() || selection.is_some_and(|ids| !ids.contains(&row.id)) {
            continue;
        }
        let (_, after, ids) =
            groups
                .entry(row.anchor.clone())
                .or_insert((row, row.remaining, Vec::new()));
        *after = (*after - row.amount).max(0);
        ids.push(row.id.clone());
    }
    let mut result = BTreeMap::new();
    let mut rates = currencies::PeriodRates::new(base);
    for (anchor, (row, after, ids)) in groups {
        let mut convert = |n| {
            rates
                .convert(tx, n, &row.purchase_currency, &row.purchase_date)?
                .ok_or_else(|| Error::Validation("Нет курса на дату покупки.".into()))
        };
        let amount = i128::from(convert(-after)?) - i128::from(convert(-row.remaining)?);
        result.insert(anchor, Reduction { amount, ids, after });
    }
    Ok(result)
}

fn totals(mode: &Mode, reductions: &Reductions) -> Result<Totals> {
    let sums = &mode.totals.sums;
    let mut after = i128::from(sums.expense);
    for (anchor, change) in reductions {
        if mode.parts.get(anchor).is_some_and(|p| p.expense > 0) {
            after -= change.amount;
        }
    }
    Ok(Totals {
        income: safe(sums.income.into())?,
        expense: safe(sums.expense.into())?,
        after_expense: safe(after)?,
        missing: sums.missing_rates.clone(),
    })
}

fn calculate(tx: &Connection, input: &Input, selected: &[String]) -> Result<Preview> {
    let mut data = snapshot(tx, input)?;
    let mut refunds = candidates(tx, input, &data)?;
    let ids = selected.iter().collect::<BTreeSet<_>>();
    let mut found = BTreeSet::new();
    for row in &refunds {
        if ids.contains(&row.id) && (row.blocked.is_some() || !found.insert(&row.id)) {
            return invalid("Проверьте связь возврата с покупкой и обновите сверку.");
        }
    }
    if found.len() != selected.len() {
        return invalid("Выбранные возвраты изменились. Обновите сверку.");
    }
    let result = comparison(tx, input, &data, &refunds)?;
    let changes = reductions(tx, &input.currency, &refunds, Some(&ids))?;
    for row in &mut refunds {
        if let Some(change) = changes.get(&row.anchor) {
            row.after = change.after;
        }
    }
    let with_transfers = totals(&data.with, &changes)?;
    let without_transfers = totals(&data.without, &changes)?;
    let after = if input.without_transfers {
        without_transfers.after_expense
    } else {
        with_transfers.after_expense
    };
    let after_gap = display_units(after, data.scale)? - input.expense;
    // Обе пары используют одну транзакцию, один набор курсов и одни возвраты.
    let (other, other_after_gap) = if let Some(pair) = &input.other {
        let opposite = Input {
            without_transfers: !input.without_transfers,
            whole: pair.whole,
            expense: pair.expense,
            income: pair.income,
            other: None,
            ..input.clone()
        };
        data.scale = super::card_scale(tx, &opposite)?;
        let amount = if opposite.without_transfers {
            without_transfers.after_expense
        } else {
            with_transfers.after_expense
        };
        (
            Some(comparison(tx, &opposite, &data, &refunds)?),
            Some(display_units(amount, data.scale)? - pair.expense),
        )
    } else {
        (None, None)
    };
    let mut out = Preview {
        result,
        other,
        other_after_gap,
        with_transfers,
        without_transfers,
        after_gap,
        refunds,
        revision: String::new(),
    };
    let options = settings::get(tx, "bank_transfer_settings")?;
    let versions: Vec<_> = out
        .refunds
        .iter()
        .map(|r| (&r.anchor, &r.version))
        .collect();
    let data = serde_json::to_vec(&(input, selected, options, versions, &out))
        .map_err(|e| Error::Validation(e.to_string()))?;
    out.revision = format!("{:x}", Sha256::digest(data));
    Ok(out)
}

pub fn preview(conn: &Connection, input: Input, selected: Vec<String>) -> Result<Preview> {
    let tx = conn.unchecked_transaction()?;
    calculate(&tx, &input, &selected)
}

pub fn confirm(
    conn: &mut Connection,
    input: Input,
    selected: Vec<String>,
    revision: &str,
    approval: Option<&str>,
) -> Result<()> {
    if selected.is_empty() {
        return invalid("Сначала выберите возвраты.");
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let quote = calculate(&tx, &input, &selected)?;
    if quote.revision != revision {
        return invalid("Условия сверки изменились. Сравните суммы ещё раз.");
    }
    if quote.result.source_rows == 0 || !quote.with_transfers.missing.is_empty() {
        return invalid("Для исправления нужны строки выписки и курсы на даты операций.");
    }
    let ids = selected.iter().collect::<BTreeSet<_>>();
    let rows = quote.refunds.iter().filter(|row| ids.contains(&row.id));
    let affected = rows.clone().flat_map(|r| r.ids.clone()).collect::<Vec<_>>();
    edits::confirm(
        &tx,
        "confirm_bank_refunds",
        Selection::Rows(&affected),
        Destination::default(),
        approval,
    )?;
    for row in rows {
        bank_inclusion::set_in_tx(&tx, &row.id, Some(&row.account_id), Some(true))?;
    }
    // До фиксации сверяем оба обещанных итога с обычным расчётом журнала.
    let actual = snapshot(&tx, &input)?;
    for (mode, expected) in [
        (actual.with, quote.with_transfers),
        (actual.without, quote.without_transfers),
    ] {
        let sums = mode.totals.sums;
        if sums.expense != expected.after_expense
            || sums.income != expected.income
            || !sums.missing_rates.is_empty()
        {
            return invalid("Итоги не совпали с предпросмотром. Изменения отменены.");
        }
    }
    tx.commit()?;
    Ok(())
}
