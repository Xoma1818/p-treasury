//! Сопоставление с двумя контрольными суммами на экране банка.
//! Совпадение гипотезы не даёт разрешения менять учёт операции.
use super::{for_month, BankSums};
use crate::{
    accounts, currencies,
    error::invalid,
    time,
    transactions::{Contributions, Filter},
    Error, Result,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod refunds;
pub use refunds::{confirm, preview, Preview};

/// Дополнительная пара карточек для противоположного режима за те же даты.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardTotals {
    pub whole: bool,
    pub expense: i64,
    pub income: i64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub from: String,
    pub to: String,
    pub accounts: Vec<String>,
    pub without_transfers: bool,
    pub currency: String,
    pub whole: bool,
    pub expense: i64,
    pub income: i64,
    pub other: Option<CardTotals>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Hint {
    pub label: &'static str,
    pub ids: Vec<String>,
    pub matches: bool,
    pub expense: i64,
    pub income: i64,
}
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResultView {
    pub source_rows: usize,
    pub unknown: i64,
    pub missing: Vec<String>,
    pub expense: i64,
    pub income: i64,
    pub expense_gap: i64,
    pub income_gap: i64,
    pub hints: Vec<Hint>,
}

fn safe(v: i128) -> Result<i64> {
    if v.unsigned_abs() > 9_007_199_254_740_991 {
        return invalid("Сумма вне точного диапазона");
    }
    Ok(v as i64)
}

fn display_units(amount: i64, scale: i64) -> Result<i64> {
    // Карточка без копеек отбрасывает дробную часть только после суммирования.
    safe(i128::from(amount / scale) * i128::from(scale))
}

pub fn compare(conn: &Connection, input: Input) -> Result<ResultView> {
    Ok(preview(conn, input, vec![])?.result)
}

struct Mode {
    totals: BankSums,
    parts: Contributions,
}

struct Snapshot {
    with: Mode,
    without: Mode,
    scale: i64,
    accounts: String,
}

fn card_scale(tx: &Connection, input: &Input) -> Result<i64> {
    let scale = if input.whole {
        10i64
            .checked_pow(currencies::minor_units(tx, &input.currency)?)
            .ok_or_else(super::sum_overflow)?
    } else {
        1
    };
    for v in [input.income, input.expense] {
        safe(i128::from(v))?;
        if v < 0 {
            return invalid("Проверьте суммы банка");
        }
        if v % scale != 0 {
            return invalid("Для сравнения с копейками включите точное сравнение");
        }
    }
    Ok(scale)
}

fn snapshot(tx: &Connection, input: &Input) -> Result<Snapshot> {
    time::check_date(&input.from)?;
    time::check_date(&input.to)?;
    let base = currencies::base_currency(tx)?;
    if input.currency != base
        || input.to < input.from
        || input.accounts.is_empty()
        || input.accounts.iter().collect::<BTreeSet<_>>().len() != input.accounts.len()
    {
        return invalid("Проверьте валюту, счета, даты и суммы банка");
    }
    let scale = card_scale(tx, input)?;
    for id in &input.accounts {
        accounts::head(tx, id)?;
    }
    let selected =
        serde_json::to_string(&input.accounts).map_err(|e| Error::Validation(e.to_string()))?;
    let filter = Filter {
        date_from: Some(input.from.clone()),
        date_to: Some(input.to.clone()),
        ..Default::default()
    };
    let mode = |transfers| -> Result<Mode> {
        let (totals, parts) = for_month(tx, &filter, transfers, selected.clone(), true)?;
        Ok(Mode { totals, parts })
    };
    Ok(Snapshot {
        with: mode(true)?,
        without: mode(false)?,
        scale,
        accounts: selected,
    })
}

fn comparison(
    tx: &Connection,
    input: &Input,
    data: &Snapshot,
    refunds: &[refunds::Refund],
) -> Result<ResultView> {
    let (current, alternative) = if input.without_transfers {
        (&data.without, &data.with)
    } else {
        (&data.with, &data.without)
    };
    let (main, parts) = (&current.totals, &current.parts);
    let (other, alt) = (&alternative.totals, &alternative.parts);
    let scale = data.scale;
    let expense = display_units(main.sums.expense, scale)?;
    let income = display_units(main.sums.income, scale)?;
    let unknown:i64=tx.query_row(&format!("{} SELECT COUNT(*) FROM bank_analytics_legs b JOIN transactions t ON t.id=b.transaction_id
       LEFT JOIN purchases p ON t.refund_of=p.id
       LEFT JOIN bank_analytics_legs orig ON orig.transaction_id=p.anchor AND orig.account_id=p.account_id
       WHERE t.status='cleared' AND coalesce(orig.bank_date,b.bank_date) BETWEEN ?1 AND ?2
       AND coalesce(orig.account_id,b.account_id) IN (SELECT value FROM json_each(?3))
       AND NOT b.is_manual AND b.in_analytics IS NULL AND b.inclusion_override IS NULL",super::refund_purchases()),
       params![input.from,input.to,data.accounts],|r|r.get(0))?;
    let mut out = ResultView {
        expense,
        income,
        unknown,
        source_rows: main.source_rows,
        expense_gap: expense - input.expense,
        income_gap: income - input.income,
        missing: main.sums.missing_rates.clone(),
        hints: vec![],
    };
    if !out.missing.is_empty()
        || main.source_rows == 0
        || (out.expense_gap == 0 && out.income_gap == 0)
    {
        return Ok(out);
    }
    let mut suggest = |label, ids: Vec<String>, expense: i64, income: i64| -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let expense = display_units(expense, scale)?;
        let income = display_units(income, scale)?;
        let ids = crate::guidance::expand_receipts(tx, &ids)?;
        out.hints.push(Hint {
            label,
            ids,
            matches: expense == input.expense && income == input.income,
            expense,
            income,
        });
        Ok(())
    };
    if other.sums.missing_rates.is_empty() {
        let ids = parts
            .iter()
            .filter(|(id, p)| {
                alt.get(*id)
                    .is_some_and(|q| q.expense != p.expense || q.income != p.income)
            })
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>();
        suggest(
            if input.without_transfers {
                "Если включить переводы"
            } else {
                "Если убрать переводы"
            },
            ids.into_iter().collect(),
            other.sums.expense,
            other.sums.income,
        )?;
    }
    // Возврат относится к дате и счёту покупки. Учитываем её курс и
    // верхнюю границу вычета после уже учтённых частичных возвратов.
    let groups = refunds::reductions(tx, &input.currency, refunds, None)?;
    let mut total = 0i128;
    let mut all = Vec::new();
    // Ищем до трёх объяснений без перебора всех пар. Сравнение целых
    // единиц допускает любой остаток внутри последней единицы.
    let gap = i128::from(main.sums.expense) - i128::from(input.expense);
    let mut previous = BTreeMap::<i128, Vec<String>>::new();
    let mut shown = 0;
    for (id, change) in groups {
        let reduction = change.amount;
        if reduction <= 0
            || parts
                .get(&id)
                .is_none_or(|p| reduction > i128::from(p.expense))
        {
            continue;
        }
        let mut ids = change.ids;
        ids.push(id);
        total += reduction;
        all.extend(ids.clone());
        let next = safe(i128::from(main.sums.expense) - reduction)?;
        if shown < 3 && display_units(next, scale)? == input.expense {
            suggest(
                "Если учесть возврат к этой покупке",
                ids.clone(),
                next,
                main.sums.income,
            )?;
            shown += 1;
        }
        let upper = gap - reduction;
        if shown < 3 && upper > 0 {
            let lower = upper - i128::from(scale) + 1;
            if let Some((other, first)) = previous.range(lower..=upper).next_back() {
                let mut both = first.clone();
                both.extend(ids.iter().cloned());
                suggest(
                    "Если учесть возвраты к двум покупкам",
                    both,
                    safe(i128::from(next) - other)?,
                    main.sums.income,
                )?;
                shown += 1;
            }
        }
        if shown < 3 && reduction < gap {
            previous.entry(reduction).or_insert(ids);
        }
    }
    if !all.is_empty() && out.expense_gap > 0 {
        suggest(
            "Если учесть все пропущенные возвраты",
            all,
            safe(i128::from(main.sums.expense) - total)?,
            main.sums.income,
        )?;
    }
    out.hints.sort_by_key(|h| !h.matches);
    let mut seen = BTreeSet::new();
    out.hints.retain(|h| seen.insert(h.ids.clone()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;
    #[test]
    fn compares_a_purchase_with_later_excluded_refund() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        c.execute_batch("INSERT INTO accounts(id,name,type,currency_code,opening_date,created_at,updated_at)
        VALUES ('a','Card','debit','RUB','2026-01-01','x','x');
        INSERT INTO import_batches(id,created_at,origin,file_name) VALUES('b','2026-03-01','manual','example.csv');
        INSERT INTO categories(id,name,kind,created_at,updated_at) VALUES('cat','Food','expense','x','x');
        INSERT INTO transactions(id,type,date,account_id,amount,refund,refund_of,import_id,category_id,created_at,updated_at)
        VALUES ('p','expense','2026-01-15','a',10051,0,NULL,'b','cat','x','x'),('r','income','2026-02-01','a',2250,1,'p','b','cat','x','x');
        INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
        VALUES ('p','a','b','2026-01-15',-10051,'Food',1),('r','a','b','2026-02-01',2250,'Food',0);").unwrap();
        let count = c.total_changes();
        let mut input = Input {
            from: "2026-01-01".into(),
            to: "2026-01-31".into(),
            accounts: vec!["a".into()],
            currency: "RUB".into(),
            without_transfers: false,
            whole: true,
            other: None,
            expense: 7800,
            income: 0,
        };
        let r = compare(c, input).unwrap();
        assert_eq!((r.expense, r.expense_gap, r.hints.len()), (10000, 2200, 1));
        assert!(r.hints[0].matches);
        input = Input {
            from: "2026-01-01".into(),
            to: "2026-01-31".into(),
            accounts: vec!["a".into()],
            currency: "RUB".into(),
            without_transfers: true,
            whole: false,
            other: None,
            expense: 10051,
            income: 0,
        };
        assert_eq!(count, c.total_changes());
        c.execute(
            "UPDATE bank_leg_versions SET in_analytics=NULL WHERE transaction_id='r'",
            [],
        )
        .unwrap();
        let r = compare(c, input).unwrap();
        assert_eq!((r.expense_gap, r.unknown), (0, 1));
    }

    #[test]
    fn suggests_two_distinct_purchases_but_never_counts_a_refund_twice() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        c.execute_batch("INSERT INTO accounts(id,name,type,currency_code,opening_date,created_at,updated_at)
            VALUES ('a','Card','debit','RUB','2026-01-01','x','x');
            INSERT INTO import_batches(id,created_at,origin,file_name) VALUES('b','2026-03-01','manual','example.csv');
            INSERT INTO categories(id,name,kind,created_at,updated_at) VALUES('cat','Food','expense','x','x');").unwrap();
        for (i, refund) in [1225, 4637, 2650].iter().enumerate() {
            let p = format!("p{i}");
            let r = format!("r{i}");
            c.execute("INSERT INTO transactions(id,type,date,account_id,amount,refund,refund_of,import_id,category_id,created_at,updated_at)
                VALUES (?1,'expense','2026-01-15','a',10000,0,NULL,'b','cat','x','x'),(?2,'income','2026-02-01','a',?3,1,?1,'b','cat','x','x')",
                params![p,r,refund]).unwrap();
            c.execute("INSERT INTO bank_leg_versions(transaction_id,account_id,import_id,bank_date,signed_amount,category,in_analytics)
                VALUES (?1,'a','b','2026-01-15',-10000,'Food',1),(?2,'a','b','2026-02-01',?3,'Food',0)",
                params![p,r,refund]).unwrap();
        }
        let run = |expense, whole| {
            compare(
                c,
                Input {
                    from: "2026-01-01".into(),
                    to: "2026-01-31".into(),
                    accounts: vec!["a".into()],
                    currency: "RUB".into(),
                    without_transfers: false,
                    whole,
                    other: None,
                    expense,
                    income: 0,
                },
            )
            .unwrap()
        };
        let count = c.total_changes();
        for result in [run(24100, true), run(24138, false)] {
            assert!(result.hints[0].matches);
            assert_eq!(result.hints[0].ids.len(), 4);
            assert!(result.hints[0].ids.iter().all(|id| !id.ends_with('2')));
        }
        assert!(!run(27550, false).hints.iter().any(|h| h.matches));
        assert_eq!(count, c.total_changes());
    }
}
