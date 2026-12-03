//! Счёт выписки задают имя и валюта. Номер карты не идентифицирует счёт.

use super::{Account, Bank, Op};
use crate::accounts::{self, AccountInput};
use crate::{currencies, money, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedAccount {
    pub id: String,
    pub name: String,
    pub currency_code: String,
    pub opening_date: String,
    pub is_broker: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementAccount {
    pub id: String,
    pub name: String,
    pub currency_code: String,
}

impl From<&Account> for StatementAccount {
    fn from(a: &Account) -> Self {
        Self {
            id: a.id.clone(),
            name: a.name.clone(),
            currency_code: a.currency.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountIssue {
    pub source_name: String,
    pub currency_code: String,
    pub reason: &'static str,
    pub message: String,
    pub accounts: Vec<StatementAccount>,
}

pub(super) struct Archive<'a> {
    pub accounts: &'a [Account],
    pub restore: bool,
}

#[derive(Default)]
pub(super) struct Discovery {
    pub targets: BTreeMap<String, String>,
    pub errors: BTreeMap<String, AccountIssue>,
    pub planned: Vec<PlannedAccount>,
    pub restore: Vec<StatementAccount>,
    pub blocked_brokers: BTreeMap<String, AccountIssue>,
    pub needs_fallback: bool,
}

impl Discovery {
    fn propose_restore(&mut self, account: &Account, accounts: &mut Vec<Account>) {
        if !accounts.iter().any(|a| a.id == account.id) {
            accounts.push(account.clone());
            self.restore.push(account.into());
        }
    }

    fn archived_source(
        &mut self,
        key: String,
        source_name: &str,
        account: &Account,
        active: &mut Vec<Account>,
        restore: bool,
    ) {
        if restore {
            self.propose_restore(account, active);
            self.targets.insert(key, account.id.clone());
        } else {
            self.errors.insert(
                key,
                AccountIssue {
                    source_name: source_name.to_owned(),
                    currency_code: account.currency.clone(),
                    reason: "archived",
                    message: format!("счёт «{}» для строк «{source_name}» в архиве", account.name),
                    accounts: vec![account.into()],
                },
            );
        }
    }
}

pub(super) fn source_key(bank: Bank, op: &Op) -> Option<String> {
    if bank != Bank::Tbank {
        return None;
    }
    Some(format!(
        "{}:account:{}:{}",
        bank.key(),
        op.currency.as_deref()?,
        op.account.as_ref()?.trim().to_lowercase()
    ))
}

/// Идентификатор не меняется между предпросмотром и подтверждением.
/// Пространство имён отличается от UUID обычных счетов.
fn planned_id(key: &str) -> String {
    format!("statement-{:x}", Sha256::digest(key.as_bytes()))
}

fn broker_name(name: &str, currency: &str) -> bool {
    let normal = name.trim().to_lowercase().replace('ё', "е");
    normal == "инвесткопилка"
        || normal == "брокерский счет"
        || normal == format!("брокерский счет ({})", currency.to_lowercase())
}

fn default_broker_name(currency: &str) -> String {
    if currency == "RUB" {
        "Брокерский счёт".into()
    } else {
        format!("Брокерский счёт ({currency})")
    }
}

fn broker_id(currency: &str) -> String {
    planned_id(&format!(
        "tbank:account:{currency}:{}",
        default_broker_name(currency).to_lowercase()
    ))
}

fn unavailable_broker(conn: &Connection, id: &str, currency: &str) -> Result<bool> {
    let mut query = conn.prepare_cached(
        "SELECT name, id=?1 OR (type='investment' AND coalesce(invest_kind,'broker')='broker')
         FROM accounts WHERE id=?1 OR (currency_code=?2 AND archived_at IS NOT NULL)",
    )?;
    for row in query.query_map(params![id, currency], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
    })? {
        let (name, broker) = row?;
        if broker || broker_name(&name, currency) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// До появления именованных привязок одна и та же выписка могла быть записана
/// на запасной счёт с произвольным именем. Точное совпадение со старым
/// банковским ключом требует выбора, иначе повторное чтение удвоит остатки.
fn historical_accounts(
    conn: &Connection,
    ops: &[&Op],
    minor: u32,
    currency: &str,
    already_bound: &HashSet<&String>,
) -> Result<Option<HashSet<String>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT k.account_id, EXISTS(SELECT 1 FROM bank_legs bl WHERE bl.transaction_id=t.id AND bl.account_id=k.account_id) FROM import_keys k
         JOIN transactions t ON t.id=k.transaction_id
         JOIN import_batches b ON b.id=t.import_id JOIN accounts a ON a.id=k.account_id
         WHERE b.bank='Т-Банк' AND a.currency_code=?1 AND k.kind=?2 AND k.bank_date=?3
           AND k.bank_amount=?4 AND k.bank_payee=?5
         UNION SELECT l.account_id, EXISTS(SELECT 1 FROM bank_legs bl WHERE bl.transaction_id=l.transaction_id AND bl.account_id=l.account_id) FROM import_links l
         JOIN import_batches b ON b.id=l.import_id JOIN accounts a ON a.id=l.account_id
         WHERE b.bank='Т-Банк' AND a.currency_code=?1 AND l.kind=?2 AND l.bank_date=?3
           AND l.bank_amount=?4 AND l.bank_payee IN (?5,?6)
         UNION SELECT d.account_id, d.source_stamp IS NOT NULL FROM import_deleted d JOIN accounts a ON a.id=d.account_id
         WHERE a.currency_code=?1 AND d.kind=?2 AND d.bank_date=?3
           AND d.bank_amount=?4 AND d.bank_payee IN (?5,?6)",
    )?;
    let mut common: Option<HashSet<String>> = None;
    for op in ops {
        let Ok(amount) = money::parse_amount(&op.amount, minor) else {
            continue;
        };
        let kind = if op.income { "income" } else { "expense" };
        let linked = format!("{}{}", crate::import_log::RAW_LINK_PREFIX, op.payee);
        let matches = stmt
            .query_map(
                params![currency, kind, op.date, amount, op.payee, linked],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Соседний именованный счёт может иметь такую же покупку в тот же день.
        // Его источник уже подтверждён в новом формате, это не старый запасной счёт.
        let ids: HashSet<_> = matches
            .into_iter()
            .filter(|(id, confirmed)| !*confirmed || !already_bound.contains(id))
            .map(|(id, _)| id)
            .collect();
        if !ids.is_empty() {
            if let Some(common) = &mut common {
                common.retain(|id| ids.contains(id));
            } else {
                common = Some(ids);
            }
        }
    }
    Ok(common)
}

pub(super) fn discover(
    conn: &Connection,
    bank: Bank,
    ops: &[Op],
    accounts: &mut Vec<Account>,
    saved: &BTreeMap<String, String>,
    chosen: Option<&str>,
    archive: &Archive<'_>,
) -> Result<Discovery> {
    let mut out = Discovery::default();
    let mut groups: BTreeMap<String, Vec<&Op>> = BTreeMap::new();
    for op in ops {
        if let Some(key) = source_key(bank, op) {
            groups.entry(key).or_default().push(op);
        } else {
            out.needs_fallback = true;
        }
    }
    let has_history = !groups.is_empty()
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM import_batches WHERE bank='Т-Банк' AND undone_at IS NULL)
                 OR EXISTS(SELECT 1 FROM import_deleted)",
            [],
            |r| r.get::<_, bool>(0),
        )?;
    let already_bound = saved
        .iter()
        .filter(|(k, _)| k.starts_with("tbank:account:"))
        .map(|(_, v)| v)
        .collect();
    for (key, rows) in groups {
        let name = rows[0].account.as_deref().expect("named account");
        let currency = rows[0].currency.as_deref().expect("named account currency");
        let lower = name.trim().to_lowercase();
        let issue = |reason, message, accounts| AccountIssue {
            source_name: name.to_string(),
            currency_code: currency.to_string(),
            reason,
            message,
            accounts,
        };
        let is_broker = broker_name(name, currency);
        let id = if is_broker {
            broker_id(currency)
        } else {
            planned_id(&key)
        };
        // Автосозданный брокер мог служить только второй стороной перевода
        // с другой карты. Его общий ID не подтверждает источник этой выписки.
        let bound = saved.get(&key).or_else(|| (!is_broker).then_some(&id));
        if let Some(account) = accounts
            .iter()
            .find(|a| Some(&a.id) == bound && a.currency == currency)
        {
            out.targets.insert(key, account.id.clone());
            continue;
        }
        if let Some(a) = archive
            .accounts
            .iter()
            .find(|a| Some(&a.id) == bound && a.currency == currency)
        {
            out.archived_source(key, name, a, accounts, archive.restore);
            continue;
        }
        let unavailable: Option<String> = conn
            .query_row("SELECT name FROM accounts WHERE id=?1", [bound], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(unavailable) = unavailable {
            out.errors.insert(key, issue("currencyMismatch", format!("связанный счёт «{unavailable}» недоступен в {currency}. Проверьте тип и валюту счёта"), vec![]));
            continue;
        }
        let named: Vec<_> = accounts
            .iter()
            .filter(|a| a.currency == currency && (a.lower == lower || (is_broker && a.broker)))
            .collect();
        let Some(unit) = currencies::get(conn, currency)
            .map(Some)
            .or_else(|e| match e {
                crate::Error::NotFound(_) => Ok(None),
                e => Err(e),
            })?
        else {
            out.errors.insert(
                key,
                issue(
                    "unknownCurrency",
                    format!("валюта счёта «{name}» ({currency}) отсутствует в справочнике"),
                    vec![],
                ),
            );
            continue;
        };
        let history = if has_history {
            historical_accounts(conn, &rows, unit.minor_units, currency, &already_bound)?
        } else {
            None
        };
        if named.len() == 1
            && history
                .as_ref()
                .is_none_or(|ids| ids.contains(&named[0].id))
        {
            out.targets.insert(key, named[0].id.clone());
            continue;
        }
        if history.as_ref().is_some_and(|ids| ids.is_empty()) {
            out.errors.insert(key, issue("conflictingHistory", format!("строки «{name}» раньше загружались на разные счета. Сверьте предыдущие импорты перед повторной загрузкой"), vec![]));
            continue;
        }
        let archived_namesake = |a: &Account| {
            a.currency == currency
                && (a.lower == lower || (is_broker && a.id == id))
                && (!is_broker || a.broker)
        };
        let candidates = history.unwrap_or_else(|| {
            if named.is_empty() {
                archive
                    .accounts
                    .iter()
                    .filter(|a| archived_namesake(a))
                    .map(|a| a.id.clone())
                    .collect()
            } else {
                named.into_iter().map(|a| a.id.clone()).collect()
            }
        });
        if !candidates.is_empty() {
            let active: Vec<_> = accounts
                .iter()
                .filter(|a| candidates.contains(&a.id))
                .collect();
            if active.is_empty() {
                let closed: Vec<_> = archive
                    .accounts
                    .iter()
                    .filter(|a| candidates.contains(&a.id) && a.currency == currency)
                    .collect();
                // Для архивного счёта с другим именем совпадения старой покупки
                // недостаточно: владелец проверяет его в архиве отдельно.
                if let Some(a) = closed
                    .first()
                    .filter(|a| closed.len() == 1 && archived_namesake(a))
                {
                    out.archived_source(key, name, a, accounts, archive.restore);
                } else {
                    out.errors.insert(
                        key,
                        issue(
                            "conflictingHistory",
                            format!("проверьте в архиве счета для строк «{name}»"),
                            closed.into_iter().map(Into::into).collect(),
                        ),
                    );
                }
                continue;
            }
            out.needs_fallback = true;
            if let Some(chosen) = chosen.filter(|id| active.iter().any(|a| a.id == *id)) {
                out.targets.insert(key, chosen.to_string());
            } else {
                let names = active
                    .iter()
                    .map(|a| format!("«{}»", a.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let error = format!("для «{name}» уже есть подходящие счета или загруженные строки. Выберите счёт в {currency}: {names}");
                out.errors.insert(
                    key,
                    issue(
                        "ambiguous",
                        error,
                        active.into_iter().map(Into::into).collect(),
                    ),
                );
            }
            continue;
        }
        let Some(first) = rows
            .iter()
            .map(|op| &op.date)
            .filter(|d| !d.is_empty())
            .min()
        else {
            continue;
        };
        let name = if is_broker {
            default_broker_name(currency)
        } else {
            name.to_owned()
        };
        if is_broker
            && (unavailable_broker(conn, &id, currency)?
                || accounts
                    .iter()
                    .any(|a| a.currency == currency && broker_name(&a.name, currency)))
        {
            out.errors.insert(key, issue("brokerConflict", format!("проверьте тип и архив существующего брокерского счёта в {currency} перед загрузкой «{name}»"), vec![]));
            continue;
        }
        accounts.push(Account {
            id: id.clone(),
            name: name.clone(),
            lower: name.to_lowercase(),
            currency: currency.into(),
            minor: unit.minor_units,
            investment: is_broker,
            broker: is_broker,
        });
        out.targets.insert(key, id.clone());
        out.planned.push(PlannedAccount {
            id,
            name,
            currency_code: currency.into(),
            opening_date: first.clone(),
            is_broker,
        });
    }
    Ok(out)
}

/// В предпросмотр добавляем счёт только как возможное назначение: после
/// сопоставления сохранятся лишь счета, реально используемые новыми операциями.
pub(super) fn plan_brokers(
    conn: &Connection,
    dates: BTreeMap<String, &str>,
    accounts: &mut Vec<Account>,
    out: &mut Discovery,
    archive: &Archive<'_>,
) -> Result<()> {
    for (currency, first) in dates {
        if accounts
            .iter()
            .any(|a| a.currency == currency && (a.broker || broker_name(&a.name, &currency)))
        {
            continue;
        }
        let name = default_broker_name(&currency);
        let id = broker_id(&currency);
        if let Some(a) = archive
            .accounts
            .iter()
            .find(|a| a.id == id && a.currency == currency && a.broker)
        {
            if archive.restore {
                out.propose_restore(a, accounts);
            } else {
                out.blocked_brokers.insert(
                    currency.clone(),
                    AccountIssue {
                        source_name: a.name.clone(),
                        currency_code: currency,
                        reason: "archived",
                        message: format!("брокерский счёт «{}» для перевода в архиве", a.name),
                        accounts: vec![a.into()],
                    },
                );
            }
            continue;
        }
        if unavailable_broker(conn, &id, &currency)? {
            continue;
        }
        let Some(unit) = currencies::list(conn)?
            .into_iter()
            .find(|unit| unit.code == currency)
        else {
            continue;
        };
        accounts.push(Account {
            id: id.clone(),
            lower: name.to_lowercase(),
            name: name.clone(),
            currency: currency.clone(),
            minor: unit.minor_units,
            broker: true,
            investment: true,
        });
        out.planned.push(PlannedAccount {
            id,
            name,
            currency_code: currency,
            opening_date: first.into(),
            is_broker: true,
        });
    }
    Ok(())
}

pub(crate) fn create_accounts(conn: &Connection, planned: &[PlannedAccount]) -> Result<()> {
    for account in planned {
        accounts::create_with_id(
            conn,
            &account.id,
            &AccountInput {
                name: account.name.clone(),
                kind: if account.is_broker {
                    "investment"
                } else {
                    "debit"
                }
                .into(),
                currency_code: account.currency_code.clone(),
                opening_date: account.opening_date.clone(),
                opening_balance: 0,
                credit_limit: None,
                include_in_total: true,
                invest_kind: account.is_broker.then(|| "broker".into()),
            },
        )?;
    }
    Ok(())
}
