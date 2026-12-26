//! Операции: доходы, расходы, переводы (в том числе между валютами).

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::invalid;
use crate::{accounts, categories, currencies, ids, money, time, Error, Result};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TxnInput {
    #[serde(rename = "type")]
    pub kind: String,
    pub date: String,
    pub account_id: String,
    pub amount: i64,
    pub category_id: Option<String>,
    pub to_account_id: Option<String>,
    /// Сумма зачисления; для перевода в той же валюте можно не указывать.
    pub to_amount: Option<i64>,
    pub payee: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Txn {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub date: String,
    pub account_id: String,
    pub account_name: String,
    pub currency_symbol: String,
    pub minor_units: u32,
    pub amount: i64,
    pub to_account_id: Option<String>,
    pub to_account_name: Option<String>,
    pub to_currency_symbol: Option<String>,
    pub to_minor_units: Option<u32>,
    pub to_amount: Option<i64>,
    pub category_id: Option<String>,
    /// «Транспорт → Такси» или «Продукты».
    pub category_name: Option<String>,
    pub payee: Option<String>,
    pub note: Option<String>,
    pub debt_id: Option<String>,
    /// Поездка или событие, к которому отнесена операция.
    pub event_id: Option<String>,
    pub event_name: Option<String>,
    /// Общий идентификатор частей разбитого чека.
    pub split_id: Option<String>,
    /// Трата учитывается в месячных расчётах N месяцев (2–24).
    pub spread_months: Option<i64>,
    /// Теги операции по алфавиту.
    pub tags: Vec<String>,
    /// Возврат денег за покупку (0.29): приход на счёт, в бюджете — минус
    /// расход категории покупки.
    pub refund: bool,
    /// Исходный расход возврата (если он не удалён).
    pub refund_of: Option<String>,
    /// Дата, по которой возврат попадает в бюджетный месяц (дата покупки);
    /// `None` — по дате самого возврата.
    pub count_date: Option<String>,
    /// Код валюты счёта (итоги групп различают валюты с одним символом).
    pub currency_code: String,
    pub spending_excluded: bool,
    /// Итоговое правило с учётом категории, её родителя и покупки для возврата.
    pub spending_excluded_effective: bool,
    /// Участие исходной стороны в обычной аналитике до отбора типа операции.
    pub effective_included: bool,
    pub inclusion_override: Option<bool>,
    pub to_inclusion_override: Option<bool>,
    pub unpaired_own_transfer: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counted_share: Option<CountedShare>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank_legs: Option<Vec<crate::bank_analytics::DisplayLeg>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CountedShare {
    pub amount: i64,
    pub budget_amount: i64,
    pub budget_currency: String,
    pub missing_rate: bool,
}

fn clean(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Проверенная операция, готовая к записи.
struct Checked {
    category_id: Option<String>,
    to_account_id: Option<String>,
    to_amount: Option<i64>,
    payee: Option<String>,
    note: Option<String>,
}

fn check_account(conn: &Connection, id: &str, previous: &[&str]) -> Result<accounts::Head> {
    let a = accounts::head(conn, id)?;
    if a.kind == "debt" {
        return invalid("операции по долгу записываются в разделе «Долги»");
    }
    // В закрытый счёт нельзя записать новую операцию, но старую можно поправить.
    if a.archived && !previous.contains(&id) {
        return invalid(format!("счёт «{}» закрыт", a.name));
    }
    Ok(a)
}

fn validate(conn: &Connection, input: &TxnInput, previous: &[&str]) -> Result<Checked> {
    time::check_date(&input.date)?;
    if input.amount <= 0 {
        return invalid("сумма должна быть больше нуля");
    }
    let from = check_account(conn, &input.account_id, previous)?;
    let payee = clean(&input.payee);
    let note = clean(&input.note);
    match input.kind.as_str() {
        "expense" | "income" => {
            let Some(cat) = input.category_id.as_deref() else {
                return invalid("выберите категорию");
            };
            if categories::kind_of(conn, cat)? != input.kind {
                return invalid(if input.kind == "expense" {
                    "для расхода нужна категория расходов"
                } else {
                    "для дохода нужна категория доходов"
                });
            }
            Ok(Checked {
                category_id: Some(cat.into()),
                to_account_id: None,
                to_amount: None,
                payee,
                note,
            })
        }
        "transfer" => {
            let Some(to_id) = input.to_account_id.as_deref() else {
                return invalid("выберите счёт зачисления");
            };
            if to_id == input.account_id {
                return invalid("перевод должен быть между разными счетами");
            }
            let to = check_account(conn, to_id, previous)?;
            let to_amount = match input.to_amount {
                Some(v) if v <= 0 => return invalid("сумма зачисления должна быть больше нуля"),
                Some(v) => v,
                None if from.currency_code == to.currency_code => input.amount,
                None => return invalid("счета в разных валютах: укажите сумму зачисления"),
            };
            if from.currency_code == to.currency_code && to_amount != input.amount {
                return invalid(
                    "счета в одной валюте: суммы списания и зачисления должны совпадать",
                );
            }
            Ok(Checked {
                category_id: None,
                to_account_id: Some(to_id.into()),
                to_amount: Some(to_amount),
                payee,
                note,
            })
        }
        "adjustment" => invalid("корректировка делается кнопкой «Сверить баланс» на счёте"),
        _ => invalid("тип операции: расход, доход или перевод"),
    }
}

pub fn create(conn: &Connection, input: &TxnInput) -> Result<String> {
    let c = validate(conn, input, &[])?;
    let id = ids::new_id();
    let now = time::now_utc();
    conn.execute(
        "INSERT INTO transactions (id, type, date, account_id, amount, category_id, to_account_id, to_amount,
                                   payee, note, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
        params![
            id,
            input.kind,
            input.date,
            input.account_id,
            input.amount,
            c.category_id,
            c.to_account_id,
            c.to_amount,
            c.payee,
            c.note,
            now
        ],
    )?;
    Ok(id)
}

struct Existing {
    unpaired_own_transfer: bool,
    kind: String,
    account_id: String,
    to_account_id: Option<String>,
    debt_id: Option<String>,
    split_id: Option<String>,
}

fn existing(conn: &Connection, id: &str) -> Result<Existing> {
    conn.query_row(
        "SELECT type, account_id, to_account_id, debt_id, split_id, unpaired_own_transfer
         FROM transactions WHERE id = ?1",
        [id],
        |r| {
            Ok(Existing {
                kind: r.get(0)?,
                account_id: r.get(1)?,
                to_account_id: r.get(2)?,
                debt_id: r.get(3)?,
                split_id: r.get(4)?,
                unpaired_own_transfer: r.get(5)?,
            })
        },
    )
    .optional()?
    .ok_or(Error::NotFound("операция"))
}

pub fn update(conn: &Connection, id: &str, input: &TxnInput) -> Result<()> {
    update_fields(conn, id, input, None)
}

/// Личная отметка для известной стороны своего перевода. Сумма и счёт сохраняются.
pub fn set_unpaired_own_transfer(conn: &Connection, id: &str, own: bool) -> Result<()> {
    let update = |conn: &Connection| {
        crate::bank_analytics::clarification::remember_if_ambiguous(conn, id)?;
        set_own_flag(conn, id, own)
    };
    if !conn.is_autocommit() {
        return update(conn);
    }
    let tx = conn.unchecked_transaction()?;
    update(&tx)?;
    tx.commit()?;
    Ok(())
}

/// Автоматический импорт не подтверждает владельца от имени пользователя.
pub(crate) fn set_own_flag(conn: &Connection, id: &str, own: bool) -> Result<()> {
    existing(conn, id)?;
    let changed = conn.execute(
        "UPDATE transactions SET unpaired_own_transfer = ?2, updated_at = ?3
         WHERE id = ?1 AND type IN ('income','expense') AND debt_id IS NULL AND refund = 0
           AND split_id IS NULL AND spread_months IS NULL
           AND NOT EXISTS (SELECT 1 FROM transactions r WHERE r.refund_of = ?1)",
        params![id, own, time::now_utc()],
    )?;
    if changed == 0 {
        return invalid(
            "отметка доступна для обычного дохода или расхода без долга, возврата и распределения",
        );
    }
    Ok(())
}

/// Явное правило расхода. Чек редактируется целиком, поэтому все его части
/// переключаются одним запросом. После удаления покупки её возврат самостоятелен.
pub fn set_spending_excluded(conn: &Connection, id: &str, excluded: bool) -> Result<()> {
    let (kind, split_id, orphan_refund): (String, Option<String>, bool) = conn
        .query_row(
            "SELECT type, split_id, refund = 1 AND refund_of IS NULL FROM transactions WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::NotFound("операция"))?;
    if kind != "expense" && !orphan_refund {
        return invalid("изменить учёт можно у расхода; связанный возврат следует за покупкой");
    }
    conn.execute(
        "WITH purchases(id) AS (SELECT id FROM transactions WHERE id = ?1 OR split_id = ?4)
         UPDATE transactions SET spending_excluded = ?2, updated_at = ?3
         WHERE spending_excluded <> ?2
           AND (id IN (SELECT id FROM purchases) OR refund_of IN (SELECT id FROM purchases))",
        params![id, excluded, time::now_utc(), split_id],
    )?;
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventChange {
    // Только явный null снимает выбранное событие.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub event_id: Option<String>,
}

fn update_fields(
    conn: &Connection,
    id: &str,
    input: &TxnInput,
    event_change: Option<&EventChange>,
) -> Result<()> {
    let old = existing(conn, id)?;
    if old.debt_id.is_some() {
        return invalid("это платёж по долгу: измените его в карточке долга");
    }
    if old.kind == "adjustment" {
        return invalid("корректировку можно только удалить и сделать сверку заново");
    }
    if old.split_id.is_some() {
        return invalid("это часть разбитого чека: измените чек целиком");
    }
    let refund: bool =
        conn.query_row("SELECT refund FROM transactions WHERE id = ?1", [id], |r| {
            r.get(0)
        })?;
    if refund {
        return invalid("это возврат: измените его в окне возврата");
    }
    let previous: Vec<&str> = [Some(old.account_id.as_str()), old.to_account_id.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let c = validate(conn, input, &previous)?;
    let event_id = event_change.and_then(|change| change.event_id.as_deref());
    if let Some(event) = event_id {
        if !matches!(input.kind.as_str(), "income" | "expense") {
            return invalid("к событию можно отнести только доход или расход");
        }
        crate::events::ensure_exists(conn, event)?;
    }
    let type_change = old.kind != input.kind;
    let account_change = old.account_id != input.account_id || old.to_account_id != c.to_account_id;
    // Внутри импорта транзакция уже открыта. Ручная правка смены счёта
    // сохраняет реквизиты и правило аналитики одним коммитом.
    let tx = ((type_change || account_change) && conn.is_autocommit())
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    crate::refunds::purchase_edited(
        conn,
        id,
        &input.kind,
        input.amount,
        &input.date,
        c.category_id.as_deref(),
        &input.account_id,
    )?;
    // В старой базе на новом счёте мог остаться выбор давно удалённой
    // стороны перевода. После UPDATE она уже выглядит действующей.
    if type_change {
        crate::bank_inclusion::discard_obsolete(conn, id)?;
    }
    conn.execute(
        "UPDATE transactions SET type = ?2, date = ?3, account_id = ?4, amount = ?5, category_id = ?6,
                to_account_id = ?7, to_amount = ?8, payee = ?9, note = ?10, updated_at = ?11,
                spread_months = CASE WHEN ?2 = 'expense' THEN spread_months END,
                unpaired_own_transfer = CASE WHEN ?2 = type THEN unpaired_own_transfer ELSE 0 END,
                event_id = CASE WHEN ?12 THEN ?13 ELSE event_id END
         WHERE id = ?1",
        params![
            id,
            input.kind,
            input.date,
            input.account_id,
            input.amount,
            c.category_id,
            c.to_account_id,
            c.to_amount,
            c.payee,
            c.note,
            time::now_utc(),
            event_change.is_some(),
            event_id
        ],
    )?;
    if type_change {
        crate::bank_inclusion::discard_obsolete(conn, id)?;
    } else if account_change {
        let source = (old.account_id.as_str(), input.account_id.as_str());
        if let (Some(from), Some(to)) = (old.to_account_id.as_deref(), c.to_account_id.as_deref()) {
            crate::bank_inclusion::change_accounts(conn, id, &[source, (from, to)])?;
        } else {
            crate::bank_inclusion::change_account(conn, id, source.0, source.1)?;
        }
    }
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(())
}

/// Перенести операцию на другой день (перетаскиванием в календаре).
pub fn move_to(conn: &Connection, id: &str, date: &str) -> Result<()> {
    time::check_date(date)?;
    let old = existing(conn, id)?;
    if old.debt_id.is_some() {
        return invalid("это платёж по долгу: дату меняют в карточке долга");
    }
    if old.kind == "adjustment" {
        return invalid("корректировку нельзя перенести: сделайте сверку заново");
    }
    // То же правило, что и в форме возврата: возврат не раньше покупки
    // (покупку позже её возврата не пускает refunds::purchase_moved ниже).
    let refund_purchase: Option<String> = conn
        .query_row(
            "SELECT p.date FROM transactions r JOIN transactions p ON p.id = r.refund_of
         WHERE r.id = ?1 AND r.refund = 1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    if refund_purchase.is_some_and(|p| date < p.as_str()) {
        return invalid("возврат не может быть раньше покупки");
    }
    let moved: Vec<String> = match &old.split_id {
        Some(split) => conn
            .prepare("SELECT id FROM transactions WHERE split_id = ?1")?
            .query_map([split], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?,
        None => vec![id.to_string()],
    };
    for m in &moved {
        crate::refunds::purchase_moved(conn, m, date)?;
    }
    // Разбитый чек переносится целиком.
    conn.execute(
        "UPDATE transactions SET date = ?2, updated_at = ?3
         WHERE id = ?1 OR (?4 IS NOT NULL AND split_id = ?4)",
        params![id, date, time::now_utc(), old.split_id],
    )?;
    Ok(())
}

/// Удалить операцию; часть разбитого чека удаляет весь чек.
pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    let old = existing(conn, id)?;
    if old.debt_id.is_some() {
        return invalid("это платёж по долгу: удалите его в карточке долга");
    }
    match &old.split_id {
        Some(split) => {
            crate::import_log::remember_deleted(conn, "t.split_id = ?1", split)?;
            conn.execute("DELETE FROM transactions WHERE split_id = ?1", [split])?
        }
        None => {
            crate::import_log::remember_deleted(conn, "t.id = ?1", id)?;
            conn.execute("DELETE FROM transactions WHERE id = ?1", [id])?
        }
    };
    Ok(())
}

/// Учитывать расход в месячных расчётах `months` месяцев (2–24) или, с `None`,
/// в месяце траты. Баланс счёта от этого не меняется.
pub fn set_spread(conn: &Connection, id: &str, months: Option<i64>) -> Result<()> {
    let old = existing(conn, id)?;
    if let Some(n) = months {
        if old.kind != "expense" || old.unpaired_own_transfer {
            return invalid("учитывать по месяцам можно только расход");
        }
        if !(2..=24).contains(&n) {
            return invalid("учитывать по месяцам можно от 2 до 24 месяцев");
        }
        if old.debt_id.is_some() {
            return invalid("это платёж по долгу: его нельзя делить по месяцам");
        }
        if crate::refunds::has_refunds(conn, id)? {
            return invalid("по этой покупке есть возврат: её нельзя делить по месяцам");
        }
    }
    conn.execute(
        "UPDATE transactions SET spread_months = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, months, time::now_utc()],
    )?;
    Ok(())
}

/// Что ещё сохраняется вместе с операцией из формы: «Учитывать по месяцам» и теги.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TxnExtra {
    pub spread_months: Option<i64>,
    pub tags: Vec<String>,
}

/// Записать дополнения формы к операции `id`.
pub fn apply_extra(conn: &Connection, id: &str, extra: &TxnExtra) -> Result<()> {
    set_spread(conn, id, extra.spread_months)?;
    crate::tags::set_for(conn, id, &extra.tags)
}

/// Новая операция вместе с дополнениями формы (одна запись, одна отмена).
pub fn create_with(conn: &mut Connection, input: &TxnInput, extra: &TxnExtra) -> Result<String> {
    let tx = conn.transaction()?;
    let id = create_with_in(&tx, input, extra)?;
    tx.commit()?;
    Ok(id)
}

/// Записать операцию внутри уже открытой транзакции вызывающего кода.
pub fn create_with_in(conn: &Connection, input: &TxnInput, extra: &TxnExtra) -> Result<String> {
    let id = create(conn, input)?;
    apply_extra(conn, &id, extra)?;
    Ok(id)
}

/// Изменить операцию вместе с дополнениями формы.
pub fn update_with(
    conn: &mut Connection,
    id: &str,
    input: &TxnInput,
    extra: &TxnExtra,
) -> Result<()> {
    update_with_event(conn, id, input, extra, None)
}

/// Полная правка одним шагом. При отсутствии event_change связь сохраняется.
pub fn update_with_event(
    conn: &mut Connection,
    id: &str,
    input: &TxnInput,
    extra: &TxnExtra,
    event_change: Option<&EventChange>,
) -> Result<()> {
    let tx = conn.transaction()?;
    let mark = crate::history::last_id(&tx)?;
    update_fields(&tx, id, input, event_change)?;
    set_spread(&tx, id, extra.spread_months)?;
    // Правка тегов существующей операции попадает в ту же запись истории.
    crate::tags::edit_for(&tx, id, &extra.tags, Some(mark))?;
    tx.commit()?;
    Ok(())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Filter {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    /// Счёт списания или зачисления.
    pub account_id: Option<String>,
    /// Категория вместе с её подкатегориями.
    pub category_id: Option<String>,
    /// Типы операций; пусто — все.
    pub types: Vec<String>,
    /// Текст в получателе или комментарии, либо сумма («2340» или «2 340,50»).
    pub search: Option<String>,
    /// Точные исходные платежи. Пустой список не выбирает ни одной строки.
    pub payment_ids: Option<Vec<String>>,
    /// Операции поездки или события.
    pub event_id: Option<String>,
    /// Операции с тегом.
    pub tag_id: Option<String>,
    /// Операции, добавленные одним импортом.
    pub import_id: Option<String>,
    /// Получатель целиком, без учёта регистра и пробелов по краям (похожие операции).
    pub payee: Option<String>,
    /// Ключ строки отчёта сравнения. Пустой ключ включает операции без получателя.
    pub compare_payee: Option<String>,
    /// Расшифровка строки «без подкатегории» в сравнении периодов.
    pub compare_category: Option<String>,
    /// Р3: готовые фильтры, все вместе: «uncategorized» — в «Прочих расходах» или «Прочих доходах»,
    /// «recurring» — получатель встречался в трёх и больше разных месяцах,
    /// «note» — с комментарием, «foreign» — по счёту не в основной валюте.
    pub quick: Vec<String>,
    /// Тип и даты отбора как в итогах: возврат относится к расходам на дату учёта,
    /// распределённый расход попадает в список, если подходит хотя бы одна часть.
    /// В результате остаётся исходная операция с исходной суммой и датой.
    pub counted: bool,
    /// В режиме отчёта включаем только эти даты учёта внутри интервала.
    /// Например, цель по привычке может пропускать дни паузы.
    pub counted_dates: Option<Vec<String>>,
    /// Включить исходные банковские стороны при отборе по датам и счёту.
    pub bank_mode: bool,
    /// Точная «Ваша категория» соответствующей стороны выписки, включая пустую.
    /// Вне режима банка фильтр по-прежнему использует только category_id.
    pub bank_category: Option<String>,
    /// Расшифровка факта конкретного бюджета, с его валютой и исключениями.
    pub budget_month: Option<String>,
    /// Р3 «Крупные»: сумма не меньше этой, в минимальных единицах основной валюты.
    /// Валютные операции сравниваются по курсу на конец отбора; без курса не попадают.
    pub min_amount: Option<i64>,
    /// Р5 «Та же сумма»: ровно эта сумма (без знака) в минимальных единицах счёта
    /// и, если задано, в этой валюте счёта.
    pub amount: Option<i64>,
    pub currency: Option<String>,
    /// Порядок списка (Г8): «date», «amount», «category», «account», «payee»
    /// с «:asc» или «:desc». Пусто или незнакомое — новые сверху. Выгрузки идут по дате.
    pub sort: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Filter {
    fn counted_dates_json(&self) -> Option<String> {
        self.counted_dates
            .as_ref()
            .filter(|_| self.counted && !self.bank_mode)
            .map(|dates| serde_json::json!(dates).to_string())
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub items: Vec<Txn>,
    pub total: i64,
}

const SELECT: &str =
    "SELECT t.id, t.type, t.date, t.account_id, a.name, ca.symbol, ca.minor_units, t.amount,
        t.to_account_id, ta.name, ct.symbol, ct.minor_units, t.to_amount, t.category_id,
        CASE WHEN p.name IS NULL THEN c.name ELSE p.name || ' → ' || c.name END,
        t.payee, t.note, t.debt_id, e.id, e.name, t.split_id, t.spread_months,
        (SELECT group_concat(name, char(31)) FROM
            (SELECT g.name FROM transaction_tags tt JOIN tags g ON g.id = tt.tag_id
             WHERE tt.transaction_id = t.id ORDER BY g.name)),
        t.refund, t.refund_of, t.count_date, a.currency_code,
        t.spending_excluded AND t.refund_of IS NULL,
        t.id IN (SELECT id FROM spending_excluded_transactions),
        CASE WHEN t.type = 'transfer' THEN coalesce(o.included, 1)
             ELSE t.id NOT IN (SELECT id FROM analytics_excluded_transactions) END,
        o.included, dest_rule.included, t.unpaired_own_transfer
 FROM transactions t
 JOIN accounts a ON a.id = t.account_id
 JOIN currencies ca ON ca.code = a.currency_code
 LEFT JOIN accounts ta ON ta.id = t.to_account_id
 LEFT JOIN currencies ct ON ct.code = ta.currency_code
 LEFT JOIN categories c ON c.id = t.category_id
 LEFT JOIN categories p ON p.id = c.parent_id
 LEFT JOIN events e ON e.id = CASE WHEN t.refund_of IS NULL THEN t.event_id
                     ELSE (SELECT event_id FROM transactions WHERE id = t.refund_of) END
 LEFT JOIN operation_inclusion o ON o.transaction_id=CASE WHEN t.split_id IS NULL THEN t.id
     ELSE (SELECT min(part.id) FROM transactions part WHERE part.split_id=t.split_id) END
     AND o.account_id=t.account_id
 LEFT JOIN operation_inclusion dest_rule ON dest_rule.transaction_id=t.id AND dest_rule.account_id=t.to_account_id";

fn map(r: &rusqlite::Row) -> rusqlite::Result<Txn> {
    Ok(Txn {
        id: r.get(0)?,
        kind: r.get(1)?,
        date: r.get(2)?,
        account_id: r.get(3)?,
        account_name: r.get(4)?,
        currency_symbol: r.get(5)?,
        minor_units: r.get(6)?,
        amount: r.get(7)?,
        to_account_id: r.get(8)?,
        to_account_name: r.get(9)?,
        to_currency_symbol: r.get(10)?,
        to_minor_units: r.get(11)?,
        to_amount: r.get(12)?,
        category_id: r.get(13)?,
        category_name: r.get(14)?,
        payee: r.get(15)?,
        note: r.get(16)?,
        debt_id: r.get(17)?,
        event_id: r.get(18)?,
        event_name: r.get(19)?,
        split_id: r.get(20)?,
        spread_months: r.get(21)?,
        tags: r
            .get::<_, Option<String>>(22)?
            .map(|s| s.split('\u{1f}').map(str::to_string).collect())
            .unwrap_or_default(),
        refund: r.get(23)?,
        refund_of: r.get(24)?,
        count_date: r.get(25)?,
        currency_code: r.get(26)?,
        spending_excluded: r.get(27)?,
        spending_excluded_effective: r.get(28)?,
        effective_included: r.get(29)?,
        inclusion_override: r.get(30)?,
        to_inclusion_override: r.get(31)?,
        unpaired_own_transfer: r.get(32)?,
        counted_share: None,
        bank_legs: None,
    })
}

pub fn get(conn: &Connection, id: &str) -> Result<Txn> {
    conn.query_row(&format!("{SELECT} WHERE t.id = ?1"), [id], map)
        .optional()?
        .ok_or(Error::NotFound("операция"))
}

const CLEARED: &str = "t.status = 'cleared'";
const JOURNAL_EVENT: &str = "CASE WHEN t.refund_of IS NULL THEN t.event_id
    ELSE (SELECT event_id FROM transactions WHERE id = t.refund_of) END";

/// Условие WHERE и его параметры для фильтра.
pub(crate) fn where_clause(conn: &Connection, f: &Filter) -> Result<(String, Vec<Value>)> {
    let mut wh = vec![CLEARED.to_string()];
    let counted = f.counted && !f.bank_mode;
    if counted {
        wh.push("t.id NOT IN (SELECT id FROM analytics_excluded_transactions)".into());
    }
    if counted && f.budget_month.is_some() {
        wh.push(format!("{JOURNAL_EVENT} IS NULL"));
        wh.push(crate::budgets::ACCOUNT_SCOPE.to_string());
    }
    let mut args: Vec<Value> = Vec::new();
    let mut arg = |v: Value| {
        args.push(v);
        format!("?{}", args.len())
    };
    if let Some(ids) = &f.payment_ids {
        let p = arg(serde_json::json!(ids).to_string().into());
        wh.push(format!("t.id IN (SELECT value FROM json_each({p}))"));
    }
    let (ty, dt) = if counted {
        (
            "(CASE WHEN t.unpaired_own_transfer = 1 THEN 'transfer' WHEN t.refund = 1 THEN 'expense' ELSE t.type END)",
            "(CASE WHEN t.refund = 1 THEN COALESCE(t.count_date, t.date) ELSE t.date END)",
        )
    } else {
        (
            "(CASE WHEN t.unpaired_own_transfer = 1 THEN 'transfer' ELSE t.type END)",
            "t.date",
        )
    };
    let mut date_bounds: Vec<_> = [(">=", &f.date_from), ("<=", &f.date_to)]
        .into_iter()
        .filter_map(|(op, date)| date.as_ref().map(|date| (op, arg(date.clone().into()))))
        .collect();
    if let Some(dates) = f.counted_dates_json() {
        let param = arg(dates.into());
        date_bounds.push(("IN", format!("(SELECT value FROM json_each({param}))")));
    }
    if f.bank_mode
        && (!date_bounds.is_empty() || f.account_id.is_some() || f.bank_category.is_some())
    {
        // Видны и обычные операции, и обе реальные стороны выписки, даже
        // когда даты списания и зачисления одного перевода различаются.
        let mut ledger_scope = Vec::new();
        let mut bank_scope = Vec::new();
        for (op, p) in &date_bounds {
            ledger_scope.push(format!("t.date {op} {p}"));
            bank_scope.push(format!("b.bank_date {op} {p}"));
        }
        if let Some(account) = &f.account_id {
            let p = arg(account.clone().into());
            ledger_scope.push(format!("(t.account_id = {p} OR t.to_account_id = {p})"));
            bank_scope.push(format!("b.account_id = {p}"));
        }
        if let Some(category) = &f.bank_category {
            // Счёт, дата и категория должны совпасть у одной и той же стороны.
            // Сохраняем видимость исключённых операций и ручных отметок.
            bank_scope.push(format!("b.category = {}", arg(category.clone().into())));
            wh.push(format!(
                "{} IN (SELECT b.transaction_id FROM bank_analytics_legs b WHERE {})",
                crate::bank_analytics::ANCHOR,
                bank_scope.join(" AND ")
            ));
        } else {
            wh.push(format!(
                "(({}) OR EXISTS (SELECT 1 FROM bank_legs b WHERE b.transaction_id = {} AND {}))",
                ledger_scope.join(" AND "),
                crate::bank_analytics::ANCHOR,
                bank_scope.join(" AND ")
            ));
        }
    } else if !date_bounds.is_empty() {
        let date_filter = |column: &str| {
            date_bounds
                .iter()
                .map(|(op, param)| format!("{column} {op} {param}"))
                .collect::<Vec<_>>()
                .join(" AND ")
        };
        let original_date = date_filter(dt);
        if counted {
            let part_date = date_filter("p.date");
            // Один исходный ID может иметь несколько подходящих частей. IN
            // проверяет принадлежность без размножения строк при пагинации.
            wh.push(format!(
                "((t.spread_months IS NULL AND {original_date}) OR
                  (t.spread_months IS NOT NULL AND t.id IN (
                    SELECT p.id FROM txn_by_month p
                    WHERE p.spread_months IS NOT NULL AND {part_date}
                  )))"
            ));
        } else {
            wh.push(original_date);
        }
    }
    if let Some(a) = f.account_id.as_ref().filter(|_| !f.bank_mode) {
        let p = arg(a.clone().into());
        wh.push(format!("(t.account_id = {p} OR t.to_account_id = {p})"));
    }
    if let Some(c) = &f.category_id {
        let p = arg(c.clone().into());
        wh.push(format!("(t.category_id = {p} OR c.parent_id = {p})"));
    }
    if let Some(c) = &f.compare_category {
        wh.push(format!("t.category_id = {}", arg(c.clone().into())));
    }
    if let Some(e) = &f.event_id {
        wh.push(format!("{JOURNAL_EVENT} = {}", arg(e.clone().into())));
    }
    if let Some(p) = f.payee.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        wh.push(format!(
            "kz_lower(trim(t.payee)) = {}",
            arg(p.to_lowercase().into())
        ));
    }
    if let Some(p) = &f.compare_payee {
        wh.push(format!(
            "coalesce(trim(t.payee), '') = {}",
            arg(p.clone().into())
        ));
    }
    if let Some(i) = &f.import_id {
        wh.push(format!("t.import_id = {}", arg(i.clone().into())));
    }
    if let Some(tag) = &f.tag_id {
        // С возвратами покупок с этим тегом, как в отчёте «По тегу».
        wh.push(crate::tags::has_tag_sql(&arg(tag.clone().into())));
    }
    for q in &f.quick {
        match q.as_str() {
            // Своей категории нет — операция лежит в «Прочих» (туда же кладёт импорт).
            "uncategorized" => wh.push(
                "(c.parent_id IS NULL AND c.name IN ('Прочие расходы', 'Прочие доходы'))".into(),
            ),
            "note" => wh.push("trim(coalesce(t.note, '')) <> ''".into()),
            "recurring" => wh.push(
                "kz_lower(trim(t.payee)) IN (SELECT kz_lower(trim(r.payee)) FROM transactions r
                  WHERE r.status = 'cleared' AND trim(coalesce(r.payee, '')) <> ''
                  GROUP BY 1 HAVING count(DISTINCT substr(r.date, 1, 7)) >= 3)"
                    .into(),
            ),
            "foreign" => {
                let base = currencies::base_currency(conn)?;
                wh.push(format!("a.currency_code <> {}", arg(base.into())));
            }
            _ => {}
        }
    }
    if let Some(v) = f.amount.filter(|v| *v > 0) {
        wh.push(format!("abs(t.amount) = {}", arg(v.into())));
    }
    if let Some(cur) = f.currency.as_deref().filter(|c| !c.is_empty()) {
        wh.push(format!("a.currency_code = {}", arg(cur.to_string().into())));
    }
    if let Some(min) = f.min_amount.filter(|m| *m > 0) {
        let base = currencies::base_currency(conn)?;
        let on = f.date_to.clone().unwrap_or_else(time::today_local);
        let codes: Vec<String> = conn
            .prepare("SELECT DISTINCT currency_code FROM accounts")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut parts = Vec::new();
        for code in codes {
            // Порог переводим в валюту счёта; без курса такие операции не показываем.
            if let Some(v) = currencies::convert(conn, min, &base, &code, &on)? {
                let c = arg(code.into());
                let v = arg(v.max(1).into());
                parts.push(format!("(a.currency_code = {c} AND abs(t.amount) >= {v})"));
            }
        }
        if parts.is_empty() {
            wh.push("0".into());
        } else {
            wh.push(format!("({})", parts.join(" OR ")));
        }
    }
    if !f.types.is_empty() {
        let ps: Vec<String> = f.types.iter().map(|t| arg(t.clone().into())).collect();
        wh.push(format!("{ty} IN ({})", ps.join(", ")));
    }
    if let Some(q) = f.search.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
        let like = arg(format!("%{}%", q.to_lowercase()).into());
        let mut cond = format!("(lower(t.payee) LIKE {like} OR lower(t.note) LIKE {like}");
        // SQLite lower() понимает только латиницу, поэтому кириллицу сравниваем через Rust-функцию.
        cond.push_str(&format!(
            " OR kz_lower(t.payee) LIKE {like} OR kz_lower(t.note) LIKE {like}"
        ));
        if let Ok(v) = money::parse_amount(q, 2) {
            if v > 0 {
                // Сумма ищется в минимальных единицах счёта; для валют без копеек отдельно.
                let p2 = arg(v.into());
                let p0 = arg((v / 100).into());
                cond.push_str(&format!(
                    " OR abs(t.amount) = CASE ca.minor_units WHEN 0 THEN {p0} ELSE {p2} END OR t.to_amount = {p2}"
                ));
            }
        }
        cond.push(')');
        wh.push(cond);
    }
    register_lower(conn)?;
    Ok((wh.join(" AND "), args))
}

/// Список операций по фильтру, новые сверху.
pub fn list(conn: &Connection, f: &Filter) -> Result<Page> {
    let mut page = list_page(conn, f)?;
    if f.bank_mode {
        crate::bank_analytics::describe(conn, &mut page.items)?;
    }
    if !f.bank_mode
        && f.counted
        && (f.budget_month.is_some()
            || f.date_from.is_some()
            || f.date_to.is_some()
            || f.counted_dates.is_some())
    {
        attach_period_shares(conn, &mut page.items, f)?;
    }
    Ok(page)
}

fn period_currency(conn: &Connection, f: &Filter) -> Result<String> {
    match f.budget_month.as_deref().filter(|_| f.counted) {
        Some(month) => crate::budgets::fact_currency(conn, month),
        None => currencies::base_currency(conn),
    }
}

fn attach_period_shares(conn: &Connection, items: &mut [Txn], f: &Filter) -> Result<()> {
    let positions: std::collections::HashMap<String, usize> = items
        .iter()
        .enumerate()
        .filter(|(_, row)| row.spread_months.is_some())
        .map(|(index, row)| (row.id.clone(), index))
        .collect();
    if positions.is_empty() {
        return Ok(());
    }
    let target = period_currency(conn, f)?;
    let ids = serde_json::json!(positions.keys().collect::<Vec<_>>()).to_string();
    let mut stmt = conn.prepare(
        "SELECT id, date, amount FROM txn_by_month
         WHERE spread_months IS NOT NULL AND id IN (SELECT value FROM json_each(?1))
           AND (?2 IS NULL OR date >= ?2) AND (?3 IS NULL OR date <= ?3)
           AND (?4 IS NULL OR date IN (SELECT value FROM json_each(?4)))",
    )?;
    let mut rows = stmt.query(params![ids, f.date_from, f.date_to, f.counted_dates_json()])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let date: String = row.get(1)?;
        let amount: i64 = row.get(2)?;
        let txn = &mut items[positions[&id]];
        let share = txn.counted_share.get_or_insert_with(|| CountedShare {
            amount: 0,
            budget_amount: 0,
            budget_currency: target.clone(),
            missing_rate: false,
        });
        share.amount += amount;
        match currencies::convert(conn, amount, &txn.currency_code, &target, &date)? {
            Some(value) => {
                share.budget_amount = share
                    .budget_amount
                    .checked_add(value)
                    .ok_or_else(|| Error::InvalidAmount("слишком большая сумма долей".into()))?;
            }
            None => share.missing_rate = true,
        }
    }
    Ok(())
}

fn list_page(conn: &Connection, f: &Filter) -> Result<Page> {
    let (where_sql, args) = where_clause(conn, f)?;
    // В «Последних операциях» и при сбросе фильтров для подсчёта и границ
    // страницы достаточно проведённых строк. Справочники нужны только для
    // фактической страницы. Любое дополнительное условие идёт обычным путём.
    let source = if where_sql == CLEARED {
        "transactions t"
    } else {
        "transactions t
         JOIN accounts a ON a.id = t.account_id JOIN currencies ca ON ca.code = a.currency_code
         LEFT JOIN categories c ON c.id = t.category_id"
    };
    let total: i64 = conn.query_row(
        &format!("SELECT count(*) FROM {source} WHERE {where_sql}"),
        params_from_iter(args.iter()),
        |r| r.get(0),
    )?;
    let limit = f.limit.unwrap_or(200).clamp(1, 5000);
    let offset = f.offset.unwrap_or(0).max(0);
    let fetch = |sql: &str, args: &[Value]| -> Result<Vec<Txn>> {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(params_from_iter(args.iter()), map)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    };
    // По дате (обычный случай) части чека и так идут подряд: быстрый путь по индексу даты,
    // без окна по всей выборке. Правило страницы то же, что в page_sql.
    let by_date = match f.sort.as_deref() {
        None | Some("") | Some("date:desc") => Some("DESC"),
        Some("date:asc") => Some("ASC"),
        Some(s) => match s.split_once(':') {
            Some((by, "asc" | "desc"))
                if ["amount", "category", "account", "payee"].contains(&by) =>
            {
                None
            }
            _ => Some("DESC"),
        },
    };
    let Some(dir) = by_date else {
        let items = fetch(
            &page_sql(f.sort.as_deref(), &where_sql, limit, offset),
            &args,
        )?;
        return Ok(Page { items, total });
    };
    // Даты на границах страницы берём по индексу (date, id): позиция по дате та же.
    let date_at = |pos: i64| -> Result<Option<String>> {
        let sql = format!(
            "SELECT t.date FROM {source} WHERE {where_sql}
             ORDER BY t.date {dir}, t.id {dir} LIMIT 1 OFFSET {pos}"
        );
        Ok(conn
            .query_row(&sql, params_from_iter(args.iter()), |r| r.get(0))
            .optional()?)
    };
    let Some(first) = date_at(offset)? else {
        return Ok(Page {
            items: Vec::new(),
            total,
        });
    };
    let last = date_at(offset + limit - 1)?;
    let (before, after) = if dir == "DESC" {
        (">", "<")
    } else {
        ("<", ">")
    };
    let mut all = args.clone();
    all.push(first.clone().into());
    let pf = all.len();
    let base: i64 = if offset == 0 {
        0
    } else {
        conn.query_row(
            &format!("SELECT count(*) FROM {source} WHERE {where_sql} AND t.date {before} ?{pf}"),
            params_from_iter(all.iter()),
            |r| r.get(0),
        )?
    };
    // Все строки дней от первой до последней даты страницы, в порядке экрана: чек подряд.
    let mut range = format!("t.date {after}= ?{pf}");
    if let Some(l) = last {
        all.push(l.into());
        range.push_str(&format!(" AND t.date {before}= ?{}", all.len()));
    }
    let block = fetch(
        &format!(
            "{SELECT} WHERE {where_sql} AND {range}
             ORDER BY t.date {dir}, coalesce(t.split_id, t.id) {dir}, t.id {dir}"
        ),
        &all,
    )?;
    // Строка экрана — на странице, где она начинается.
    let mut starts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for (i, t) in block.iter().enumerate() {
        let rk = t.split_id.clone().unwrap_or_else(|| t.id.clone());
        starts.entry(rk).or_insert(base + i as i64);
    }
    let items = block
        .into_iter()
        .filter(|t| {
            let rk = t.split_id.as_ref().unwrap_or(&t.id);
            let gs = starts[rk];
            gs >= offset && gs < offset + limit
        })
        .collect();
    Ok(Page { items, total })
}

/// Страница списка по строкам экрана: разбитый чек — одна строка (Г8).
/// Чек сортируется по своей сумме, своей дате и т. д., его части всегда идут подряд
/// и не разрываются границей страницы. `limit`/`offset` считаются в операциях: на страницу
/// попадают строки, которые начинаются в [offset, offset + limit), поэтому страница может
/// быть чуть длиннее, а следующая начинается ровно с `offset + items.len()`.
/// Порядок — только из известных столбцов; при равенстве новые сверху.
fn page_sql(sort: Option<&str>, where_sql: &str, limit: i64, offset: i64) -> String {
    let (by, desc) = match sort.and_then(|s| s.split_once(':')) {
        Some((by @ ("date" | "amount" | "category" | "account" | "payee"), "asc")) => (by, false),
        Some((by @ ("date" | "amount" | "category" | "account" | "payee"), "desc")) => (by, true),
        _ => ("date", true),
    };
    let dir = if desc { "DESC" } else { "ASC" };
    // Ключ строки экрана (окно по чеку), признак «пусто — в конец» и порядок частей внутри чека.
    let (key, empty, own) = match by {
        "amount" => ("sum(t.amount)", "max(0)", "t.amount"),
        "category" => (
            "min(kz_lower(coalesce(p.name || ' → ' || c.name, c.name)))",
            "min(c.name IS NULL)",
            "kz_lower(coalesce(p.name || ' → ' || c.name, c.name))",
        ),
        "account" => ("min(kz_lower(a.name))", "max(0)", "t.id"),
        "payee" => (
            "min(kz_lower(trim(t.payee)))",
            "min(coalesce(trim(t.payee), '') = '')",
            "t.id",
        ),
        _ => ("max(t.date)", "max(0)", "t.id"),
    };
    let tail = if by == "date" && !desc {
        "gd ASC, rk ASC, ow ASC, id ASC"
    } else {
        "gd DESC, rk DESC, ow DESC, id DESC"
    };
    let from = &SELECT[SELECT.find("\n FROM transactions t").unwrap_or(0)..];
    format!(
        "WITH pg_g AS (
            SELECT t.id AS id, coalesce(t.split_id, t.id) AS rk,
                   {key} OVER w AS gk, {empty} OVER w AS ge, max(t.date) OVER w AS gd, {own} AS ow
            {from} WHERE {where_sql} WINDOW w AS (PARTITION BY coalesce(t.split_id, t.id))),
         pg_o AS (SELECT id, rk, ow, row_number() OVER (ORDER BY ge, gk {dir}, {tail}) - 1 AS pos FROM pg_g),
         pg_s AS (SELECT id, pos, min(pos) OVER (PARTITION BY rk) AS gs FROM pg_o)
         {SELECT} JOIN pg_s ON pg_s.id = t.id
         WHERE pg_s.gs >= {offset} AND pg_s.gs < {end}
         ORDER BY pg_s.pos",
        end = offset + limit
    )
}

/// Все операции по фильтру одним запросом, новые сверху (выгрузки).
/// `limit` и `offset` фильтра не учитываются.
pub fn list_all(conn: &Connection, f: &Filter) -> Result<Vec<Txn>> {
    let (where_sql, args) = where_clause(conn, f)?;
    let mut stmt = conn.prepare(&format!(
        "{SELECT} WHERE {where_sql} ORDER BY t.date DESC, t.id DESC"
    ))?;
    let items = stmt
        .query_map(params_from_iter(args.iter()), map)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(items)
}

/// Итог по выделенным или найденным операциям в основной валюте
/// (по курсу на дату операции). Переводы и корректировки входят только в счётчик.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sums {
    /// Сальдо по датам учёта для всей выборки, независимо от размера страницы.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily: Option<std::collections::BTreeMap<String, DailyNet>>,
    pub base_currency: String,
    pub count: i64,
    pub expense: i64,
    pub income: i64,
    /// Доходы − расходы.
    pub total: i64,
    /// Валюты без курса: такие операции в суммы не вошли.
    pub missing_rates: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyNet {
    pub total: i64,
    /// Расходы за вычетом возвратов, независимо от доходов в тот же день.
    pub expense: i64,
    pub missing_rate: bool,
}

impl Sums {
    pub(crate) fn record_day(
        &mut self,
        date: &str,
        expense: bool,
        value: Option<i64>,
    ) -> Result<()> {
        let Some(days) = &mut self.daily else {
            return Ok(());
        };
        let day = days.entry(date.into()).or_default();
        if let Some(value) = value {
            day.total = if expense {
                day.expense = day.expense.checked_add(value).ok_or_else(sum_overflow)?;
                day.total.checked_sub(value)
            } else {
                day.total.checked_add(value)
            }
            .ok_or_else(sum_overflow)?;
        } else {
            day.missing_rate = true;
        }
        Ok(())
    }
}

/// Для сравнения режимов сохраняем вклад исходной операции уже после пересчёта
/// валюты. Одной операции могут принадлежать несколько долей или две стороны.
#[derive(Default)]
pub(crate) struct Contribution {
    pub income: i64,
    pub expense: i64,
    pub missing_rate: bool,
}

pub(crate) type Contributions = std::collections::HashMap<String, Contribution>;

type SumRow = (String, String, i64, String, Option<String>);

fn add_rows(
    conn: &Connection,
    out: &mut Sums,
    rows: impl IntoIterator<Item = rusqlite::Result<SumRow>>,
    mut contributions: Option<&mut Contributions>,
) -> Result<i64> {
    let mut count = 0;
    let mut rates = crate::currencies::PeriodRates::new(&out.base_currency);
    for row in rows {
        let (kind, date, amount, cur, id) = row?;
        count += 1;
        if !matches!(kind.as_str(), "expense" | "income") {
            continue;
        }
        let part = contributions
            .as_deref_mut()
            .zip(id)
            .map(|(m, id)| m.entry(id).or_default());
        let converted = rates.convert(conn, amount, &cur, &date)?;
        out.record_day(&date, kind == "expense", converted)?;
        match converted {
            Some(v) => {
                let expense = kind == "expense";
                let total = if expense {
                    &mut out.expense
                } else {
                    &mut out.income
                };
                *total = total.checked_add(v).ok_or_else(sum_overflow)?;
                if let Some(part) = part {
                    let value = if expense {
                        &mut part.expense
                    } else {
                        &mut part.income
                    };
                    *value = value.checked_add(v).ok_or_else(sum_overflow)?;
                }
            }
            None => {
                if !out.missing_rates.contains(&cur) {
                    out.missing_rates.push(cur);
                }
                if let Some(part) = part {
                    part.missing_rate = true;
                }
            }
        }
    }
    out.total = out
        .income
        .checked_sub(out.expense)
        .ok_or_else(sum_overflow)?;
    Ok(count)
}

fn sum_overflow() -> Error {
    Error::Validation("Итог операций превышает допустимую сумму".into())
}

fn sum_row(r: &rusqlite::Row, trace: bool) -> rusqlite::Result<SumRow> {
    let id = if trace { r.get(4)? } else { None };
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, id))
}

/// Сумма выделенных операций (Г1). Неизвестные id пропускаются.
pub fn sum_ids(conn: &Connection, ids: &[String]) -> Result<Sums> {
    let mut out = Sums {
        base_currency: crate::currencies::base_currency(conn)?,
        ..Default::default()
    };
    // Один параметр для любого размера выделения. IN не удваивает повторы;
    // набор исключений строится один раз для всего запроса.
    let selection = serde_json::to_string(ids).expect("массив строк");
    let mut stmt = conn.prepare(
        "SELECT CASE WHEN t.unpaired_own_transfer = 1 OR t.id IN (SELECT id FROM analytics_excluded_transactions) THEN 'excluded'
                     WHEN t.refund = 1 THEN 'expense' ELSE t.type END, t.date,
                CASE WHEN t.refund = 1 THEN -t.amount ELSE t.amount END, a.currency_code
         FROM transactions t JOIN accounts a ON a.id = t.account_id
         WHERE t.id IN (SELECT value FROM json_each(?1))",
    )?;
    out.count = add_rows(
        conn,
        &mut out,
        stmt.query_map([selection], |r| sum_row(r, false))?,
        None,
    )?;
    Ok(out)
}

/// Сумма всех операций, найденных фильтром (без учёта страниц).
pub fn sum_filter(conn: &Connection, f: &Filter) -> Result<Sums> {
    filtered_sums(conn, f, None, false)
}

fn filtered_sums(
    conn: &Connection,
    f: &Filter,
    contributions: Option<&mut Contributions>,
    daily: bool,
) -> Result<Sums> {
    let trace = contributions.is_some();
    let mut out = Sums {
        base_currency: period_currency(conn, f)?,
        daily: daily.then(Default::default),
        ..Default::default()
    };
    let (where_sql, mut args) = where_clause(conn, f)?;
    if f.counted {
        // Операции отбираются так же, как в списке. Их вклад в итог берётся из
        // той же раскладки, что в отчётах, с курсом на дату учёта каждой части.
        let from = args.len() + 1;
        let to = from + 1;
        let dates = to + 1;
        args.push(
            f.date_from
                .as_deref()
                .map_or(Value::Null, |d| d.to_string().into()),
        );
        args.push(
            f.date_to
                .as_deref()
                .map_or(Value::Null, |d| d.to_string().into()),
        );
        args.push(f.counted_dates_json().map_or(Value::Null, Value::Text));
        let mut stmt = conn.prepare(&format!(
            "WITH matched AS (
                 SELECT t.id FROM transactions t
                 JOIN accounts a ON a.id = t.account_id JOIN currencies ca ON ca.code = a.currency_code
                 LEFT JOIN categories c ON c.id = t.category_id WHERE {where_sql}
             )
             SELECT p.type, p.date, p.amount, a.currency_code, p.id, 0
             FROM txn_by_month p JOIN accounts a ON a.id = p.account_id
             WHERE p.id IN (SELECT id FROM matched)
               AND (?{from} IS NULL OR p.date >= ?{from})
               AND (?{to} IS NULL OR p.date <= ?{to})
               AND (?{dates} IS NULL OR p.date IN (SELECT value FROM json_each(?{dates})))
             UNION ALL SELECT 'excluded', '', 0, '', NULL, count(*) FROM matched"
        ))?;
        let mut count = 0;
        let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
            count = r.get(5)?;
            sum_row(r, trace)
        })?;
        add_rows(conn, &mut out, rows, contributions)?;
        out.count = count;
        return Ok(out);
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT CASE WHEN t.unpaired_own_transfer = 1 OR t.id IN (SELECT id FROM analytics_excluded_transactions) THEN 'excluded'
                     WHEN t.refund = 1 THEN 'expense' ELSE t.type END, t.date,
                    CASE WHEN t.refund = 1 THEN -t.amount ELSE t.amount END, a.currency_code, t.id
             FROM transactions t
         JOIN accounts a ON a.id = t.account_id JOIN currencies ca ON ca.code = a.currency_code
         LEFT JOIN categories c ON c.id = t.category_id WHERE {where_sql}"
    ))?;
    let rows = stmt.query_map(params_from_iter(args.iter()), |r| sum_row(r, trace))?;
    out.count = add_rows(conn, &mut out, rows, contributions)?;
    Ok(out)
}

/// При сравнении с оборотом у каждой своей карты учитываем только её сторону
/// перевода. Число найденных операций и обычные финансовые отчёты остаются прежними.
pub fn sum_filter_with_transfers(
    conn: &Connection,
    f: &Filter,
    include_own_transfers: bool,
) -> Result<Sums> {
    journal_sums(conn, f, include_own_transfers, false)
}

pub fn journal_sums(
    conn: &Connection,
    f: &Filter,
    include_own_transfers: bool,
    daily: bool,
) -> Result<Sums> {
    sum_with_contributions(conn, f, include_own_transfers, None, daily)
}

pub(crate) fn sum_with_contributions(
    conn: &Connection,
    f: &Filter,
    include_own_transfers: bool,
    mut contributions: Option<&mut Contributions>,
    daily: bool,
) -> Result<Sums> {
    let mut out = filtered_sums(conn, f, contributions.as_deref_mut(), daily)?;
    if !include_own_transfers || (!f.types.is_empty() && !f.types.iter().any(|t| t == "transfer")) {
        return Ok(out);
    }
    let selected = f
        .account_id
        .as_ref()
        .map(|id| serde_json::json!([id]).to_string());
    add_transfer_sums(conn, f, selected, &mut out, contributions)?;
    Ok(out)
}

/// Оборот учитывает только стороны перевода, попавшие в выборку.
pub(crate) fn add_transfer_sums(
    conn: &Connection,
    f: &Filter,
    selected: Option<String>,
    out: &mut Sums,
    contributions: Option<&mut Contributions>,
) -> Result<()> {
    let trace = contributions.is_some();
    let (where_sql, mut args) = where_clause(conn, f)?;
    let scope = args.len() + 1;
    args.push(selected.map_or(Value::Null, Value::Text));
    let mut stmt = conn.prepare(&format!(
        "WITH moves AS (
             SELECT t.id, t.type, t.date, t.account_id, t.to_account_id, t.amount, t.to_amount,
                    a.currency_code AS src_currency, dest.currency_code AS dest_currency
             FROM transactions t
             JOIN accounts a ON a.id = t.account_id JOIN currencies ca ON ca.code = a.currency_code
             LEFT JOIN accounts dest ON dest.id = t.to_account_id
             LEFT JOIN categories c ON c.id = t.category_id
             WHERE ((t.type = 'transfer' AND dest.type <> 'debt') OR
                    (t.unpaired_own_transfer = 1 AND t.id NOT IN (SELECT id FROM analytics_excluded_transactions)))
               AND t.debt_id IS NULL AND a.type <> 'debt' AND {where_sql}
         )
         SELECT CASE WHEN type='income' THEN 'income' ELSE 'expense' END, date, amount, src_currency, id FROM moves
         WHERE (?{scope} IS NULL OR account_id IN (SELECT value FROM json_each(?{scope})))
           AND NOT EXISTS (SELECT 1 FROM operation_inclusion o WHERE o.transaction_id=moves.id AND o.account_id=moves.account_id AND o.included=0)
         UNION ALL
         SELECT 'income', date, to_amount, dest_currency, id FROM moves
         WHERE type='transfer' AND (?{scope} IS NULL OR to_account_id IN (SELECT value FROM json_each(?{scope})))
           AND NOT EXISTS (SELECT 1 FROM operation_inclusion o WHERE o.transaction_id=moves.id AND o.account_id=moves.to_account_id AND o.included=0)"
    ))?;
    // Один перевод даёт до двух сумм, но уже входит в count как одна запись.
    add_rows(
        conn,
        out,
        stmt.query_map(params_from_iter(args.iter()), |r| sum_row(r, trace))?,
        contributions,
    )?;
    Ok(())
}

/// Функция `kz_lower` для поиска без учёта регистра по-русски.
pub(crate) fn register_lower(conn: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    conn.create_scalar_function(
        "kz_lower",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|s| s.to_lowercase())),
    )?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeHint {
    pub payee: String,
    pub category_id: Option<String>,
    pub account_id: String,
}

/// Подсказки получателей по началу или части имени: категория и счёт
/// берутся из последней операции с этим получателем.
pub fn payee_hints(
    conn: &Connection,
    kind: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<PayeeHint>> {
    register_lower(conn)?;
    let q = query.trim().to_lowercase();
    let mut stmt = conn.prepare(
        "SELECT t.payee, t.category_id, t.account_id FROM transactions t
         WHERE t.unpaired_own_transfer = 0 AND t.payee IS NOT NULL AND t.type = ?1 AND kz_lower(t.payee) LIKE ?2
           AND t.date = (SELECT max(t2.date) FROM transactions t2 WHERE t2.payee = t.payee AND t2.type = ?1 AND t2.unpaired_own_transfer = 0)
         GROUP BY t.payee
         ORDER BY kz_lower(t.payee) LIKE ?3 DESC,
                  (SELECT count(*) FROM transactions t3 WHERE t3.payee = t.payee) DESC, t.payee
         LIMIT ?4",
    )?;
    let rows = stmt.query_map(
        params![kind, format!("%{q}%"), format!("{q}%"), limit as i64],
        |r| {
            Ok(PayeeHint {
                payee: r.get(0)?,
                category_id: r.get(1)?,
                account_id: r.get(2)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Defaults {
    pub account_id: Option<String>,
    pub category_id: Option<String>,
    pub to_account_id: Option<String>,
}

/// Последние использованные счёт и категория для типа операции (быстрый ввод).
pub fn defaults(conn: &Connection, kind: &str) -> Result<Defaults> {
    Ok(conn
        .query_row(
            "SELECT t.account_id, t.category_id, t.to_account_id FROM transactions t
             JOIN accounts a ON a.id = t.account_id
             WHERE t.type = ?1 AND t.unpaired_own_transfer = 0 AND a.archived_at IS NULL AND a.type <> 'debt'
             ORDER BY t.created_at DESC, t.rowid DESC LIMIT 1",
            [kind],
            |r| {
                Ok(Defaults {
                    account_id: r.get(0)?,
                    category_id: r.get(1)?,
                    to_account_id: r.get(2)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::tests::input as acc;
    use crate::storage::Storage;

    struct Fx {
        db: Storage,
        card: String,
        cash: String,
        usd: String,
        food: String,
        cafe: String,
        lunch: String,
        salary: String,
    }

    fn cat(c: &Connection, name: &str) -> String {
        c.query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| {
            r.get(0)
        })
        .unwrap()
    }

    fn fx() -> Fx {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        categories::seed_defaults(c).unwrap();
        Fx {
            card: accounts::create(c, &acc("Карта", "debit", "RUB", 10_000_000)).unwrap(),
            cash: accounts::create(c, &acc("Наличные", "cash", "RUB", 0)).unwrap(),
            usd: accounts::create(c, &acc("Вклад USD", "savings", "USD", 0)).unwrap(),
            food: cat(c, "Питание"),
            cafe: cat(c, "Общепит"),
            lunch: cat(c, "Обеды"),
            salary: cat(c, "Заработная плата"),
            db,
        }
    }

    fn txn(kind: &str, date: &str, account: &str, amount: i64, category: Option<&str>) -> TxnInput {
        TxnInput {
            kind: kind.into(),
            date: date.into(),
            account_id: account.into(),
            amount,
            category_id: category.map(Into::into),
            to_account_id: None,
            to_amount: None,
            payee: None,
            note: None,
        }
    }

    fn transfer(from: &str, to: &str, amount: i64, to_amount: Option<i64>) -> TxnInput {
        TxnInput {
            to_account_id: Some(to.into()),
            to_amount,
            ..txn("transfer", "2026-10-20", from, amount, None)
        }
    }

    fn trip(c: &Connection) -> String {
        crate::events::create(
            c,
            &crate::events::EventInput {
                name: "Поездка".into(),
                start_date: "2026-10-20".into(),
                end_date: "2026-10-25".into(),
                budget: None,
                note: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn operation_inclusion_is_shared_without_rewriting_statement_or_balances() {
        use crate::{bank_analytics as bank, bank_inclusion, refunds};
        let mut f = fx();
        let c = f.db.conn_mut();
        let buy = create(
            c,
            &txn("expense", "2026-10-20", &f.card, 2400, Some(&f.lunch)),
        )
        .unwrap();
        let salary = create(
            c,
            &txn("income", "2026-10-20", &f.card, 7800, Some(&f.salary)),
        )
        .unwrap();
        let refund = refunds::create(
            c,
            &refunds::RefundInput {
                of: buy.clone(),
                date: "2026-11-01".into(),
                account_id: None,
                amount: 450,
                in_purchase_month: true,
                note: None,
            },
        )
        .unwrap();
        let statement = bank::BankLeg {
            account_id: f.card.clone(),
            date: "2026-10-20".into(),
            signed_amount: -2400,
            category: "Покупки".into(),
            in_analytics: Some(false),
            source_stamp: None,
        };
        for batch in ["first", "second"] {
            c.execute("INSERT INTO import_batches(id,created_at,origin,file_name) VALUES (?1,'2026-12-02','manual','пример.csv')",[batch]).unwrap();
        }
        bank::save_leg(c, &buy, &statement, "first").unwrap();
        categories::set_spending_excluded(c, &f.food, true).unwrap();
        // Исключается категория или та же операция старого формата.
        set_spending_excluded(c, &buy, true).unwrap();
        let any = Filter::default();
        let check = |c: &Connection, income, expense, bank_income, bank_expense| {
            let regular = sum_filter(c, &any).unwrap();
            let period = sum_filter(
                c,
                &Filter {
                    counted: true,
                    ..Filter::default()
                },
            )
            .unwrap();
            let bank = bank::sums(c, &any, false).unwrap();
            assert_eq!(
                (regular.count, regular.income, regular.expense),
                (3, income, expense)
            );
            assert_eq!((period.income, period.expense), (income, expense));
            assert_eq!(
                (bank.sums.count, bank.sums.income, bank.sums.expense),
                (3, bank_income, bank_expense)
            );
            assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 10_005_850);
        };
        check(c, 7800, 0, 0, 0);
        bank_inclusion::set(c, &buy, None, Some(true)).unwrap();
        bank_inclusion::set(c, &salary, None, Some(true)).unwrap();
        check(c, 7800, 1950, 7800, 1950);
        let mut undo = crate::undo::Journal::default();
        undo.record(c, "Ручной выбор", |conn| {
            bank_inclusion::set(conn, &salary, None, Some(false))
        })
        .unwrap();
        check(c, 0, 1950, 0, 1950);
        undo.undo(c).unwrap();
        check(c, 7800, 1950, 7800, 1950);
        undo.redo(c).unwrap();
        bank_inclusion::set(c, &refund, None, Some(false)).unwrap();
        check(c, 0, 2400, 0, 2400);
        bank_inclusion::set(c, &buy, None, Some(false)).unwrap();
        bank_inclusion::set(c, &refund, None, Some(true)).unwrap();
        check(c, 0, 0, 0, 0);
        bank::save_leg(
            c,
            &buy,
            &bank::BankLeg {
                in_analytics: Some(true),
                ..statement
            },
            "second",
        )
        .unwrap();
        check(c, 0, 0, 0, 0);
        bank_inclusion::set(c, &buy, None, None).unwrap();
        bank_inclusion::set(c, &salary, None, None).unwrap();
        check(c, 7800, 0, 0, 1950);
        assert_eq!(get(c, &refund).unwrap().date, "2026-11-01");
        assert_eq!(get(c, &buy).unwrap().inclusion_override, None);
    }

    #[test]
    fn operation_inclusion_one_sided_statement_turns_on_missing_side_only_when_requested() {
        use crate::{bank_analytics as bank, bank_inclusion};
        let mut f = fx();
        let c = f.db.conn_mut();
        let id = create(c, &transfer(&f.card, &f.cash, 620, None)).unwrap();
        c.execute("INSERT INTO import_batches(id,created_at,origin,file_name) VALUES ('one','2026-10-20','manual','учебная.csv')",[]).unwrap();
        let debit = bank::BankLeg {
            account_id: f.card.clone(),
            date: "2026-10-21".into(),
            signed_amount: -620,
            category: "Переводы".into(),
            in_analytics: Some(true),
            source_stamp: None,
        };
        bank::save_leg(c, &id, &debit, "one").unwrap();
        let destination = Filter {
            account_id: Some(f.cash.clone()),
            bank_mode: true,
            date_from: Some("2026-10-20".into()),
            date_to: Some("2026-10-20".into()),
            ..Default::default()
        };
        let check = |c: &Connection, expected| {
            let page = list(c, &destination).unwrap();
            assert_eq!(page.total, 1);
            let sides = page.items[0].bank_legs.as_ref().unwrap();
            assert_eq!(sides.len(), 2);
            let credit = sides
                .iter()
                .find(|leg| leg.leg.account_id == f.cash)
                .unwrap();
            assert!(credit.is_manual);
            assert_eq!(credit.effective_included, expected != 0);
            let totals = bank::sums(c, &destination, true).unwrap();
            assert_eq!(
                (totals.source_rows, totals.sums.income, totals.sums.expense),
                (0, expected, 0)
            );
            assert_eq!(bank::sums(c, &destination, false).unwrap().sums.income, 0);
            let all = bank::sums(c, &Filter::default(), true).unwrap();
            assert_eq!(
                (all.source_rows, all.sums.income, all.sums.expense),
                (1, expected, 620)
            );
        };
        check(c, 0);
        bank_inclusion::set(c, &id, Some(&f.cash), Some(true)).unwrap();
        check(c, 620);
        bank_inclusion::set(c, &id, Some(&f.cash), None).unwrap();
        check(c, 0);

        let mut input = txn("expense", "2026-10-21", &f.card, 500, Some(&f.food));
        let purchase = create(c, &input).unwrap();
        bank::save_leg(
            c,
            &purchase,
            &bank::BankLeg {
                signed_amount: -500,
                category: "Еда".into(),
                ..debit
            },
            "one",
        )
        .unwrap();
        bank_inclusion::set(c, &purchase, None, Some(true)).unwrap();
        input.account_id = f.cash;
        update(c, &purchase, &input).unwrap();
        let moved = bank::sums(
            c,
            &Filter {
                payment_ids: Some(vec![purchase]),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        assert_eq!(
            (moved.source_rows, moved.manual_rows, moved.sums.expense),
            (1, 0, 500)
        );
    }

    #[test]
    fn operation_inclusion_follows_manual_account_edit_and_undo() {
        let mut f = fx();
        let c = f.db.conn_mut();
        let mut purchase = txn("expense", "2026-10-20", &f.card, 1900, Some(&f.food));
        let id = create(c, &purchase).unwrap();
        crate::bank_inclusion::set(c, &id, None, Some(false)).unwrap();
        let check = |c: &Connection, account: &str| {
            let row = get(c, &id).unwrap();
            assert_eq!(row.account_id, account);
            assert_eq!(row.inclusion_override, Some(false));
            assert_eq!(sum_filter(c, &Filter::default()).unwrap().expense, 0);
        };
        let mut undo = crate::undo::Journal::default();
        purchase.account_id = f.cash.clone();
        undo.record(c, "Исправлен счёт", |conn| {
            update(conn, &id, &purchase)
        })
        .unwrap();
        check(c, &f.cash);
        undo.undo(c).unwrap();
        check(c, &f.card);
        undo.redo(c).unwrap();
        check(c, &f.cash);
        // Старая сторона больше не влияет на ручную запись.
        assert!(crate::bank_inclusion::set(c, &id, Some(&f.card), Some(true)).is_err());
    }

    #[test]
    fn operation_inclusion_swaps_both_sides_atomically() {
        let mut f = fx();
        let c = f.db.conn_mut();
        let original = transfer(&f.card, &f.cash, 900, None);
        let reversed = transfer(&f.cash, &f.card, 900, None);
        let id = create(c, &original).unwrap();
        crate::bank_inclusion::set(c, &id, Some(&f.card), Some(false)).unwrap();
        crate::bank_inclusion::set(c, &id, Some(&f.cash), Some(true)).unwrap();
        let check = |c: &Connection, first: &str| {
            let row = get(c, &id).unwrap();
            assert_eq!(row.account_id, first);
            assert_eq!(row.inclusion_override, Some(false));
            assert_eq!(row.to_inclusion_override, Some(true));
            let sums = sum_filter_with_transfers(c, &Filter::default(), true).unwrap();
            assert_eq!((sums.income, sums.expense), (900, 0));
        };
        check(c, &f.card);
        update(c, &id, &reversed).unwrap();
        check(c, &f.cash);
        c.execute_batch("CREATE TEMP TRIGGER fail_second BEFORE INSERT ON operation_inclusion
            WHEN EXISTS (SELECT 1 FROM operation_inclusion) BEGIN SELECT RAISE(ABORT,'учебный отказ'); END").unwrap();
        assert!(update(c, &id, &original).is_err());
        check(c, &f.cash);
        assert_eq!(accounts::balance(c, &f.cash, None).unwrap(), -900);
    }

    #[test]
    fn operation_inclusion_scopes_transfer_sides_and_rolls_back_group_on_failure() {
        use crate::{bank_analytics, bank_inclusion};
        let mut f = fx();
        let c = f.db.conn_mut();
        let id = create(c, &transfer(&f.card, &f.cash, 900, None)).unwrap();
        let check = |c: &Connection, inc, exp, bank_inc, bank_exp| {
            for transfers in [true, false] {
                let normal = sum_filter_with_transfers(c, &Filter::default(), transfers).unwrap();
                let bank = bank_analytics::sums(c, &Filter::default(), transfers).unwrap();
                assert_eq!(
                    (normal.count, normal.income, normal.expense),
                    if transfers { (1, inc, exp) } else { (1, 0, 0) }
                );
                assert_eq!(
                    (bank.sums.count, bank.sums.income, bank.sums.expense),
                    if transfers {
                        (1, bank_inc, bank_exp)
                    } else {
                        (1, 0, 0)
                    }
                );
            }
            assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 9_999_100);
            assert_eq!(accounts::balance(c, &f.cash, None).unwrap(), 900);
        };
        check(c, 900, 900, 0, 0);
        bank_inclusion::set(c, &id, None, Some(true)).unwrap();
        bank_inclusion::set(c, &id, Some(&f.card), Some(false)).unwrap();
        check(c, 900, 0, 900, 0);
        assert!(bank_inclusion::set(c, &id, Some(&f.usd), Some(false)).is_err());
        assert!(bank_inclusion::set(c, "удалённая операция", None, Some(false)).is_err());
        let row = get(c, &id).unwrap();
        assert!(!row.effective_included);
        assert_eq!(row.to_inclusion_override, Some(true));
        bank_inclusion::set(c, &id, None, None).unwrap();
        // Ошибка на второй стороне не должна оставить изменение первой.
        c.execute_batch("CREATE TEMP TRIGGER fail_second BEFORE INSERT ON operation_inclusion
            WHEN EXISTS (SELECT 1 FROM operation_inclusion) BEGIN SELECT RAISE(ABORT,'учебный отказ'); END").unwrap();
        assert!(bank_inclusion::set(c, &id, None, Some(false)).is_err());
        check(c, 900, 900, 0, 0);
        assert_eq!(get(c, &id).unwrap().inclusion_override, None);
        assert_eq!(get(c, &id).unwrap().to_inclusion_override, None);
    }

    #[test]
    fn turnover_preserves_rows_and_counts_only_the_selected_cards_side() {
        let f = fx();
        let c = f.db.conn();
        create(
            c,
            &txn("income", "2026-10-20", &f.card, 11_000, Some(&f.salary)),
        )
        .unwrap();
        create(
            c,
            &txn("expense", "2026-10-20", &f.cash, 2_000, Some(&f.food)),
        )
        .unwrap();
        create(c, &transfer(&f.card, &f.cash, 8_000, None)).unwrap();
        create(c, &transfer(&f.cash, &f.card, 3_000, None)).unwrap();
        let excluded = create(
            c,
            &txn("expense", "2026-10-20", &f.card, 300, Some(&f.food)),
        )
        .unwrap();
        set_spending_excluded(c, &excluded, true).unwrap();
        for counted in [false, true] {
            let filter = Filter {
                date_from: Some("2026-10-01".into()),
                date_to: Some("2026-10-31".into()),
                counted,
                ..Default::default()
            };
            let sum = |filter: &Filter, include| {
                let s = sum_filter_with_transfers(c, filter, include).unwrap();
                assert_eq!(s.count, list(c, filter).unwrap().total);
                (s.income, s.expense, s.total)
            };
            assert_eq!(sum(&filter, false), (11_000, 2_000, 9_000));
            assert_eq!(sum(&filter, true), (22_000, 13_000, 9_000));
            let card = Filter {
                account_id: Some(f.card.clone()),
                ..filter.clone()
            };
            assert_eq!(sum(&card, true), (14_000, 8_000, 6_000));
            let cash = Filter {
                account_id: Some(f.cash.clone()),
                ..filter.clone()
            };
            assert_eq!(sum(&cash, true), (8_000, 5_000, 3_000));
            let expenses = Filter {
                types: vec!["expense".into()],
                ..filter
            };
            assert_eq!(sum(&expenses, true), sum(&expenses, false));
        }
    }

    #[test]
    fn one_known_transfer_side_changes_cash_and_optional_turnover() {
        let f = fx();
        let c = f.db.conn();
        let raw = Filter::default();
        let input = txn("expense", "2026-10-20", &f.card, 4200, Some(&f.food));
        let id = create(c, &input).unwrap();
        let other = create(
            c,
            &txn("income", "2026-10-20", &f.usd, 100, Some(&f.salary)),
        )
        .unwrap();
        let balance = accounts::balance(c, &f.card, None).unwrap();
        set_unpaired_own_transfer(c, &id, true).unwrap();
        set_unpaired_own_transfer(c, &other, true).unwrap();
        let period = Filter {
            counted: true,
            types: vec!["transfer".into()],
            ..Default::default()
        };
        for filter in [&raw, &period] {
            let sums = sum_filter(c, filter).unwrap();
            assert_eq!((sums.count, sums.income, sums.expense), (2, 0, 0));
            assert_eq!(list(c, filter).unwrap().total, 2);
            assert_eq!(
                sum_filter_with_transfers(c, filter, true)
                    .unwrap()
                    .missing_rates,
                ["USD"]
            );
        }
        assert_eq!(sum_ids(c, &[id.clone(), other]).unwrap().expense, 0);
        currencies::set_rate(c, "2026-10-20", "USD", "RUB", "90").unwrap();
        let turnover = sum_filter_with_transfers(c, &period, true).unwrap();
        assert_eq!((turnover.income, turnover.expense), (9000, 4200));
        let scoped = Filter {
            account_id: Some(f.card.clone()),
            ..Default::default()
        };
        let turnover = sum_filter_with_transfers(c, &scoped, true).unwrap();
        assert_eq!((turnover.income, turnover.expense), (0, 4200));
        set_spending_excluded(c, &id, true).unwrap();
        for filter in [&raw, &period] {
            assert_eq!(
                sum_filter_with_transfers(c, filter, true).unwrap().expense,
                0
            );
        }
        set_spending_excluded(c, &id, false).unwrap();

        assert!(set_spread(c, &id, Some(2)).is_err());
        let event = trip(c);
        assert!(!crate::events::candidates(c, &event).unwrap().contains(&id));
        set_unpaired_own_transfer(c, &id, false).unwrap();
        assert_eq!(accounts::balance(c, &f.card, None).unwrap(), balance);
        assert_eq!(sum_filter(c, &raw).unwrap().expense, 4200);
        assert!(crate::events::candidates(c, &event).unwrap().contains(&id));
        set_unpaired_own_transfer(c, &id, true).unwrap();
        update(c, &id, &transfer(&f.card, &f.cash, 4200, None)).unwrap();
        assert!(!get(c, &id).unwrap().unpaired_own_transfer);
        assert_eq!(accounts::balance(c, &f.cash, None).unwrap(), 4200);
    }

    #[test]
    fn turnover_converts_each_transfer_leg_in_its_own_currency() {
        let f = fx();
        let c = f.db.conn();
        create(c, &transfer(&f.card, &f.usd, 900_000, Some(10_000))).unwrap();
        let all = Filter::default();
        let rub = Filter {
            account_id: Some(f.card.clone()),
            ..Default::default()
        };
        let usd = Filter {
            account_id: Some(f.usd.clone()),
            ..Default::default()
        };
        let sum = |filter: &Filter| sum_filter_with_transfers(c, filter, true).unwrap();
        assert!(sum(&rub).missing_rates.is_empty());
        assert_eq!(sum(&usd).missing_rates, ["USD"]);
        currencies::set_rate(c, "2026-10-20", "USD", "RUB", "95").unwrap();
        assert_eq!((sum(&all).income, sum(&all).expense), (950_000, 900_000));
        assert_eq!((sum(&usd).income, sum(&usd).expense), (950_000, 0));
        assert_eq!((sum(&rub).income, sum(&rub).expense), (0, 900_000));
    }

    #[test]
    fn spending_exclusions_keep_cash_and_journal_rows_and_follow_refunds() {
        let mut f = fx();
        let c = f.db.conn_mut();
        let move_id = create(c, &transfer(&f.card, &f.cash, 3_500_000, None)).unwrap();
        let buy = create(
            c,
            &txn("expense", "2026-10-20", &f.cash, 62_400, Some(&f.lunch)),
        )
        .unwrap();
        set_spending_excluded(c, &buy, true).unwrap();
        let refund = crate::refunds::create(
            c,
            &crate::refunds::RefundInput {
                of: buy.clone(),
                date: "2026-11-01".into(),
                account_id: None,
                amount: 20_000,
                in_purchase_month: true,
                note: None,
            },
        )
        .unwrap();
        assert!(get(c, &refund).unwrap().spending_excluded_effective);
        set_spending_excluded(c, &buy, false).unwrap();
        let raw = Filter::default();
        let period = Filter {
            counted: true,
            types: vec!["expense".into()],
            ..Default::default()
        };
        let ids = [buy.clone(), refund.clone(), move_id.clone()];
        let verify = |c: &Connection, expense: i64, counted: i64| {
            let sums = sum_filter(c, &raw).unwrap();
            assert_eq!((sums.count, sums.income, sums.expense), (3, 0, expense));
            assert_eq!(list(c, &raw).unwrap().items.len(), 3);
            assert_eq!(list(c, &period).unwrap().total, counted);
            assert_eq!(sum_filter(c, &period).unwrap().expense, expense);
            assert_eq!(sum_ids(c, &ids).unwrap().expense, expense);
            assert_eq!(
                crate::reports::period_summary(c, "2026-10-01", "2026-10-31")
                    .unwrap()
                    .expense,
                expense
            );
            assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 6_500_000);
            assert_eq!(accounts::balance(c, &f.cash, None).unwrap(), 3_457_600);
        };
        verify(c, 42_400, 2);
        assert!(set_spending_excluded(c, &move_id, true).is_err());
        assert!(set_spending_excluded(c, &refund, true).is_err());
        assert!(categories::set_spending_excluded(c, &f.salary, true).is_err());
        assert!(set_spending_excluded(c, "нет операции", true).is_err());
        let mut undo = crate::undo::Journal::default();
        undo.record(c, "Правило категории", |c| {
            categories::set_spending_excluded(c, &f.cafe, true)
        })
        .unwrap();
        verify(c, 0, 0);
        let cat = categories::list(c, false)
            .unwrap()
            .into_iter()
            .find(|cat| cat.id == f.lunch)
            .unwrap();
        assert!(!cat.spending_excluded && cat.spending_excluded_effective);
        let purchase = get(c, &buy).unwrap();
        assert!(!purchase.spending_excluded && purchase.spending_excluded_effective);
        undo.undo(c).unwrap();
        verify(c, 42_400, 2);
        undo.redo(c).unwrap();
        set_spending_excluded(c, &buy, true).unwrap();
        categories::set_spending_excluded(c, &f.cafe, false).unwrap();
        assert!(get(c, &refund).unwrap().spending_excluded_effective);
        verify(c, 0, 0);
        set_spending_excluded(c, &buy, false).unwrap();
        verify(c, 42_400, 2);
        set_spending_excluded(c, &buy, true).unwrap();
        undo.record(c, "Удалить покупку", |c| delete(c, &buy))
            .unwrap();
        undo.undo(c).unwrap();
        let linked = get(c, &refund).unwrap();
        assert!(linked.spending_excluded_effective && !linked.spending_excluded);
        assert_eq!(linked.refund_of.as_ref(), Some(&buy));
        verify(c, 0, 0);
        undo.redo(c).unwrap();
        let orphan = get(c, &refund).unwrap();
        assert!(orphan.spending_excluded && orphan.refund_of.is_none());
        assert_eq!(sum_filter(c, &raw).unwrap().expense, 0);
        set_spending_excluded(c, &refund, false).unwrap();
        assert_eq!(sum_filter(c, &raw).unwrap().expense, -20_000);
    }

    #[test]
    fn spread_exclusion_removes_each_share_and_type_change_clears_rule() {
        let f = fx();
        let c = f.db.conn();
        let expense = txn("expense", "2026-10-20", &f.card, 10_001, Some(&f.food));
        let id = create(c, &expense).unwrap();
        set_spread(c, &id, Some(3)).unwrap();
        let months = |c: &Connection| {
            ["10", "11", "12"].map(|m| {
                crate::reports::period_summary(c, &format!("2026-{m}-01"), &format!("2026-{m}-30"))
                    .unwrap()
                    .expense
            })
        };
        assert_eq!(months(c), [3335, 3333, 3333]);
        set_spending_excluded(c, &id, true).unwrap();
        assert_eq!(months(c), [0; 3]);
        assert_eq!(get(c, &id).unwrap().spread_months, Some(3));
        set_spending_excluded(c, &id, false).unwrap();
        assert_eq!(months(c), [3335, 3333, 3333]);
        set_spending_excluded(c, &id, true).unwrap();
        update(
            c,
            &id,
            &txn("income", "2026-10-20", &f.card, 10_001, Some(&f.salary)),
        )
        .unwrap();
        assert!(!get(c, &id).unwrap().spending_excluded_effective);
        assert_eq!(sum_filter(c, &Filter::default()).unwrap().income, 10_001);
    }

    #[test]
    fn edited_purchase_and_event_are_one_undo_step() {
        let mut f = fx();
        let c = f.db.conn_mut();
        let before = txn("expense", "2026-10-20", &f.card, 100_000, Some(&f.food));
        let after = txn("expense", "2026-10-22", &f.card, 120_000, Some(&f.cafe));
        let id = create(c, &before).unwrap();
        let event = EventChange {
            event_id: Some(trip(c)),
        };
        let extra = TxnExtra {
            spread_months: Some(3),
            tags: vec!["Поездка".into()],
        };
        let mut undo = crate::undo::Journal::default();
        undo.record(c, "Изменение операции", |c| {
            update_with_event(c, &id, &after, &extra, Some(&event))
        })
        .unwrap();
        let saved = get(c, &id).unwrap();
        assert_eq!(saved.event_id, event.event_id);
        assert_eq!(saved.amount, 120_000);
        assert_eq!(saved.spread_months, Some(3));
        assert_eq!(crate::tags::names_of(c, &id).unwrap(), extra.tags);
        assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 9_880_000);
        assert_eq!(undo.undo(c).unwrap().as_deref(), Some("Изменение операции"));
        let restored = get(c, &id).unwrap();
        assert_eq!(restored.amount, 100_000);
        assert_eq!(restored.date, before.date);
        assert_eq!(restored.category_id, before.category_id);
        assert_eq!(restored.event_id, None);
        assert_eq!(restored.spread_months, None);
        assert!(crate::tags::names_of(c, &id).unwrap().is_empty());
        assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 9_900_000);
        assert!(undo.undo(c).unwrap().is_none());
    }

    #[test]
    fn stale_event_and_invalid_spread_leave_existing_purchase_untouched() {
        let mut f = fx();
        let c = f.db.conn_mut();
        let before = txn("expense", "2026-10-20", &f.card, 100_000, Some(&f.food));
        let after = txn("expense", "2026-10-22", &f.card, 120_000, Some(&f.cafe));
        let id = create(c, &before).unwrap();
        let original_event = trip(c);
        crate::events::assign(c, Some(&original_event), std::slice::from_ref(&id)).unwrap();
        let deleted_event = trip(c);
        crate::events::delete(c, &deleted_event).unwrap();
        let history_mark = crate::history::last_id(c).unwrap();
        let mut undo = crate::undo::Journal::default();
        // Первый отказ происходит при проверке события, второй — после UPDATE.
        for (event_id, months) in [(Some(deleted_event), 3), (None, 25)] {
            let change = EventChange { event_id };
            let extra = TxnExtra {
                spread_months: Some(months),
                tags: vec!["Новый".into()],
            };
            let result = undo.record(c, "Изменение операции", |c| {
                update_with_event(c, &id, &after, &extra, Some(&change))
            });
            assert!(result.is_err());
            let row = get(c, &id).unwrap();
            assert_eq!(row.amount, 100_000);
            assert_eq!(row.category_id, before.category_id);
            assert_eq!(row.date, before.date);
            assert_eq!(row.event_id.as_deref(), Some(original_event.as_str()));
            assert_eq!(row.spread_months, None);
            assert!(crate::tags::names_of(c, &id).unwrap().is_empty());
            assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 9_900_000);
            assert_eq!(crate::history::last_id(c).unwrap(), history_mark);
            assert!(undo.state().undo.is_none());
        }
    }

    #[test]
    fn editing_event_requires_explicit_selection_or_clear() {
        assert!(serde_json::from_str::<EventChange>("{}").is_err());
        let clear = serde_json::from_str::<EventChange>(r#"{"eventId": null}"#).unwrap();
        let mut f = fx();
        let c = f.db.conn_mut();
        let before = txn("expense", "2026-10-20", &f.card, 100_000, Some(&f.food));
        let id = create(c, &before).unwrap();
        let trip_id = trip(c);
        let selected = EventChange {
            event_id: Some(trip_id.clone()),
        };
        let extra = TxnExtra::default();
        update_with_event(c, &id, &before, &extra, Some(&selected)).unwrap();
        update_with(c, &id, &before, &extra).unwrap();
        assert_eq!(
            get(c, &id).unwrap().event_id.as_deref(),
            Some(trip_id.as_str())
        );
        let as_transfer = transfer(&f.card, &f.cash, 100_000, None);
        assert!(update_with_event(c, &id, &as_transfer, &extra, Some(&selected)).is_err());
        assert_eq!(get(c, &id).unwrap().kind, "expense");
        update_with_event(c, &id, &as_transfer, &extra, Some(&clear)).unwrap();
        assert_eq!(get(c, &id).unwrap().event_id, None);
        assert_eq!(accounts::balance(c, &f.cash, None).unwrap(), 100_000);
    }

    #[test]
    fn purchase_and_salary_change_balance() {
        // Сценарии «Покупка в магазине» и «Зарплата».
        let f = fx();
        let c = f.db.conn();
        create(
            c,
            &txn("expense", "2026-10-20", &f.card, 234_000, Some(&f.food)),
        )
        .unwrap();
        create(
            c,
            &txn("income", "2026-10-20", &f.card, 8_500_000, Some(&f.salary)),
        )
        .unwrap();
        assert_eq!(
            accounts::balance(c, &f.card, None).unwrap(),
            10_000_000 - 234_000 + 8_500_000
        );
    }

    #[test]
    fn transfer_same_currency() {
        // Сценарий «Снятие наличных».
        let f = fx();
        let c = f.db.conn();
        create(c, &transfer(&f.card, &f.cash, 500_000, None)).unwrap();
        assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 9_500_000);
        assert_eq!(accounts::balance(c, &f.cash, None).unwrap(), 500_000);
        assert!(create(c, &transfer(&f.card, &f.cash, 500_000, Some(400_000))).is_err());
        assert!(create(c, &transfer(&f.card, &f.card, 500_000, None)).is_err());
    }

    #[test]
    fn currency_exchange_transfer() {
        // Сценарий «Обмен валюты»: 92 000 ₽ → 1 000 $, курс 92,00.
        let f = fx();
        let c = f.db.conn();
        assert!(
            create(c, &transfer(&f.card, &f.usd, 9_200_000, None)).is_err(),
            "нужна сумма зачисления"
        );
        let id = create(c, &transfer(&f.card, &f.usd, 9_200_000, Some(100_000))).unwrap();
        assert_eq!(accounts::balance(c, &f.usd, None).unwrap(), 100_000);
        let t = get(c, &id).unwrap();
        let rate = money::Rate::from_amounts(t.to_amount.unwrap(), 2, t.amount, 2).unwrap();
        assert_eq!(rate.to_string(), "92");
    }

    #[test]
    fn category_must_match_type() {
        let f = fx();
        let c = f.db.conn();
        assert!(create(c, &txn("expense", "2026-10-20", &f.card, 100, None)).is_err());
        assert!(create(
            c,
            &txn("expense", "2026-10-20", &f.card, 100, Some(&f.salary))
        )
        .is_err());
        assert!(create(c, &txn("income", "2026-10-20", &f.card, 100, Some(&f.food))).is_err());
        assert!(create(c, &txn("expense", "2026-10-20", &f.card, 0, Some(&f.food))).is_err());
        assert!(create(
            c,
            &txn("expense", "2026-02-30", &f.card, 100, Some(&f.food))
        )
        .is_err());
        assert!(create(c, &txn("adjustment", "2026-10-20", &f.card, 100, None)).is_err());
    }

    #[test]
    fn payee_filter_is_exact() {
        // Р4 «Похожие»: получатель целиком, без учёта регистра и пробелов; комментарий не в счёт.
        let f = fx();
        let c = f.db.conn();
        let mut a = txn("expense", "2026-10-20", &f.card, 100, Some(&f.food));
        a.payee = Some(" Пятёрочка ".into());
        create(c, &a).unwrap();
        let mut b = txn("expense", "2026-10-21", &f.card, 200, Some(&f.food));
        b.payee = Some("Пятёрочка у дома".into());
        create(c, &b).unwrap();
        let mut n = txn("expense", "2026-10-22", &f.card, 300, Some(&f.food));
        n.note = Some("как в Пятёрочке".into());
        create(c, &n).unwrap();
        let by = |p: &str| {
            list(
                c,
                &Filter {
                    payee: Some(p.into()),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let page = by("пятёрочка");
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].amount, 100);
        assert_eq!(by("  ПЯТЁРОЧКА У ДОМА").total, 1);
        assert_eq!(by("   ").total, 3, "пустой получатель не фильтрует");
    }

    #[test]
    fn quick_filters_combine() {
        // Р3: без категории, повторяющиеся, с заметкой, валютные, крупные.
        let f = fx();
        let c = f.db.conn();
        for m in ["08", "09", "10"] {
            let mut a = txn(
                "expense",
                &format!("2026-{m}-05"),
                &f.card,
                99_000,
                Some(&f.food),
            );
            a.payee = Some("Связь".into());
            create(c, &a).unwrap();
        }
        let other = cat(c, "Прочие расходы");
        let mut once = txn("expense", "2026-10-06", &f.card, 2_000_000, Some(&other));
        once.payee = Some("Мебель".into());
        once.note = Some("диван".into());
        create(c, &once).unwrap();
        create(
            c,
            &txn("expense", "2026-10-07", &f.usd, 15_000, Some(&f.food)),
        )
        .unwrap();
        let by = |quick: &[&str], min: Option<i64>| {
            list(
                c,
                &Filter {
                    quick: quick.iter().map(|q| q.to_string()).collect(),
                    min_amount: min,
                    date_to: Some("2026-10-31".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .total
        };
        assert_eq!(by(&["uncategorized"], None), 1);
        assert_eq!(by(&["recurring"], None), 3);
        assert_eq!(by(&["note"], None), 1);
        assert_eq!(by(&["foreign"], None), 1);
        assert_eq!(by(&["note", "uncategorized"], None), 1);
        assert_eq!(by(&["recurring", "note"], None), 0);
        // Крупные от 10 000 ₽: без курса доллара валютная трата не попадает.
        assert_eq!(by(&[], Some(1_000_000)), 1);
        currencies::set_rate(c, "2026-10-01", "USD", "RUB", "100").unwrap();
        // 150 $ = 15 000 ₽ — теперь крупная.
        assert_eq!(by(&[], Some(1_000_000)), 2);
        assert_eq!(by(&["foreign"], Some(1_000_000)), 1);
        assert_eq!(by(&["bogus"], None), 5, "незнакомый фильтр не мешает");
        // Р5: та же сумма в той же валюте.
        let same = |amount: i64, currency: Option<&str>| {
            list(
                c,
                &Filter {
                    amount: Some(amount),
                    currency: currency.map(Into::into),
                    ..Default::default()
                },
            )
            .unwrap()
            .total
        };
        assert_eq!(same(99_000, Some("RUB")), 3);
        assert_eq!(same(99_000, Some("USD")), 0);
        assert_eq!(same(15_000, None), 1);
    }

    #[test]
    fn archived_account_rejects_new_operations() {
        let f = fx();
        let c = f.db.conn();
        let id = create(
            c,
            &txn("expense", "2026-10-20", &f.cash, 100, Some(&f.food)),
        )
        .unwrap();
        accounts::set_archived(c, &f.cash, true).unwrap();
        assert!(create(
            c,
            &txn("expense", "2026-10-21", &f.cash, 100, Some(&f.food))
        )
        .is_err());
        update(
            c,
            &id,
            &txn("expense", "2026-10-20", &f.cash, 200, Some(&f.food)),
        )
        .unwrap();
    }

    #[test]
    fn unfiltered_page_matches_full_journal_with_repeated_dates_and_planned_row() {
        let f = fx();
        let c = f.db.conn();
        for date in [
            "2026-10-02",
            "2026-10-07",
            "2026-10-07",
            "2026-10-07",
            "2026-10-09",
        ] {
            create(c, &txn("expense", date, &f.cash, 20, Some(&f.food))).unwrap();
        }
        let planned = create(
            c,
            &txn("expense", "2026-10-09", &f.cash, 200, Some(&f.food)),
        )
        .unwrap();
        c.execute(
            "UPDATE transactions SET status='planned' WHERE id=?1",
            [planned],
        )
        .unwrap();
        create(c, &transfer(&f.card, &f.usd, 9_000, Some(100))).unwrap();
        for filter in [
            Filter::default(),
            Filter {
                category_id: Some(f.food),
                ..Default::default()
            },
        ] {
            let all = list_all(c, &filter).unwrap();
            let mut ids = Vec::new();
            for offset in [0, 2, 4, 6] {
                let page = list(
                    c,
                    &Filter {
                        limit: Some(2),
                        offset: Some(offset),
                        ..filter.clone()
                    },
                )
                .unwrap();
                assert_eq!(page.total as usize, all.len());
                ids.extend(page.items.into_iter().map(|t| t.id));
            }
            assert_eq!(ids, all.into_iter().map(|t| t.id).collect::<Vec<_>>());
        }
    }

    #[test]
    fn list_sorts_by_chosen_column() {
        let f = fx();
        let c = f.db.conn();
        let mut a = txn("expense", "2026-10-01", &f.cash, 300, Some(&f.food));
        a.payee = Some("Яблоко".into());
        create(c, &a).unwrap();
        let mut b = txn("expense", "2026-10-03", &f.card, 100, Some(&f.lunch));
        b.payee = Some("ашан".into());
        create(c, &b).unwrap();
        create(
            c,
            &txn("income", "2026-10-02", &f.card, 200, Some(&f.salary)),
        )
        .unwrap();
        let by = |sort: &str| -> Vec<i64> {
            let page = list(
                c,
                &Filter {
                    sort: Some(sort.into()),
                    ..Default::default()
                },
            )
            .unwrap();
            page.items.iter().map(|t| t.amount).collect()
        };
        assert_eq!(by(""), vec![100, 200, 300]);
        assert_eq!(by("date:asc"), vec![300, 200, 100]);
        assert_eq!(by("amount:desc"), vec![300, 200, 100]);
        assert_eq!(by("amount:asc"), vec![100, 200, 300]);
        // Без учёта регистра; пустой получатель — в конце при любом направлении.
        assert_eq!(by("payee:asc"), vec![100, 300, 200]);
        assert_eq!(by("payee:desc"), vec![300, 100, 200]);
        assert_eq!(by("account:desc"), vec![300, 100, 200]);
        // Незнакомое не ломает запрос.
        assert_eq!(by("rowid; DROP TABLE x:asc"), vec![100, 200, 300]);
        assert_eq!(by("amount:sideways"), vec![100, 200, 300]);
    }

    #[test]
    fn receipt_is_whole_on_any_page() {
        // Чек 600 + 100 при порядке по сумме: вторая часть дальше границы страницы.
        let mut f = fx();
        create(
            f.db.conn(),
            &txn("expense", "2026-10-02", &f.card, 300, Some(&f.food)),
        )
        .unwrap();
        let input: crate::receipts::ReceiptInput = serde_json::from_value(serde_json::json!({
            "date": "2026-10-01", "accountId": f.card, "total": 70000,
            "parts": [{"categoryId": f.food, "amount": 60000}, {"categoryId": f.cafe, "amount": 10000}]
        }))
        .unwrap();
        crate::receipts::create(f.db.conn_mut(), &input).unwrap();
        let c = f.db.conn();
        let page = list(
            c,
            &Filter {
                sort: Some("amount:desc".into()),
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        let amounts: Vec<i64> = page.items.iter().map(|t| t.amount).collect();
        assert_eq!(amounts, vec![60000, 10000]);
        assert_eq!(page.total, 3);
        assert_eq!(page.items[0].currency_code, "RUB");
        // Чек 600 + 600 = 1 200 среди трат 700 и 500: по убыванию 1 200, 700, 500, 300.
        let rec: crate::receipts::ReceiptInput = serde_json::from_value(serde_json::json!({
            "date": "2026-10-03", "accountId": f.card, "total": 1200,
            "parts": [{"categoryId": f.food, "amount": 600}, {"categoryId": f.cafe, "amount": 600}]
        }))
        .unwrap();
        crate::receipts::create(f.db.conn_mut(), &rec).unwrap();
        let c = f.db.conn();
        create(
            c,
            &txn("expense", "2026-10-04", &f.card, 700, Some(&f.food)),
        )
        .unwrap();
        create(
            c,
            &txn("expense", "2026-10-05", &f.card, 500, Some(&f.food)),
        )
        .unwrap();
        let sorted = |offset: i64, limit: i64| -> Vec<i64> {
            let f = Filter {
                sort: Some("amount:desc".into()),
                limit: Some(limit),
                offset: Some(offset),
                ..Default::default()
            };
            list(c, &f)
                .unwrap()
                .items
                .iter()
                .map(|t| t.amount)
                .collect()
        };
        assert_eq!(sorted(0, 100), vec![60000, 10000, 600, 600, 700, 500, 300]);
        // Страницы по offset не пересекаются и ничего не теряют: следующая — с offset + длина.
        let mut got = Vec::new();
        let mut offset = 0;
        loop {
            let page = sorted(offset, 1);
            if page.is_empty() {
                break;
            }
            offset += page.len() as i64;
            got.extend(page);
        }
        assert_eq!(got, sorted(0, 100));
        // То же по дате (быстрый путь): чек не режется, страницы не пересекаются.
        for sort in [None, Some("date:asc")] {
            let page = |offset: i64, limit: i64| -> Vec<String> {
                let f = Filter {
                    sort: sort.map(Into::into),
                    limit: Some(limit),
                    offset: Some(offset),
                    ..Default::default()
                };
                list(c, &f)
                    .unwrap()
                    .items
                    .into_iter()
                    .map(|t| t.id)
                    .collect()
            };
            let whole = page(0, 100);
            assert_eq!(whole.len(), 7);
            let (mut got, mut offset) = (Vec::new(), 0);
            loop {
                let p = page(offset, 1);
                if p.is_empty() {
                    break;
                }
                offset += p.len() as i64;
                got.extend(p);
            }
            assert_eq!(got, whole, "{sort:?}");
        }
        // Фильтр по категории — только подходящая часть, без дописывания остальных.
        let page = list(
            c,
            &Filter {
                category_id: Some(f.cafe.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page.items.len(), 2);
    }

    #[test]
    fn filters_and_search() {
        // Сценарий «Найти трату»: кафе за сентябрь, включая подкатегории.
        let f = fx();
        let c = f.db.conn();
        let mut sep_lunch = txn("expense", "2026-09-10", &f.card, 45_000, Some(&f.lunch));
        sep_lunch.payee = Some("Столовая №1".into());
        create(c, &sep_lunch).unwrap();
        create(
            c,
            &txn("expense", "2026-09-12", &f.card, 120_000, Some(&f.cafe)),
        )
        .unwrap();
        create(
            c,
            &txn("expense", "2026-10-01", &f.card, 99_000, Some(&f.cafe)),
        )
        .unwrap();
        let mut groceries = txn("expense", "2026-09-15", &f.cash, 234_050, Some(&f.food));
        groceries.note = Some("Продукты на неделю, ПЯТЁРОЧКА".into());
        create(c, &groceries).unwrap();
        create(c, &transfer(&f.card, &f.cash, 500_000, None)).unwrap();

        let sep = |extra: Filter| Filter {
            date_from: Some("2026-09-01".into()),
            date_to: Some("2026-09-30".into()),
            ..extra
        };
        let page = list(
            c,
            &sep(Filter {
                category_id: Some(f.cafe.clone()),
                ..Default::default()
            }),
        )
        .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items.iter().map(|t| t.amount).sum::<i64>(), 165_000);
        assert_eq!(page.items[0].date, "2026-09-12", "новые сверху");
        assert!(page
            .items
            .iter()
            .any(|t| t.category_name.as_deref() == Some("Общепит → Обеды")));

        let by_text = |q: &str| {
            list(
                c,
                &Filter {
                    search: Some(q.into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .total
        };
        assert_eq!(by_text("столовая"), 1, "без учёта регистра по-русски");
        assert_eq!(by_text("пятёрочка"), 1);
        assert_eq!(by_text("2 340,50"), 1, "поиск по сумме");
        assert_eq!(by_text("450"), 1);

        let cash_ops = list(
            c,
            &Filter {
                account_id: Some(f.cash.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(cash_ops.total, 2, "перевод виден и на счёте зачисления");
        let transfers = list(
            c,
            &Filter {
                types: vec!["transfer".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(transfers.total, 1);
        let paged = list(
            c,
            &Filter {
                limit: Some(2),
                offset: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!((paged.items.len(), paged.total), (2, 5));
    }

    #[test]
    fn payee_hints_and_defaults() {
        // Сценарий «Знакомый магазин»: «Пят…» → «Пятёрочка», категория и счёт из последней операции.
        let f = fx();
        let c = f.db.conn();
        let mut a = txn("expense", "2026-10-01", &f.cash, 50_000, Some(&f.cafe));
        a.payee = Some("Пятёрочка".into());
        create(c, &a).unwrap();
        let mut b = txn("expense", "2026-10-15", &f.card, 70_000, Some(&f.food));
        b.payee = Some("Пятёрочка".into());
        create(c, &b).unwrap();
        let mut other = txn("expense", "2026-10-16", &f.card, 1_000, Some(&f.food));
        other.payee = Some("Магнит".into());
        create(c, &other).unwrap();

        let hints = payee_hints(c, "expense", "пят", 5).unwrap();
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].payee, "Пятёрочка");
        assert_eq!(hints[0].category_id.as_deref(), Some(f.food.as_str()));
        assert_eq!(hints[0].account_id, f.card);
        assert!(payee_hints(c, "income", "пят", 5).unwrap().is_empty());

        let d = defaults(c, "expense").unwrap();
        assert_eq!(d.account_id.as_deref(), Some(f.card.as_str()));
        assert_eq!(defaults(c, "income").unwrap().account_id, None);
    }

    #[test]
    fn defaults_take_the_last_entered_within_one_millisecond() {
        // Две операции в одну миллисекунду (платёж по долгу пишет перевод и расход сразу):
        // по умолчанию предлагается счёт последней записанной, а не случайной из двух.
        let f = fx();
        let c = f.db.conn();
        create(
            c,
            &txn("expense", "2026-10-01", &f.cash, 100, Some(&f.food)),
        )
        .unwrap();
        create(
            c,
            &txn("expense", "2026-10-01", &f.card, 100, Some(&f.food)),
        )
        .unwrap();
        c.execute(
            "UPDATE transactions SET created_at = '2026-10-01T12:00:00.000Z'",
            [],
        )
        .unwrap();
        let d = defaults(c, "expense").unwrap();
        assert_eq!(d.account_id.as_deref(), Some(f.card.as_str()));
    }

    #[test]
    fn update_and_delete() {
        let f = fx();
        let c = f.db.conn();
        let id = create(
            c,
            &txn("expense", "2026-10-20", &f.card, 100_000, Some(&f.food)),
        )
        .unwrap();
        let mut changed = transfer(&f.card, &f.cash, 100_000, None);
        changed.note = Some("  ".into());
        update(c, &id, &changed).unwrap();
        let t = get(c, &id).unwrap();
        assert_eq!(
            (t.kind.as_str(), t.category_id.as_deref(), t.note.as_deref()),
            ("transfer", None, None)
        );
        delete(c, &id).unwrap();
        assert!(matches!(get(c, &id), Err(Error::NotFound(_))));
        assert_eq!(accounts::balance(c, &f.card, None).unwrap(), 10_000_000);
    }

    #[test]
    fn spread_over_months_splits_monthly_figures_but_not_balance() {
        // Страховка 12 000 ₽ в январе на 12 месяцев — по 1 000 ₽ в каждом месяце года.
        let mut f = fx();
        let other = cat(f.db.conn(), "Прочие расходы");
        let c = f.db.conn_mut();
        let id = create_with(
            c,
            &txn("expense", "2026-01-15", &f.card, 1_200_000, Some(&other)),
            &TxnExtra {
                spread_months: Some(12),
                tags: vec![],
            },
        )
        .unwrap();
        assert_eq!(get(c, &id).unwrap().spread_months, Some(12));
        assert_eq!(
            accounts::balance(c, &f.card, Some("2026-01-15")).unwrap(),
            10_000_000 - 1_200_000,
            "баланс уменьшается в день траты"
        );
        let year = crate::reports::by_month(c, "2026-01", "2026-12").unwrap();
        assert!(year.months.iter().all(|m| m.expense == 100_000));
        assert_eq!(year.expense, 1_200_000);
        let dec = crate::budgets::get(c, "2026-12", "2026-12-01").unwrap();
        assert_eq!(dec.actual_expense, 100_000);
        let cats = crate::reports::by_category(c, "expense", "2026-03-01", "2026-03-31").unwrap();
        assert_eq!(cats.total, 100_000);
        assert_eq!(
            crate::reports::by_month(c, "2027-01", "2027-01")
                .unwrap()
                .expense,
            0
        );

        // Копейки от деления — в первую часть; 31-е в коротком месяце — последний день.
        let odd = create_with(
            c,
            &txn("expense", "2026-01-31", &f.cash, 100_000, Some(&f.food)),
            &TxnExtra {
                spread_months: Some(3),
                tags: vec![],
            },
        )
        .unwrap();
        let parts: Vec<(String, i64)> = c
            .prepare("SELECT date, amount FROM txn_by_month WHERE id = ?1 ORDER BY part")
            .unwrap()
            .query_map([&odd], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            parts,
            [
                ("2026-01-31".to_string(), 33_334),
                ("2026-02-28".to_string(), 33_333),
                ("2026-03-31".to_string(), 33_333)
            ]
        );

        // Только расход, от 2 до 24; снять «по месяцам» можно.
        assert!(set_spread(c, &odd, Some(1)).is_err());
        assert!(set_spread(c, &odd, Some(25)).is_err());
        let inc = create(
            c,
            &txn("income", "2026-01-10", &f.card, 100, Some(&f.salary)),
        )
        .unwrap();
        assert!(set_spread(c, &inc, Some(2)).is_err());
        set_spread(c, &odd, None).unwrap();
        let n: i64 = c
            .query_row(
                "SELECT count(*) FROM txn_by_month WHERE id = ?1",
                [&odd],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        // Расход стал переводом — «по месяцам» снимается само.
        update(c, &id, &transfer(&f.card, &f.cash, 1_200_000, None)).unwrap();
        assert_eq!(get(c, &id).unwrap().spread_months, None);
    }

    #[test]
    fn counted_filter_uses_report_parts_refund_dates_and_rates() {
        let mut f = fx();
        let c = f.db.conn_mut();
        crate::currencies::set_rate(c, "2026-01-01", "USD", "RUB", "70").unwrap();
        crate::currencies::set_rate(c, "2026-02-01", "USD", "RUB", "80").unwrap();
        crate::currencies::set_rate(c, "2026-03-01", "USD", "RUB", "90").unwrap();
        create_with(
            c,
            &txn("expense", "2026-01-15", &f.usd, 30_000, Some(&f.food)),
            &TxnExtra {
                spread_months: Some(3),
                tags: vec![],
            },
        )
        .unwrap();
        let purchase = create(
            c,
            &txn("expense", "2026-02-10", &f.usd, 10_000, Some(&f.food)),
        )
        .unwrap();
        crate::refunds::create(
            c,
            &crate::refunds::RefundInput {
                of: purchase,
                date: "2026-03-10".into(),
                account_id: None,
                amount: 2_500,
                in_purchase_month: true,
                note: None,
            },
        )
        .unwrap();
        let mut filter = Filter {
            category_id: Some(f.food.clone()),
            date_from: Some("2026-02-01".into()),
            date_to: Some("2026-02-28".into()),
            types: vec!["expense".into()],
            counted: true,
            ..Default::default()
        };
        let counted = sum_filter(c, &filter).unwrap();
        let report = crate::reports::by_category(c, "expense", "2026-02-01", "2026-02-28").unwrap();
        assert_eq!(counted.count, list(c, &filter).unwrap().total);
        assert_eq!(counted.count, 3);
        assert_eq!(counted.expense, 1_400_000);
        assert_eq!(counted.expense, report.total);
        filter.counted = false;
        let raw = sum_filter(c, &filter).unwrap();
        assert_eq!((raw.count, raw.expense), (1, 800_000));
    }

    #[test]
    fn daily_net_follows_filters_ledger_and_bank_without_paging() {
        let f = fx();
        let c = f.db.conn();
        use crate::bank_analytics::{save_leg, BankLeg};
        c.execute(
            "INSERT INTO import_batches(id, created_at, origin, file_name)
             VALUES ('statement', '2026-10-04', 'manual', 'учебная.csv')",
            [],
        )
        .unwrap();
        for (day, signed) in [
            ("2026-10-02", -123i64),
            ("2026-10-02", -277),
            ("2026-10-03", -55),
            ("2026-10-03", 500),
        ] {
            let (kind, category) = if signed < 0 {
                ("expense", &f.food)
            } else {
                ("income", &f.salary)
            };
            let id = create(c, &txn(kind, day, &f.card, signed.abs(), Some(category))).unwrap();
            save_leg(
                c,
                &id,
                &BankLeg {
                    account_id: f.card.clone(),
                    date: day.into(),
                    signed_amount: signed,
                    category: "Обычная".into(),
                    in_analytics: Some(true),
                    source_stamp: None,
                },
                "statement",
            )
            .unwrap();
        }
        let scope = Filter {
            limit: Some(1),
            ..Default::default()
        };
        assert!(sum_filter(c, &scope).unwrap().daily.is_none());
        for sums in [
            journal_sums(c, &scope, false, true).unwrap(),
            crate::bank_analytics::journal_sums(c, &scope, false, true)
                .unwrap()
                .sums,
        ] {
            let days = sums.daily.unwrap();
            assert_eq!(days.len(), 2);
            assert_eq!(days["2026-10-02"].total, -400);
            assert_eq!(days["2026-10-03"].total, 445);
            assert_eq!(days["2026-10-02"].expense, 400);
            assert_eq!(days["2026-10-03"].expense, 55);
            assert_eq!(
                days.values().map(|day| day.expense).sum::<i64>(),
                sums.expense
            );
            assert_eq!(days.values().map(|day| day.total).sum::<i64>(), sums.total);
        }
        create(c, &txn("expense", "2026-10-04", &f.usd, 888, Some(&f.food))).unwrap();
        let sums = journal_sums(c, &scope, false, true).unwrap();
        assert!(sums.daily.unwrap()["2026-10-04"].missing_rate);
        let scope = Filter {
            date_to: Some("2026-10-02".into()),
            ..scope
        };
        let days = journal_sums(c, &scope, false, true).unwrap().daily.unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days["2026-10-02"].total, -400);
    }

    #[test]
    fn sums_of_selected_and_filtered_in_base_currency() {
        let f = fx();
        let c = f.db.conn();
        crate::currencies::set_rate(c, "2026-10-01", "USD", "RUB", "90").unwrap();
        let a = create(
            c,
            &txn("expense", "2026-10-02", &f.card, 1_000_000, Some(&f.food)),
        )
        .unwrap();
        let b = create(
            c,
            &txn("expense", "2026-10-03", &f.usd, 10_000, Some(&f.cafe)),
        )
        .unwrap();
        let d = create(
            c,
            &txn("income", "2026-10-04", &f.card, 500_000, Some(&f.salary)),
        )
        .unwrap();
        let t = create(c, &transfer(&f.card, &f.cash, 100_000, None)).unwrap();
        let s = sum_ids(
            c,
            &[
                a.clone(),
                b.clone(),
                d.clone(),
                t,
                a.clone(),
                "unknown".into(),
            ],
        )
        .unwrap();
        assert_eq!(
            (s.count, s.expense, s.income, s.total),
            (4, 1_000_000 + 900_000, 500_000, 500_000 - 1_900_000)
        );
        let s = sum_filter(
            c,
            &Filter {
                types: vec!["expense".into()],
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!((s.count, s.expense, s.total), (2, 1_900_000, -1_900_000));
        // Без курса операция в сумму не входит, валюта названа.
        let eur = accounts::create(c, &acc("Евро", "cash", "EUR", 0)).unwrap();
        let e = create(c, &txn("expense", "2026-10-05", &eur, 100, Some(&f.food))).unwrap();
        let s = sum_ids(c, &[e]).unwrap();
        assert_eq!(
            (s.count, s.expense, s.missing_rates),
            (1, 0, vec!["EUR".to_string()])
        );
    }
}
