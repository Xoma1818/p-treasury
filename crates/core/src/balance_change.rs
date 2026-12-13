//! Связь между сальдо отчёта и изменением денег на выбранных счетах.
//! Сначала суммируем вклад в отчёт, затем независимо — проводки по датам.
//! Корректность проверяем по историческим остаткам в валюте каждого счёта.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{params, Connection};
use serde::Serialize;

use crate::error::invalid;
use crate::{accounts, bank_analytics, currencies, forecast, time, transactions, wealth, Result};

mod reasons;
use reasons::Reason;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum View {
    Bank,
    BankWithoutTransfers,
    Turnover,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub income: i64,
    pub expense: i64,
    pub net: i64,
    pub to_report: i64,
    pub reasons: Vec<Difference>,
    pub missing_rates: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Difference {
    pub reason: &'static str,
    pub amount: i64,
    pub payment_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Explanation {
    pub from: String,
    pub to: String,
    pub base_currency: String,
    pub currency_symbol: String,
    pub minor_units: u32,
    pub opening: i64,
    pub closing: i64,
    pub change: i64,
    pub income: i64,
    pub expense: i64,
    pub net: i64,
    pub income_ids: Vec<String>,
    pub expense_ids: Vec<String>,
    pub groups: Vec<Group>,
    pub accounts: Vec<AccountChange>,
    /// При пропущенных курсах базовые суммы неполны. В валюте счёта доступны все суммы.
    pub missing_rates: Vec<String>,
    /// Указание на разные даты в выписке. Остатки уже учитывают обе стороны по дате Kazna.
    pub bank_date_ids: Vec<String>,
    /// Дополнительный переход от выбранного способа подсчёта к отчёту Kazna.
    pub comparison: Option<Comparison>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountChange {
    pub account_id: String,
    pub name: String,
    pub currency_code: String,
    pub currency_symbol: String,
    pub minor_units: u32,
    pub opening: i64,
    pub closing: i64,
    pub change: i64,
    pub net: i64,
    /// Для брокера учитываем денежные проводки без переоценки портфеля.
    pub investment: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub key: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    /// Со знаком в основной валюте.
    pub amount: i64,
    pub payment_ids: Vec<String>,
    /// Со знаком в валюте соответствующего счёта. У курсовой разницы нет проводки.
    pub parts: Vec<AccountPart>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPart {
    pub account_id: String,
    pub amount: i64,
}

fn exact(value: i128) -> Result<i64> {
    if !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&value) {
        return invalid(
            "Сумма слишком велика для точной сверки. Сократите период или выберите меньше счетов.",
        );
    }
    Ok(value as i64)
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Amount {
    native: i128,
    base: i128,
}

impl std::ops::AddAssign for Amount {
    fn add_assign(&mut self, rhs: Amount) {
        self.native += rhs.native;
        self.base += rhs.base;
    }
}

impl std::ops::Sub for Amount {
    type Output = Self;

    fn sub(self, rhs: Amount) -> Self {
        Self {
            native: self.native - rhs.native,
            base: self.base - rhs.base,
        }
    }
}

struct Account {
    result: AccountChange,
    initial: i64,
    opened: String,
    net: i128,
    movements: Amount,
    base_change: i128,
}

#[derive(Default)]
struct Adjustment {
    base: i128,
    ids: BTreeSet<String>,
    parts: BTreeMap<usize, i128>,
}

impl Adjustment {
    fn finish(self, reason: Reason, accounts: &[Account]) -> Result<Group> {
        let (key, title, hint) = reason.describe();
        let parts = self
            .parts
            .into_iter()
            .map(|(index, amount)| {
                Ok(AccountPart {
                    account_id: accounts[index].result.account_id.clone(),
                    amount: exact(amount)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Group {
            key,
            title,
            hint,
            amount: exact(self.base)?,
            payment_ids: self.ids.into_iter().collect(),
            parts,
        })
    }
}

/// Место расхождения по дате. Из отчёта могли попасть несколько долей
/// одной покупки, а сама покупка или зачисление возврата — в другой период.
struct Dated {
    account: usize,
    reason: Reason,
    counted: Amount,
}

struct Bridge<'a> {
    conn: &'a Connection,
    base: currencies::Currency,
    rates: currencies::PeriodRates,
    report_rows: Option<transactions::Contributions>,
    accounts: Vec<Account>,
    indexes: HashMap<String, usize>,
    opening: i128,
    closing: i128,
    income: i128,
    expense: i128,
    income_ids: BTreeSet<String>,
    expense_ids: BTreeSet<String>,
    dated: HashMap<String, Dated>,
    groups: BTreeMap<Reason, Adjustment>,
    missing: BTreeSet<String>,
}

impl<'a> Bridge<'a> {
    fn new(conn: &'a Connection) -> Result<Self> {
        let base = currencies::get(conn, &currencies::base_currency(conn)?)?;
        Ok(Self {
            conn,
            rates: currencies::PeriodRates::new(&base.code),
            base,
            report_rows: None,
            accounts: Vec::new(),
            indexes: HashMap::new(),
            opening: 0,
            closing: 0,
            income: 0,
            expense: 0,
            income_ids: BTreeSet::new(),
            expense_ids: BTreeSet::new(),
            dated: HashMap::new(),
            groups: BTreeMap::new(),
            missing: BTreeSet::new(),
        })
    }

    fn amount(&mut self, index: usize, value: i64, date: &str) -> Result<Amount> {
        let code = &self.accounts[index].result.currency_code;
        let base = if value == 0 || code == &self.base.code {
            value
        } else if let Some(v) = self.rates.convert(self.conn, value, code, date)? {
            v
        } else {
            self.missing.insert(code.clone());
            0
        };
        Ok(Amount {
            native: i128::from(value),
            base: i128::from(base),
        })
    }

    fn adjust(&mut self, reason: Reason, index: usize, amount: Amount, id: Option<&str>) {
        let group = self.groups.entry(reason).or_default();
        *group.parts.entry(index).or_default() += amount.native;
        group.base += amount.base;
        if let Some(id) = id {
            group.ids.insert(id.to_owned());
        }
    }

    fn select(&mut self, ids: Option<&[String]>) -> Result<()> {
        let chosen = ids.map(|ids| ids.iter().map(String::as_str).collect::<HashSet<_>>());
        let excluded = if chosen.is_none() {
            forecast::excluded_accounts(self.conn)?
        } else {
            HashSet::new()
        };
        // Не читаем сегодняшнюю оценку портфеля при расчёте прошлых дат.
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.name, a.type, a.currency_code, c.symbol, c.minor_units,
                    a.opening_balance, a.opening_date, a.include_in_total, a.archived_at IS NOT NULL
             FROM accounts a JOIN currencies c ON c.code=a.currency_code
             WHERE a.type <> 'debt'
             ORDER BY a.archived_at IS NOT NULL, a.sort_order, a.name, a.id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let kind: String = row.get(2)?;
            let selected = match &chosen {
                Some(ids) => ids.contains(id.as_str()),
                None => {
                    row.get::<_, bool>(8)?
                        && !row.get::<_, bool>(9)?
                        && wealth::LIQUID_TYPES.contains(&kind.as_str())
                        && !excluded.contains(&id)
                }
            };
            if !selected {
                continue;
            }

            let index = self.accounts.len();
            self.indexes.insert(id.clone(), index);
            self.accounts.push(Account {
                result: AccountChange {
                    account_id: id,
                    name: row.get(1)?,
                    investment: kind == "investment",
                    currency_code: row.get(3)?,
                    currency_symbol: row.get(4)?,
                    minor_units: row.get(5)?,
                    opening: 0,
                    closing: 0,
                    change: 0,
                    net: 0,
                },
                initial: row.get(6)?,
                opened: row.get(7)?,
                movements: Amount::default(),
                net: 0,
                base_change: 0,
            });
        }
        if chosen.is_some_and(|ids| ids.len() != self.accounts.len()) {
            return invalid("Состав счетов изменился. Выберите счета заново.");
        }
        Ok(())
    }

    fn selection(&self) -> String {
        serde_json::json!(self.indexes.keys().collect::<Vec<_>>()).to_string()
    }

    /// Границы «Всё время» зависят от выборки, включая входящие переводы.
    fn period(&self, from: &str, to: &str) -> Result<(String, String)> {
        for date in [from, to].into_iter().filter(|d| !d.is_empty()) {
            if time::parse_date(date)?.to_string() != date {
                return invalid("Проверьте дату периода.");
            }
        }
        if !from.is_empty() && !to.is_empty() {
            if to < from {
                return invalid("Конец периода раньше начала.");
            }
            return Ok((from.into(), to.into()));
        }
        let (first, last): (Option<String>, Option<String>) = self.conn.query_row(
            "WITH selected AS (SELECT value AS id FROM json_each(?1)),
              dates AS (
                SELECT opening_date AS d FROM accounts WHERE id IN selected
                UNION ALL SELECT date FROM transactions WHERE status='cleared'
                    AND (account_id IN selected OR to_account_id IN selected)
                UNION ALL SELECT bank_date FROM bank_legs WHERE account_id IN selected
                UNION ALL SELECT date FROM txn_by_month WHERE status='cleared' AND account_id IN selected
              ) SELECT min(d), max(d) FROM dates",
            [self.selection()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let end = if to.is_empty() {
            time::today_local()
                .max(last.unwrap_or_default())
                .max(from.into())
        } else {
            to.into()
        };
        let start = if from.is_empty() {
            first
                .filter(|date| date <= &end)
                .unwrap_or_else(|| end.clone())
        } else {
            from.into()
        };
        Ok((start, end))
    }

    fn balances(&mut self, before: &str, to: &str) -> Result<()> {
        for index in 0..self.accounts.len() {
            let account = &mut self.accounts[index];
            let id = &account.result.account_id;
            let opening = accounts::historical_balance(self.conn, id, before)?;
            let closing = accounts::historical_balance(self.conn, id, to)?;
            account.result.opening = exact(opening.into())?;
            account.result.closing = exact(closing.into())?;
            account.result.change = exact(i128::from(closing) - i128::from(opening))?;
            let initial = account.initial;
            let date = account.opened.clone();
            let start = self.amount(index, opening, before)?;
            let end = self.amount(index, closing, to)?;
            self.opening += start.base;
            self.closing += end.base;
            self.accounts[index].base_change = end.base - start.base;
            if initial != 0 && before < date.as_str() && date.as_str() <= to {
                let v = self.amount(index, initial, &date)?;
                self.accounts[index].movements += v;
                self.adjust(Reason::Opening, index, v, None);
            }
        }
        Ok(())
    }

    /// Повторяем отбор period_summary, включая курсы на дату каждой доли.
    fn report(&mut self, from: &str, to: &str) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT id, account_id, date, amount, type='income',
                    spread_months IS NOT NULL, txn_date<>date
             FROM txn_by_month
             WHERE status='cleared' AND type IN ('income','expense') AND date BETWEEN ?1 AND ?2",
        )?;
        let mut rows = stmt.query(params![from, to])?;
        while let Some(row) = rows.next()? {
            let Some(&index) = self.indexes.get(&row.get::<_, String>(1)?) else {
                continue;
            };
            let id: String = row.get(0)?;
            let date: String = row.get(2)?;
            let income: bool = row.get(4)?;
            let value: i64 = row.get(3)?;
            let v = self.amount(index, if income { value } else { -value }, &date)?;
            if let Some(trace) = &mut self.report_rows {
                let part = trace.entry(id.clone()).or_default();
                if income {
                    part.income = exact(i128::from(part.income) + v.base)?;
                } else {
                    part.expense = exact(i128::from(part.expense) - v.base)?;
                }
            }
            self.accounts[index].net += v.native;
            if row.get::<_, bool>(5)? || row.get::<_, bool>(6)? {
                let entry = self.dated.entry(id.clone()).or_insert(Dated {
                    account: index,
                    reason: if row.get::<_, bool>(5)? {
                        Reason::Spread
                    } else {
                        Reason::Refund
                    },
                    counted: Amount::default(),
                });
                entry.counted += v;
            }
            if income {
                self.income += v.base;
                self.income_ids.insert(id);
            } else {
                self.expense -= v.base;
                self.expense_ids.insert(id);
            }
        }
        Ok(())
    }

    fn ledger(&mut self, from: &str, to: &str) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.account_id, t.date, t.type, t.amount, t.to_account_id, t.to_amount,
                    t.id IN (SELECT id FROM analytics_excluded_transactions),
                    t.unpaired_own_transfer, t.refund AND COALESCE(t.count_date, t.date)<>t.date,
                    t.spread_months IS NOT NULL,
                    t.debt_id IS NOT NULL, src.type, dst.type,
                    EXISTS(SELECT 1 FROM tbank_roundings r WHERE r.transfer_id=t.id)
             FROM transactions t JOIN accounts src ON src.id=t.account_id
             LEFT JOIN accounts dst ON dst.id=t.to_account_id
             WHERE t.status='cleared' AND t.date BETWEEN ?1 AND ?2",
        )?;
        let mut rows = stmt.query(params![from, to])?;
        while let Some(row) = rows.next()? {
            let source = self.indexes.get(&row.get::<_, String>(1)?).copied();
            let dest = row
                .get::<_, Option<String>>(5)?
                .and_then(|id| self.indexes.get(&id).copied());
            if source.is_none() && dest.is_none() {
                continue;
            }
            let id: String = row.get(0)?;
            let date: String = row.get(2)?;
            let kind: String = row.get(3)?;
            let reason = match kind.as_str() {
                "transfer" => Some(Reason::transfer(
                    &row.get::<_, String>(12)?,
                    &row.get::<_, String>(13)?,
                    row.get(11)?,
                    row.get(14)?,
                    source.is_some(),
                    dest.is_some(),
                )),
                "adjustment" => Some(Reason::Adjustment),
                _ if row.get::<_, bool>(8)? => Some(Reason::Own),
                _ if row.get::<_, bool>(7)? => Some(Reason::Excluded),
                _ if row.get::<_, bool>(10)? => Some(Reason::Spread),
                _ if row.get::<_, bool>(9)? => Some(Reason::Refund),
                _ => None,
            };
            if let Some(index) = source {
                let raw: i64 = row.get(4)?;
                let signed = match kind.as_str() {
                    "expense" | "transfer" => -raw,
                    _ => raw,
                };
                let v = self.amount(index, signed, &date)?;
                self.accounts[index].movements += v;
                if let Some(reason) = reason {
                    let mut diff = v;
                    if matches!(reason, Reason::Spread | Reason::Refund) {
                        let counted = self.dated.remove(&id).map(|d| d.counted);
                        diff = v - counted.unwrap_or_default();
                        if diff == Amount::default() {
                            continue;
                        }
                    }
                    self.adjust(reason, index, diff, Some(&id));
                }
            }
            if let (Some(index), Some(reason)) = (dest, reason) {
                let v = self.amount(index, row.get(6)?, &date)?;
                self.accounts[index].movements += v;
                self.adjust(reason, index, v, Some(&id));
            }
        }
        // Списание или зачисление за границей периода. Его доля попала в отчёт.
        for (id, d) in std::mem::take(&mut self.dated) {
            self.adjust(
                d.reason,
                d.account,
                Amount::default() - d.counted,
                Some(&id),
            );
        }
        Ok(())
    }

    fn bank_dates(&self, from: &str, to: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT t.id FROM bank_legs b JOIN transactions t ON t.id=b.transaction_id
             WHERE t.status='cleared' AND t.type='transfer' AND b.bank_date<>t.date
               AND (b.bank_date BETWEEN ?1 AND ?2 OR t.date BETWEEN ?1 AND ?2)
               AND b.account_id IN (SELECT value FROM json_each(?3))
             ORDER BY t.id",
        )?;
        let rows = stmt.query_map(params![from, to, self.selection()], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn comparison(&mut self, from: &str, to: &str, view: View) -> Result<Comparison> {
        let filter = transactions::Filter {
            date_from: Some(from.to_owned()),
            date_to: Some(to.to_owned()),
            counted: true,
            ..Default::default()
        };
        let mut reasons = Vec::new();
        let sums = if matches!(view, View::Turnover) {
            let mut out = transactions::Sums {
                base_currency: self.base.code.clone(),
                income: exact(self.income)?,
                expense: exact(self.expense)?,
                ..Default::default()
            };
            let mut trace = transactions::Contributions::new();
            transactions::add_transfer_sums(
                self.conn,
                &filter,
                Some(self.selection()),
                &mut out,
                Some(&mut trace),
            )?;
            if !trace.is_empty() {
                let mut payment_ids: Vec<_> = trace.into_keys().collect();
                payment_ids.sort_unstable();
                reasons.push(Difference {
                    reason: "Убираем оборот между своими счетами",
                    amount: exact(self.income - self.expense - i128::from(out.total))?,
                    payment_ids,
                });
            }
            out
        } else {
            let (out, rows) = bank_analytics::for_balance(
                self.conn,
                &filter,
                matches!(view, View::Bank),
                self.selection(),
                self.report_rows.take().unwrap_or_default(),
            )?;
            let mut grouped = BTreeMap::<_, (i128, BTreeSet<String>)>::new();
            for row in rows {
                let (amount, ids) = grouped.entry(row.reason).or_default();
                *amount += i128::from(row.regular_income)
                    - i128::from(row.regular_expense)
                    - i128::from(row.bank_income)
                    + i128::from(row.bank_expense);
                ids.extend(row.ids);
            }
            for (reason, (amount, ids)) in grouped {
                reasons.push(Difference {
                    reason,
                    amount: exact(amount)?,
                    payment_ids: ids.into_iter().collect(),
                });
            }
            out
        };
        let delta = self.income - self.expense - i128::from(sums.total);
        if self.missing.is_empty()
            && sums.missing_rates.is_empty()
            && reasons.iter().map(|r| i128::from(r.amount)).sum::<i128>() != delta
        {
            return invalid("Не удалось объяснить разницу с отчётом Kazna.");
        }
        Ok(Comparison {
            income: exact(sums.income.into())?,
            expense: exact(sums.expense.into())?,
            net: exact(sums.total.into())?,
            to_report: exact(delta)?,
            reasons,
            missing_rates: sums.missing_rates,
        })
    }

    fn finish(
        mut self,
        from: &str,
        to: &str,
        comparison: Option<Comparison>,
    ) -> Result<Explanation> {
        let mut fx = 0;
        for (i, account) in self.accounts.iter_mut().enumerate() {
            account.result.net = exact(account.net)?;
            let corrections: i128 = self.groups.values().filter_map(|g| g.parts.get(&i)).sum();
            if i128::from(account.result.change) != account.movements.native
                || account.net + corrections != account.movements.native
            {
                return invalid("Не удалось объяснить изменение остатка в валюте счёта.");
            }
            // Переоценка относится только к валютным счетам: сравниваем остатки
            // на границах периода с движениями по курсам на день каждой проводки.
            if account.result.currency_code != self.base.code
                && !self.missing.contains(&account.result.currency_code)
            {
                fx += account.base_change - account.movements.base;
            }
        }
        if fx != 0 {
            self.groups.entry(Reason::Fx).or_default().base = fx;
        }
        let net = self.income - self.expense;
        let change = self.closing - self.opening;
        if self.missing.is_empty()
            && net + self.groups.values().map(|g| g.base).sum::<i128>() != change
        {
            return invalid("Не удалось объяснить изменение остатка в основной валюте.");
        }
        let bank_date_ids = self.bank_dates(from, to)?;
        let groups = self
            .groups
            .into_iter()
            .map(|(reason, g)| g.finish(reason, &self.accounts))
            .collect::<Result<_>>()?;
        Ok(Explanation {
            from: from.to_owned(),
            to: to.to_owned(),
            base_currency: self.base.code,
            currency_symbol: self.base.symbol,
            minor_units: self.base.minor_units,
            opening: exact(self.opening)?,
            closing: exact(self.closing)?,
            change: exact(change)?,
            income: exact(self.income)?,
            expense: exact(self.expense)?,
            net: exact(net)?,
            income_ids: self.income_ids.into_iter().collect(),
            expense_ids: self.expense_ids.into_iter().collect(),
            groups,
            accounts: self.accounts.into_iter().map(|a| a.result).collect(),
            missing_rates: self.missing.into_iter().collect(),
            bank_date_ids,
            comparison,
        })
    }
}

/// Обе суммы на одном снимке данных. Без явного списка берём действующий
/// состав счетов свободных денег. Явный выбор не переписывает настройки.
pub fn explain(
    conn: &Connection,
    from: &str,
    to: &str,
    account_ids: Option<&[String]>,
) -> Result<Explanation> {
    explain_view(conn, from, to, account_ids, None)
}

pub fn explain_view(
    conn: &Connection,
    from: &str,
    to: &str,
    account_ids: Option<&[String]>,
    view: Option<View>,
) -> Result<Explanation> {
    if account_ids.is_some_and(|ids| ids.is_empty()) {
        return invalid("Выберите хотя бы один счёт.");
    }
    let _snapshot = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let mut bridge = Bridge::new(conn)?;
    if matches!(view, Some(View::Bank | View::BankWithoutTransfers)) {
        bridge.report_rows = Some(Default::default());
    }
    bridge.select(account_ids)?;
    let (from, to) = bridge.period(from, to)?;
    let before = time::parse_date(&from)?
        .pred_opt()
        .ok_or_else(|| crate::Error::Validation("Проверьте начало периода.".into()))?;
    if !bridge.accounts.is_empty() {
        bridge.balances(&before.to_string(), &to)?;
        bridge.report(&from, &to)?;
        bridge.ledger(&from, &to)?;
    }
    let comparison = view
        .map(|view| bridge.comparison(&from, &to, view))
        .transpose()?;
    bridge.finish(&from, &to, comparison)
}
