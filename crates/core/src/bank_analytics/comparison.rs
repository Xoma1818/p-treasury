//! Сверяем две аналитики на одном снимке бюджета. Группируем уже пересчитанные
//! вклады, чтобы не потерять копейки на курсах, долях и частичных возвратах.

use super::{sums_with_trace, BankLeg};
use crate::error::invalid;
use crate::transactions::{self, Contribution, Contributions, Filter, Sums};
use crate::{accounts, currencies, time, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonInput {
    pub from: Option<String>,
    pub to: Option<String>,
    pub account_id: Option<String>,
    pub without_transfers: bool,
    /// Главная использует доли и даты учёта. Журнал по умолчанию — даты движения.
    pub counted: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub regular: Sums,
    pub bank: Sums,
    pub rows: Vec<ComparisonRow>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonRow {
    /// Все части покупки и связанные возвраты, в том числе за границами отбора.
    pub ids: Vec<String>,
    pub date: String,
    pub payee: Option<String>,
    pub reason: &'static str,
    pub regular_income: i64,
    pub regular_expense: i64,
    pub bank_income: i64,
    pub bank_expense: i64,
}

// Чем ниже в перечне, тем приоритетнее причина. Обе стороны перевода,
// части чека и возвраты получают одну строку и одно объяснение на группу.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum Reason {
    #[default]
    Different,
    Split,
    Own,
    Dates,
    Accounts,
    Spread,
    Refund,
    Excluded,
    NoSource,
    NoFlag,
    BankExcluded,
    Loan,
    Rounding,
    TransferCategory,
    TransferSettings,
    RefundExcluded,
    OrphanRefund,
    MissingRate,
}

impl Reason {
    fn label(self) -> &'static str {
        match self {
            Self::Different => "Проверьте сумму, дату и счёт в выписке и журнале",
            Self::Split => "В выписке одна покупка, в Kazna — части чека",
            Self::Own => "Свой перевод исключён из обычных итогов Kazna",
            Self::Dates => "Даты в выписке и журнале различаются",
            Self::Accounts => "Счёт в выписке отличается от счёта в журнале",
            Self::Spread => "В Kazna расход распределён по месяцам",
            Self::Excluded => "В Kazna исключена операция или категория",
            Self::NoSource => "Нет строки выписки для этой стороны операции",
            Self::NoFlag => "В выписке нет отметки об учёте в аналитике",
            Self::BankExcluded => "Операция исключена из банковской аналитики",
            Self::Loan => "Основной долг не входит в доходы и расходы Kazna",
            Self::Rounding => "Округление покупки — отдельный перевод в Инвесткопилку",
            Self::TransferCategory => "В «Как в банке» исключена категория «Переводы»",
            Self::TransferSettings => "Перевод исключён настройками операций",
            Self::Refund => "В «Как в банке» учтённый возврат уменьшает покупку на её дату",
            Self::RefundExcluded => "Возврат исключён из банковской аналитики",
            Self::OrphanRefund => "Возврат не связан с покупкой",
            Self::MissingRate => "Нет курса на дату операции или её части",
        }
    }
}

pub(super) type Trace = HashMap<String, BankPart>;

#[derive(Default)]
pub(super) struct BankPart {
    pub(super) sums: Contribution,
    reason: Reason,
}

impl BankPart {
    pub(super) fn observe(
        &mut self,
        leg: &BankLeg,
        manual: bool,
        included: bool,
        excluded: bool,
        include_transfers: bool,
    ) {
        let reason = if !included && manual {
            Reason::NoSource
        } else if !included && leg.in_analytics.is_none() {
            Reason::NoFlag
        } else if !included {
            Reason::BankExcluded
        } else if excluded && include_transfers {
            Reason::TransferSettings
        } else if excluded {
            Reason::TransferCategory
        } else {
            Reason::Different
        };
        self.reason = self.reason.max(reason);
    }
}

#[derive(Default)]
struct Group {
    row: ComparisonRow,
    reason: Reason,
}

pub(super) fn rows(
    conn: &Connection,
    filter: &Filter,
    mut regular: Contributions,
    mut bank: Trace,
    without_transfers: bool,
) -> Result<Vec<ComparisonRow>> {
    let changed = regular
        .keys()
        .chain(bank.keys().filter(|id| !regular.contains_key(*id)))
        .filter(|id| {
            let a = regular.get(*id);
            let b = bank.get(*id).map(|p| &p.sums);
            let values =
                |v: Option<&Contribution>| v.map(|c| (c.income, c.expense)).unwrap_or_default();
            a.is_some_and(|c| c.missing_rate)
                || b.is_some_and(|c| c.missing_rate)
                || values(a) != values(b)
        })
        .collect::<Vec<_>>();
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    // Измениться могла лишь одна часть или возврат. Для расшифровки нужны
    // также исходная покупка и остальные части, в том числе вне периода.
    let mut stmt = conn.prepare(&format!(
        "{}, roots AS (
            SELECT COALESCE(t.refund_of, t.id) AS id FROM transactions t
            WHERE t.id IN (SELECT value FROM json_each(?1))
         ), parts AS (
            SELECT id FROM roots
            UNION SELECT p.id FROM roots r JOIN transactions t ON t.id=r.id
                JOIN transactions p ON p.split_id=t.split_id
         ), related AS (
            SELECT id FROM parts
            UNION SELECT r.id FROM transactions r JOIN parts p ON p.id=r.refund_of
         )
         SELECT COALESCE(p.split_id,p.id,t.split_id,t.id) AS group_id, t.id,t.date,t.payee,
                t.refund, t.split_id IS NOT NULL AS split, t.spread_months IS NOT NULL AS spread,
                t.id IN (SELECT id FROM analytics_excluded_transactions) AS excluded,
                t.unpaired_own_transfer OR t.type='transfer' AS own,
                t.refund AND t.refund_of IS NULL AS orphan,
                t.id IN (SELECT id FROM included_refunds) AS included_refund,
                EXISTS(SELECT 1 FROM bank_legs b WHERE b.transaction_id=t.id AND b.bank_date<>t.date) AS different_date,
                EXISTS(SELECT 1 FROM bank_legs b WHERE b.transaction_id=t.id
                    AND b.account_id<>t.account_id AND b.account_id IS NOT t.to_account_id) AS different_account,
                EXISTS(SELECT 1 FROM tbank_roundings x WHERE x.transfer_id=t.id) AS rounding,
                t.debt_id IS NOT NULL AND t.type='transfer' AS loan
         FROM related x JOIN transactions t ON t.id=x.id
         LEFT JOIN transactions p ON p.id=t.refund_of
         WHERE t.status='cleared'
         ORDER BY t.refund_of IS NOT NULL,t.date,t.id",
         super::included_refunds()
    ))?;
    let mut cursor = stmt.query([serde_json::json!(changed).to_string()])?;
    let mut groups = BTreeMap::<String, Group>::new();
    while let Some(record) = cursor.next()? {
        let group = groups.entry(record.get("group_id")?).or_default();
        let id: String = record.get("id")?;
        let ledger = regular.remove(&id).unwrap_or_default();
        let source = bank.remove(&id).unwrap_or_default();
        let flag = |name: &str| record.get::<_, bool>(name);
        let hint = if ledger.missing_rate || source.sums.missing_rate {
            Reason::MissingRate
        } else if flag("rounding")? {
            Reason::Rounding
        } else if flag("loan")? {
            Reason::Loan
        } else if flag("orphan")? {
            Reason::OrphanRefund
        } else if flag("included_refund")? {
            Reason::Refund
        } else if flag("refund")? && ledger.expense != 0 {
            Reason::RefundExcluded
        } else if flag("excluded")? {
            Reason::Excluded
        } else if filter.counted && flag("spread")? {
            Reason::Spread
        } else if flag("different_account")? {
            Reason::Accounts
        } else if flag("different_date")? {
            Reason::Dates
        } else if without_transfers && flag("own")? {
            Reason::Own
        } else if flag("split")? {
            Reason::Split
        } else {
            Reason::Different
        };
        group.reason = group.reason.max(hint).max(source.reason);
        let row = &mut group.row;
        if row.ids.is_empty() {
            row.date = record.get("date")?;
            row.payee = record.get("payee")?;
        }
        row.ids.push(id);
        for (sum, amount) in [
            (&mut row.regular_income, ledger.income),
            (&mut row.regular_expense, ledger.expense),
            (&mut row.bank_income, source.sums.income),
            (&mut row.bank_expense, source.sums.expense),
        ] {
            *sum = sum.checked_add(amount).ok_or_else(super::sum_overflow)?;
        }
    }
    let mut rows = Vec::new();
    for Group { mut row, reason } in groups.into_values() {
        if row.regular_income != row.bank_income
            || row.regular_expense != row.bank_expense
            || reason == Reason::MissingRate
        {
            row.reason = reason.label();
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(rows)
}

pub fn compare(conn: &mut Connection, input: ComparisonInput) -> Result<Comparison> {
    for date in [&input.from, &input.to].into_iter().flatten() {
        time::check_date(date)?;
    }
    if matches!((&input.from,&input.to),(Some(a),Some(b)) if a > b) {
        return invalid("Проверьте начало и конец периода");
    }
    let tx = conn.transaction()?;
    if let Some(id) = &input.account_id {
        if accounts::head(&tx, id)?.currency_code != currencies::base_currency(&tx)? {
            return invalid(
                "Итоги в разных валютах. Выберите все счета или счёт в основной валюте.",
            );
        }
    }
    let filter = Filter {
        date_from: input.from,
        date_to: input.to,
        account_id: input.account_id,
        counted: input.counted,
        ..Filter::default()
    };
    let mut ledger = Contributions::new();
    let mut source = Trace::new();
    let regular = transactions::sum_with_contributions(
        &tx,
        &filter,
        !input.without_transfers,
        Some(&mut ledger),
        false,
    )?;
    let bank = sums_with_trace(
        &tx,
        &filter,
        !input.without_transfers,
        Some(&mut source),
        false,
        None,
    )?
    .sums;
    let rows = rows(&tx, &filter, ledger, source, input.without_transfers)?;
    let delta = rows.iter().fold((0i128, 0i128), |(income, expense), r| {
        (
            income + i128::from(r.bank_income) - i128::from(r.regular_income),
            expense + i128::from(r.bank_expense) - i128::from(r.regular_expense),
        )
    });
    if delta
        != (
            i128::from(bank.income) - i128::from(regular.income),
            i128::from(bank.expense) - i128::from(regular.expense),
        )
    {
        return invalid("Не удалось объяснить разницу до копейки. Проверьте операции за период.");
    }
    tx.commit()?;
    Ok(Comparison {
        regular,
        bank,
        rows,
    })
}
