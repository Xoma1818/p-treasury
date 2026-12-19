//! Счета: наличные, карты, кредитки, вклады, брокерские счета. Баланс не
//! хранится, а считается из начального остатка и операций.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::invalid;
use crate::{currencies, ids, time, Error, Result};

/// Типы счетов, которые пользователь заводит сам (`debt` создаёт модуль долгов).
pub const USER_TYPES: &[&str] = &["cash", "debit", "credit", "savings", "investment"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub currency_code: String,
    pub currency_symbol: String,
    pub minor_units: u32,
    pub opening_balance: i64,
    pub opening_date: String,
    pub credit_limit: Option<i64>,
    pub include_in_total: bool,
    pub sort_order: i64,
    pub archived: bool,
    /// Текущий баланс в валюте счёта.
    pub balance: i64,
    /// Для кредитной карты: лимит + баланс.
    pub available: Option<i64>,
    /// Для брокерского счёта: `broker`, `iis` или `pds`.
    pub invest_kind: Option<String>,
    /// Для брокерского счёта: стоимость сейчас (последняя оценка плюс переводы после неё).
    pub value: Option<i64>,
    /// Р19: своя группа счёта (`None` — без группы).
    pub group_id: Option<String>,
    /// Р20: траты и доходы счёта входят в факт бюджета.
    pub in_budget: bool,
    /// Р20: счёт входит в прогноз (не выключен в «Взгляде вперёд»).
    pub in_forecast: bool,
    /// Р21: цвет и значок, те же имена, что у категорий.
    pub color: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInput {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub currency_code: String,
    pub opening_balance: i64,
    pub opening_date: String,
    pub credit_limit: Option<i64>,
    pub include_in_total: bool,
    /// Только для брокерского счёта: `broker` (по умолчанию), `iis` или `pds`.
    #[serde(default)]
    pub invest_kind: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountOptions {
    pub in_budget: bool,
    pub in_forecast: bool,
    pub group_id: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
}

/// Одна форма счёта сохраняется и отменяется целиком. Без options сохраняем
/// настройки существующего счёта, как в вызовах прежних версий.
pub fn save_form(
    conn: &mut Connection,
    account_id: Option<&str>,
    input: &AccountInput,
    options: Option<&AccountOptions>,
) -> Result<String> {
    let tx = conn.transaction()?;
    let id = match account_id {
        Some(id) => {
            update(&tx, id, input)?;
            id.to_owned()
        }
        None => create(&tx, input)?,
    };
    if let Some(options) = options {
        let current = get(&tx, &id)?;
        if current.in_budget != options.in_budget || current.in_forecast != options.in_forecast {
            set_includes(
                &tx,
                &id,
                input.include_in_total,
                options.in_budget,
                options.in_forecast,
            )?;
        }
        if current.group_id != options.group_id {
            set_group(&tx, &id, options.group_id.as_deref())?;
        }
        if current.icon != options.icon || current.color != options.color {
            set_look(&tx, &id, options.icon.as_deref(), options.color.as_deref())?;
        }
    }
    tx.commit()?;
    Ok(id)
}

/// Остаток для сверки: начальная сумма и проведённые операции на дату
/// включительно (`None` — на все даты). Сверка учитывает начальную сумму
/// даже при выборе даты до открытия счёта.
pub fn balance(conn: &Connection, account_id: &str, on: Option<&str>) -> Result<i64> {
    balance_at(conn, account_id, on.unwrap_or("9999-12-31"), true)
}

/// Исторический остаток: начальная сумма появляется в день открытия счёта.
/// Проведённые операции до этой даты учитываются своими датами.
pub(crate) fn historical_balance(conn: &Connection, account_id: &str, on: &str) -> Result<i64> {
    balance_at(conn, account_id, on, false)
}

fn balance_at(
    conn: &Connection,
    account_id: &str,
    on: &str,
    include_opening_early: bool,
) -> Result<i64> {
    conn.query_row(
        "SELECT CASE WHEN ?3 OR a.opening_date <= ?2 THEN a.opening_balance ELSE 0 END
            + COALESCE((SELECT sum(CASE t.type WHEN 'income' THEN t.amount
                                              WHEN 'adjustment' THEN t.amount
                                              ELSE -t.amount END)
                        FROM transactions t
                        WHERE t.account_id = a.id AND t.status = 'cleared' AND t.date <= ?2), 0)
            + COALESCE((SELECT sum(t.to_amount) FROM transactions t
                        WHERE t.to_account_id = a.id AND t.type = 'transfer'
                          AND t.status = 'cleared' AND t.date <= ?2), 0)
         FROM accounts a WHERE a.id = ?1",
        params![account_id, on, include_opening_early],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(Error::NotFound("счёт"))
}

const SELECT: &str =
    "SELECT a.id, a.name, a.type, a.currency_code, c.symbol, c.minor_units, a.opening_balance,
        a.opening_date, a.credit_limit, a.include_in_total, a.sort_order, a.archived_at IS NOT NULL,
        a.invest_kind, a.group_id, a.color, a.icon
 FROM accounts a JOIN currencies c ON c.code = a.currency_code";

fn map(conn: &Connection, r: &rusqlite::Row) -> rusqlite::Result<Account> {
    let id: String = r.get(0)?;
    let kind: String = r.get(2)?;
    let credit_limit: Option<i64> = r.get(8)?;
    let wrap = |e| match e {
        Error::Db(e) => e,
        other => rusqlite::Error::ToSqlConversionFailure(Box::new(other)),
    };
    let bal = balance(conn, &id, None).map_err(wrap)?;
    let id_for_forecast = id.clone();
    let value = if kind == "investment" {
        Some(
            crate::invest::value_on(conn, &id, &time::today_local())
                .map_err(wrap)?
                .0,
        )
    } else {
        None
    };
    Ok(Account {
        available: (kind == "credit").then(|| credit_limit.unwrap_or(0) + bal),
        id,
        name: r.get(1)?,
        kind,
        currency_code: r.get(3)?,
        currency_symbol: r.get(4)?,
        minor_units: r.get(5)?,
        opening_balance: r.get(6)?,
        opening_date: r.get(7)?,
        credit_limit,
        include_in_total: r.get(9)?,
        sort_order: r.get(10)?,
        archived: r.get(11)?,
        invest_kind: r.get(12)?,
        group_id: r.get(13)?,
        in_budget: !excluded(conn, BUDGET_EXCLUDED_KEY)
            .map_err(wrap)?
            .contains(&id_for_forecast),
        in_forecast: !crate::forecast::excluded_accounts(conn)
            .map_err(wrap)?
            .contains(&id_for_forecast),
        color: r.get(14)?,
        icon: r.get(15)?,
        balance: bal,
        value,
    })
}

/// Счета пользователя (без служебных счетов долгов) в порядке сортировки.
pub fn list(conn: &Connection, include_archived: bool) -> Result<Vec<Account>> {
    let sql = format!(
        "{SELECT} WHERE a.type <> 'debt' AND (?1 OR a.archived_at IS NULL)
         ORDER BY a.archived_at IS NOT NULL, a.sort_order, a.name"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([include_archived], |r| map(conn, r))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Счёт без баланса: для проверок при записи. На счёте с многолетней историей
/// баланс считается в сотни раз дольше самой записи (импорт выписки).
#[derive(Debug, Clone)]
pub struct Head {
    pub name: String,
    pub kind: String,
    pub currency_code: String,
    pub minor_units: u32,
    pub archived: bool,
}

pub fn head(conn: &Connection, id: &str) -> Result<Head> {
    conn.prepare_cached(
        "SELECT a.name, a.type, a.currency_code, c.minor_units, a.archived_at IS NOT NULL
         FROM accounts a JOIN currencies c ON c.code = a.currency_code WHERE a.id = ?1",
    )?
    .query_row([id], |r| {
        Ok(Head {
            name: r.get(0)?,
            kind: r.get(1)?,
            currency_code: r.get(2)?,
            minor_units: r.get(3)?,
            archived: r.get(4)?,
        })
    })
    .optional()?
    .ok_or(Error::NotFound("счёт"))
}

pub fn get(conn: &Connection, id: &str) -> Result<Account> {
    let sql = format!("{SELECT} WHERE a.id = ?1");
    conn.query_row(&sql, [id], |r| map(conn, r))
        .optional()?
        .ok_or(Error::NotFound("счёт"))
}

fn validate(conn: &Connection, input: &AccountInput) -> Result<(String, Option<String>)> {
    let name = input.name.trim();
    if name.is_empty() {
        return invalid("укажите название счёта");
    }
    if !USER_TYPES.contains(&input.kind.as_str()) {
        return invalid("тип счёта: наличные, карта, кредитная карта, вклад или брокерский счёт");
    }
    let invest_kind = match (input.kind.as_str(), input.invest_kind.as_deref()) {
        ("investment", None) => Some("broker".to_string()),
        ("investment", Some(k)) if crate::invest::INVEST_KINDS.contains(&k) => Some(k.to_string()),
        ("investment", Some(_)) => return invalid("вид счёта: брокерский, ИИС или ПДС"),
        _ => None,
    };
    currencies::get(conn, &input.currency_code)?;
    time::check_date(&input.opening_date)?;
    match (input.kind.as_str(), input.credit_limit) {
        ("credit", Some(limit)) if limit < 0 => {
            return invalid("кредитный лимит не может быть отрицательным")
        }
        ("credit", _) => {}
        (_, Some(_)) => return invalid("кредитный лимит бывает только у кредитной карты"),
        _ => {}
    }
    if input.kind != "credit" && input.opening_balance < 0 {
        return invalid("отрицательный остаток бывает только у кредитной карты");
    }
    Ok((name.to_string(), invest_kind))
}

pub fn create(conn: &Connection, input: &AccountInput) -> Result<String> {
    let id = ids::new_id();
    create_with_id(conn, &id, input)?;
    Ok(id)
}

/// Стабильный id в подтверждаемом плане импорта нужен до вставки операций.
pub(crate) fn create_with_id(conn: &Connection, id: &str, input: &AccountInput) -> Result<()> {
    let (name, invest_kind) = validate(conn, input)?;
    let now = time::now_utc();
    let order: i64 = conn.query_row(
        "SELECT COALESCE(max(sort_order) + 1, 0) FROM accounts",
        [],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO accounts (id, name, type, currency_code, opening_balance, opening_date, credit_limit,
                               include_in_total, sort_order, invest_kind, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
        params![
            id,
            name,
            input.kind,
            input.currency_code,
            input.opening_balance,
            input.opening_date,
            input.credit_limit,
            input.include_in_total,
            order,
            invest_kind,
            now
        ],
    )?;
    Ok(())
}

/// Изменить счёт. Суммы, хранящиеся в валюте счёта, нельзя переименовать
/// в другую валюту вместе с ним.
pub fn update(conn: &Connection, id: &str, input: &AccountInput) -> Result<()> {
    let (name, invest_kind) = validate(conn, input)?;
    let current = get(conn, id)?;
    if current.kind == "debt" {
        return invalid("служебный счёт долга меняется в разделе «Долги»");
    }
    if current.currency_code != input.currency_code {
        let reason: Option<String> = conn.query_row(
            "SELECT CASE
                WHEN EXISTS (SELECT 1 FROM transactions WHERE account_id = ?1 OR to_account_id = ?1)
                  OR EXISTS (SELECT 1 FROM bank_leg_versions WHERE account_id = ?1) THEN 'операции'
                WHEN EXISTS (SELECT 1 FROM import_deleted WHERE account_id = ?1 OR to_account_id = ?1)
                  THEN 'удалённые операции из выписки'
                WHEN EXISTS (SELECT 1 FROM account_values WHERE account_id = ?1) THEN 'оценки стоимости'
                WHEN EXISTS (SELECT 1 FROM goals WHERE account_id = ?1 AND reserve = 1) THEN 'резервы целей'
                WHEN EXISTS (SELECT 1 FROM account_reconciliations WHERE account_id = ?1) THEN 'сверки'
                WHEN EXISTS (SELECT 1 FROM recurring_rules WHERE account_id = ?1 OR to_account_id = ?1)
                  THEN 'повторяющиеся операции'
                WHEN EXISTS (SELECT 1 FROM transaction_templates WHERE account_id = ?1 AND amount IS NOT NULL)
                  THEN 'шаблоны с суммой'
             END",
            [id],
            |r| r.get(0),
        )?;
        if let Some(reason) = reason {
            return invalid(format!(
                "по счёту уже есть {reason}, поэтому валюту изменить нельзя"
            ));
        }
    }
    conn.execute(
        "UPDATE accounts SET name = ?2, type = ?3, currency_code = ?4, opening_balance = ?5, opening_date = ?6,
                credit_limit = ?7, include_in_total = ?8, invest_kind = ?10, updated_at = ?9
         WHERE id = ?1",
        params![
            id,
            name,
            input.kind,
            input.currency_code,
            input.opening_balance,
            input.opening_date,
            input.credit_limit,
            input.include_in_total,
            time::now_utc(),
            invest_kind
        ],
    )?;
    Ok(())
}

/// Р20: счета, чьи траты и доходы не входят в факт бюджета (JSON-список id).
pub const BUDGET_EXCLUDED_KEY: &str = "budget_excluded_accounts";

fn excluded(conn: &Connection, key: &str) -> Result<std::collections::HashSet<String>> {
    Ok(crate::settings::get(conn, key)?
        .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
        .unwrap_or_default()
        .into_iter()
        .collect())
}

/// Р20: куда входит счёт — общий баланс, факт бюджета, прогноз. Прогноз
/// хранит выключенные счета в своей настройке, здесь она же.
pub fn set_includes(
    conn: &Connection,
    id: &str,
    in_total: bool,
    in_budget: bool,
    in_forecast: bool,
) -> Result<()> {
    let a = get(conn, id)?;
    if a.kind == "debt" {
        return invalid("служебный счёт долга меняется в разделе «Долги»");
    }
    conn.execute(
        "UPDATE accounts SET include_in_total = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, in_total, time::now_utc()],
    )?;
    let mut off: Vec<String> = excluded(conn, BUDGET_EXCLUDED_KEY)?
        .into_iter()
        .filter(|x| x != id)
        .collect();
    if !in_budget {
        off.push(id.to_string());
    }
    off.sort();
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![
            BUDGET_EXCLUDED_KEY,
            serde_json::to_string(&off).expect("список строк")
        ],
    )?;
    let mut skip: Vec<String> = crate::forecast::excluded_accounts(conn)?
        .into_iter()
        .filter(|x| x != id)
        .collect();
    if !in_forecast {
        skip.push(id.to_string());
    }
    skip.sort();
    crate::forecast::set_excluded_accounts(conn, &skip)
}

/// Р21: цвет и значок счёта (`None` — без них). Имена — как у категорий.
pub fn set_look(
    conn: &Connection,
    id: &str,
    icon: Option<&str>,
    color: Option<&str>,
) -> Result<()> {
    get(conn, id)?;
    let icon = icon.map(str::trim).filter(|s| !s.is_empty());
    let color = color.map(str::trim).filter(|s| !s.is_empty());
    if let Some(i) = icon {
        if i.len() > 32
            || !i
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return invalid("неизвестный значок счёта");
        }
    }
    if let Some(c) = color {
        if !crate::categories::COLORS.contains(&c) {
            return invalid("неизвестный цвет счёта");
        }
    }
    conn.execute(
        "UPDATE accounts SET icon = ?2, color = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, icon, color, time::now_utc()],
    )?;
    Ok(())
}

/// Р19: перенести счёт в группу (`None` — без группы).
pub fn set_group(conn: &Connection, id: &str, group_id: Option<&str>) -> Result<()> {
    get(conn, id)?;
    if let Some(g) = group_id {
        crate::account_groups::get(conn, g)?;
    }
    conn.execute(
        "UPDATE accounts SET group_id = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, group_id, time::now_utc()],
    )?;
    Ok(())
}

/// Перемещение открытого счёта одной записью в журнале отмены.
pub fn move_account(
    conn: &mut Connection,
    id: &str,
    group_id: Option<&str>,
    before_id: Option<&str>,
) -> Result<()> {
    let tx = conn.transaction()?;
    if let Some(group) = group_id {
        crate::account_groups::get(&tx, group)?;
    }
    let mut accounts = {
        let mut stmt = tx.prepare(
            "SELECT id, group_id FROM accounts WHERE archived_at IS NULL AND type <> 'debt'
             ORDER BY sort_order, name, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let source = accounts
        .iter()
        .position(|(key, _)| key == id)
        .ok_or(crate::Error::NotFound("открытый счёт"))?;
    if let Some(target) = before_id {
        if !accounts
            .iter()
            .any(|(key, group)| key == target && group.as_deref() == group_id)
        {
            return invalid("счёт назначения перемещён или закрыт");
        }
    }
    let same_group = accounts[source].1.as_deref() == group_id;
    let next_sibling = accounts
        .iter()
        .skip(source + 1)
        .find(|(_, group)| group.as_deref() == group_id)
        .map(|(key, _)| key.as_str());
    if same_group && (before_id == Some(id) || before_id == next_sibling) {
        return Ok(());
    }
    let moved = accounts.remove(source);
    let destination = match before_id {
        Some(target) => accounts
            .iter()
            .position(|(key, _)| key == target)
            .ok_or(crate::Error::NotFound("счёт назначения"))?,
        None => accounts
            .iter()
            .rposition(|(_, group)| group.as_deref() == group_id)
            .map_or(source, |i| i + 1),
    };
    accounts.insert(destination, moved);
    if !same_group {
        tx.execute(
            "UPDATE accounts SET group_id = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, group_id, time::now_utc()],
        )?;
    }
    if source != destination {
        let mut update =
            tx.prepare("UPDATE accounts SET sort_order = ?2 WHERE id = ?1 AND sort_order <> ?2")?;
        for (position, (key, _)) in accounts.iter().enumerate() {
            update.execute(params![key, position as i64])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Р19: новый порядок счетов (перетаскиванием). Счета не из списка остаются после.
pub fn reorder(conn: &Connection, ids: &[String]) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    for id in ids {
        head(&tx, id)?;
    }
    let total = ids.len() as i64;
    tx.execute("UPDATE accounts SET sort_order = sort_order + ?1", [total])?;
    for (i, id) in ids.iter().enumerate() {
        tx.execute(
            "UPDATE accounts SET sort_order = ?2 WHERE id = ?1",
            params![id, i as i64],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Закрыть (архивировать) или вернуть счёт. История операций остаётся.
pub fn set_archived(conn: &Connection, id: &str, archived: bool) -> Result<()> {
    get(conn, id)?;
    conn.execute(
        "UPDATE accounts SET archived_at = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, archived.then(time::now_utc), time::now_utc()],
    )?;
    Ok(())
}

/// Корректировка баланса при сверке: записывает разницу между реальным
/// остатком и учётом отдельной операцией. Возвращает id операции или `None`,
/// если расхождения нет.
pub fn adjust_balance(
    conn: &Connection,
    account_id: &str,
    actual_balance: i64,
    date: &str,
    note: Option<&str>,
) -> Result<Option<String>> {
    time::check_date(date)?;
    let account = get(conn, account_id)?;
    if account.archived {
        return invalid("счёт закрыт");
    }
    let diff = balance_difference(actual_balance, balance(conn, account_id, Some(date))?)?;
    record_adjustment(conn, account_id, date, diff, note)
}

pub(crate) fn balance_difference(actual: i64, recorded: i64) -> Result<i64> {
    actual
        .checked_sub(recorded)
        .ok_or_else(|| Error::Validation("расхождение не помещается в допустимую сумму".into()))
}

pub(crate) fn record_adjustment(
    conn: &Connection,
    account_id: &str,
    date: &str,
    diff: i64,
    note: Option<&str>,
) -> Result<Option<String>> {
    if diff == 0 {
        return Ok(None);
    }
    let id = ids::new_id();
    let now = time::now_utc();
    conn.execute(
        "INSERT INTO transactions (id, type, date, account_id, amount, note, created_at, updated_at)
         VALUES (?1, 'adjustment', ?2, ?3, ?4, ?5, ?6, ?6)",
        params![id, date, account_id, diff, note.unwrap_or("Корректировка баланса"), now],
    )?;
    Ok(Some(id))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub base_currency: String,
    pub base_symbol: String,
    /// В валюте каждого счёта на ту же дату, что и общий баланс.
    pub balances_on_date: std::collections::BTreeMap<String, i64>,
    /// Сумма счетов с «учитывать в общем балансе» в основной валюте.
    pub total: i64,
    /// Валюты, для которых нет курса: такие счета в общий баланс не вошли.
    pub missing_rates: Vec<String>,
}

/// Общий баланс по всем открытым счетам в основной валюте по последнему
/// известному курсу на дату. Брокерские счета входят по стоимости.
pub fn totals(conn: &Connection, on: &str) -> Result<Totals> {
    let base = currencies::base_currency(conn)?;
    let base_symbol = currencies::get(conn, &base)?.symbol;
    let mut total = 0i64;
    let mut missing_rates = Vec::new();
    let mut balances_on_date = std::collections::BTreeMap::new();
    for a in list(conn, false)? {
        let bal = if a.kind == "investment" {
            crate::invest::value_on(conn, &a.id, on)?.0
        } else {
            historical_balance(conn, &a.id, on)?
        };
        balances_on_date.insert(a.id, bal);
        if !a.include_in_total || (a.opening_date.as_str() > on && bal == 0) {
            continue;
        }
        match currencies::convert(conn, bal, &a.currency_code, &base, on)? {
            Some(v) => total += v,
            None if !missing_rates.contains(&a.currency_code) => {
                missing_rates.push(a.currency_code)
            }
            None => {}
        }
    }
    Ok(Totals {
        base_currency: base,
        base_symbol,
        balances_on_date,
        total,
        missing_rates,
    })
}

/// Исторический баланс на конец каждой из дат `dates` (по возрастанию).
/// Закрытые счета сохраняют свои прошлые остатки. Как в [`totals`],
/// инвестиционные счета входят по оценке, исключённые из итога — пропускаются.
/// Список счетов и баланс на первую дату считаются один раз, дальше к балансу
/// прибавляются движения по дням: календарь со слоем «Остаток на конец дня»
/// на 50 000 операций строился 1,2 с (по запросу на каждый день и счёт).
pub fn totals_on_days(conn: &Connection, dates: &[String]) -> Result<Vec<i64>> {
    if dates.is_empty() {
        return Ok(Vec::new());
    }
    let base = currencies::base_currency(conn)?;
    let mut out = vec![0i64; dates.len()];
    for a in list(conn, true)?.into_iter().filter(|a| a.include_in_total) {
        let values = values_on_days(conn, &a.id, a.kind == "investment", dates)?;
        for (i, d) in dates.iter().enumerate() {
            if let Some(v) = currencies::convert(conn, values[i], &a.currency_code, &base, d)? {
                out[i] += v;
            }
        }
    }
    Ok(out)
}

/// Суммы в валюте счёта на упорядоченные даты календаря или графика активов.
/// Первая точка включает всю предысторию, каждое следующее движение читаем один раз.
pub(crate) fn values_on_days(
    conn: &Connection,
    id: &str,
    investment: bool,
    dates: &[String],
) -> Result<Vec<i64>> {
    let (Some(first), Some(last)) = (dates.first(), dates.last()) else {
        return Ok(Vec::new());
    };
    if investment {
        return dates
            .iter()
            .map(|d| crate::invest::value_on(conn, id, d).map(|v| v.0))
            .collect();
    }
    let initial = historical_balance(conn, id, first)?;
    if first == last {
        return Ok(vec![initial; dates.len()]);
    }
    let mut moves = conn.prepare_cached(
        "SELECT date, sum(v) FROM (
             SELECT t.date, CASE t.type WHEN 'income' THEN t.amount
                                        WHEN 'adjustment' THEN t.amount
                                        ELSE -t.amount END AS v
             FROM transactions t
             WHERE t.account_id = ?1 AND t.status = 'cleared' AND t.date > ?2 AND t.date <= ?3
             UNION ALL
             SELECT t.date, t.to_amount FROM transactions t
             WHERE t.to_account_id = ?1 AND t.type = 'transfer' AND t.status = 'cleared'
               AND t.date > ?2 AND t.date <= ?3
             UNION ALL
             SELECT opening_date, opening_balance FROM accounts
             WHERE id = ?1 AND opening_date > ?2 AND opening_date <= ?3)
         GROUP BY date ORDER BY date",
    )?;
    let mut rows = moves.query(params![id, first, last])?;
    let mut next = rows.next()?;
    let mut balance = i128::from(initial);
    let mut out = Vec::with_capacity(dates.len());
    for d in dates {
        while let Some(row) = next {
            if row.get::<_, String>(0)? > *d {
                break;
            }
            balance += i128::from(row.get::<_, i64>(1)?);
            next = rows.next()?;
        }
        out.push(
            i64::try_from(balance)
                .map_err(|_| Error::InvalidAmount("слишком большой остаток".into()))?,
        );
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::storage::Storage;

    pub fn input(name: &str, kind: &str, currency: &str, opening: i64) -> AccountInput {
        AccountInput {
            name: name.into(),
            kind: kind.into(),
            currency_code: currency.into(),
            opening_balance: opening,
            opening_date: "2026-10-01".into(),
            credit_limit: None,
            include_in_total: true,
            invest_kind: None,
        }
    }

    #[test]
    fn moving_an_account_updates_group_and_order_in_one_undo() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        let group = crate::account_groups::create(c, "Резерв").unwrap();
        let first = create(c, &input("А", "cash", "RUB", 0)).unwrap();
        let second = create(c, &input("Б", "cash", "RUB", 300)).unwrap();
        let moved = create(c, &input("В", "cash", "RUB", 1200)).unwrap();
        set_group(c, &first, Some(&group)).unwrap();
        set_group(c, &second, Some(&group)).unwrap();
        let order = |c: &Connection| {
            list(c, false)
                .unwrap()
                .into_iter()
                .map(|a| a.id)
                .collect::<Vec<_>>()
        };
        let original_order = order(c);
        let mut history = crate::undo::Journal::default();
        history
            .record(c, "Перемещение", |c| {
                move_account(c, &moved, Some(&group), Some(&second))
            })
            .unwrap();
        assert_eq!(order(c), [&first, &moved, &second].map(String::clone));
        assert_eq!(get(c, &moved).unwrap().group_id, Some(group.clone()));
        assert_eq!(get(c, &moved).unwrap().balance, 1200);
        history
            .record(c, "Повтор", |c| {
                move_account(c, &moved, Some(&group), Some(&second))
            })
            .unwrap();
        history.undo(c).unwrap();
        assert!(history.state().undo.is_none());
        assert_eq!(order(c), original_order);
        assert_eq!(get(c, &moved).unwrap().group_id, None);
        history.redo(c).unwrap();
        move_account(c, &moved, Some(&group), None).unwrap();
        assert_eq!(order(c), [&first, &second, &moved].map(String::clone));
    }

    #[test]
    fn failed_account_move_leaves_group_and_order_untouched() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        let group = crate::account_groups::create(c, "Резерв").unwrap();
        let first = create(c, &input("А", "cash", "RUB", 300)).unwrap();
        let second = create(c, &input("Б", "cash", "RUB", 1200)).unwrap();
        set_group(c, &first, Some(&group)).unwrap();
        let snapshot = |c: &Connection| {
            list(c, false)
                .unwrap()
                .into_iter()
                .map(|a| (a.id, a.group_id, a.sort_order, a.balance))
                .collect::<Vec<_>>()
        };
        let old = snapshot(c);
        assert!(move_account(c, &second, None, Some(&first)).is_err());
        assert!(move_account(c, &second, Some("missing"), None).is_err());
        c.execute_batch(
            "CREATE TEMP TRIGGER fail_reorder BEFORE UPDATE OF sort_order ON accounts
                         BEGIN SELECT RAISE(ABORT,'test'); END;",
        )
        .unwrap();
        assert!(move_account(c, &second, Some(&group), Some(&first)).is_err());
        assert_eq!(snapshot(c), old);
        set_archived(c, &first, true).unwrap();
        assert!(move_account(c, &second, Some(&group), Some(&first)).is_err());
        assert!(move_account(c, &first, None, None).is_err());
        assert_eq!(get(c, &second).unwrap().group_id, None);
    }

    #[test]
    fn save_form_is_atomic_and_undoes_all_options_together() {
        let mut db = Storage::open_in_memory().unwrap();
        let group = crate::account_groups::create(db.conn(), "Семья").unwrap();
        let mut history = crate::undo::Journal::default();
        let deposit = input("Вклад", "savings", "RUB", 7_000);
        let mut options = AccountOptions {
            in_budget: false,
            in_forecast: false,
            group_id: Some(group.clone()),
            icon: Some("wallet".into()),
            color: Some("mint".into()),
        };
        let id = history
            .record(db.conn_mut(), "Вклад", |c| {
                save_form(c, None, &deposit, Some(&options))
            })
            .unwrap();
        let verify = |c: &Connection| {
            let a = get(c, &id).unwrap();
            assert_eq!(
                (a.name.as_str(), a.balance, a.group_id.as_ref()),
                ("Вклад", 7_000, Some(&group))
            );
            assert_eq!(a.icon.as_deref(), Some("wallet"));
            assert!(!a.in_budget && !a.in_forecast);
        };
        verify(db.conn());
        history.undo(db.conn()).unwrap();
        assert!(history.state().undo.is_none());
        assert!(get(db.conn(), &id).is_err());
        assert!(crate::settings::get(db.conn(), BUDGET_EXCLUDED_KEY)
            .unwrap()
            .is_none());
        history.redo(db.conn()).unwrap();
        verify(db.conn());
        let mut changed = deposit.clone();
        changed.name = "После правки".into();
        options.group_id = None;
        options.color = Some("несуществующий цвет".into());
        assert!(save_form(db.conn_mut(), Some(&id), &changed, Some(&options)).is_err());
        assert!(save_form(db.conn_mut(), None, &changed, Some(&options)).is_err());
        assert_eq!(list(db.conn(), false).unwrap().len(), 1);
        verify(db.conn());
    }

    #[test]
    fn create_list_archive() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let cash = create(c, &input("Наличные", "cash", "RUB", 500_000)).unwrap();
        create(c, &input("Карта Сбер", "debit", "RUB", 4_250_000)).unwrap();
        let all = list(c, false).unwrap();
        assert_eq!(
            all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            ["Наличные", "Карта Сбер"]
        );
        assert_eq!(all[0].balance, 500_000);
        set_archived(c, &cash, true).unwrap();
        assert_eq!(list(c, false).unwrap().len(), 1);
        assert!(list(c, true)
            .unwrap()
            .iter()
            .any(|a| a.id == cash && a.archived));
    }

    #[test]
    fn validation() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        assert!(create(c, &input(" ", "cash", "RUB", 0)).is_err());
        assert!(create(c, &input("X", "debt", "RUB", 0)).is_err());
        assert!(create(c, &input("X", "cash", "XXX", 0)).is_err());
        assert!(create(c, &input("X", "cash", "RUB", -1)).is_err());
        let mut card = input("Кредитка", "cash", "RUB", 0);
        card.credit_limit = Some(10_000_000);
        assert!(create(c, &card).is_err(), "лимит только у кредитки");
    }

    #[test]
    fn snapshot_uses_one_date_even_for_excluded_and_future_accounts() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = create(c, &input("Карта", "debit", "RUB", 80_000)).unwrap();
        let mut other = input("Вне баланса", "cash", "RUB", 4_000);
        other.include_in_total = false;
        let other_id = create(c, &other).unwrap();
        let before = totals(c, "2026-09-30").unwrap();
        assert_eq!(before.balances_on_date[&card], 0);
        assert_eq!(before.balances_on_date[&other_id], 0);
        adjust_balance(c, &card, 79_900, "2026-10-03", None).unwrap();
        let current = totals(c, "2026-10-02").unwrap();
        assert_eq!(current.balances_on_date[&card], current.total);
        assert_eq!(current.total, 80_000);
        assert_eq!(current.balances_on_date[&other_id], 4_000);
        assert_eq!(totals(c, "2026-10-03").unwrap().total, 79_900);
        assert_eq!(balance(c, &card, None).unwrap(), 79_900);
    }

    #[test]
    fn credit_card_available() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let mut card = input("Кредитка Т-Банк", "credit", "RUB", -1_500_000);
        card.credit_limit = Some(10_000_000);
        let id = create(c, &card).unwrap();
        let a = get(c, &id).unwrap();
        assert_eq!(a.balance, -1_500_000);
        assert_eq!(a.available, Some(8_500_000));
    }

    #[test]
    fn reconciliation_scenario() {
        // Сценарий «Сверка»: в приложении на 350 ₽ больше, чем в банке.
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let card = create(c, &input("Карта", "debit", "RUB", 1_000_000)).unwrap();
        let id = adjust_balance(c, &card, 965_000, "2026-10-31", None).unwrap();
        assert!(id.is_some());
        assert_eq!(balance(c, &card, None).unwrap(), 965_000);
        let amount: i64 = c
            .query_row(
                "SELECT amount FROM transactions WHERE type = 'adjustment'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(amount, -35_000);
        assert_eq!(
            adjust_balance(c, &card, 965_000, "2026-10-31", None).unwrap(),
            None,
            "расхождения больше нет"
        );
    }

    #[test]
    fn totals_in_base_currency() {
        // Сценарий «Валютный вклад»: 2 000 $ в общем балансе по курсу.
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        create(c, &input("Карта", "debit", "RUB", 5_000_000)).unwrap();
        create(c, &input("Вклад USD", "savings", "USD", 200_000)).unwrap();
        let mut hidden = input("Копилка", "cash", "RUB", 100_000);
        hidden.include_in_total = false;
        create(c, &hidden).unwrap();

        let t = totals(c, "2026-10-20").unwrap();
        assert_eq!(t.total, 5_000_000);
        assert_eq!(t.missing_rates, ["USD"]);

        currencies::set_rate(c, "2026-10-20", "USD", "RUB", "92").unwrap();
        let t = totals(c, "2026-10-20").unwrap();
        assert_eq!(t.total, 5_000_000 + 18_400_000);
        assert!(t.missing_rates.is_empty());
        assert_eq!(t.base_symbol, "₽");
    }

    #[test]
    fn currency_locked_after_transactions() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let id = create(c, &input("Карта", "debit", "RUB", 0)).unwrap();
        update(c, &id, &input("Карта USD", "debit", "USD", 0)).unwrap();
        adjust_balance(c, &id, 100, "2026-10-20", None).unwrap();
        assert!(update(c, &id, &input("Карта", "debit", "RUB", 0)).is_err());
    }
}
