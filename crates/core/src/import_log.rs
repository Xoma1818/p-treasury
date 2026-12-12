//! История импорта и сопоставление записей (0.22).
//!
//! Каждый импорт — запись истории: когда, какой файл, сколько операций
//! добавлено, связано с ручными записями и пропущено как повтор. Импорт можно
//! отменить целиком.
//!
//! Строка выписки, похожая на уже записанную вручную операцию (тот же счёт,
//! тип и сумма, дата ±3 дня; разбитый чек — по сумме частей; перевод между
//! своими счетами — по своей стороне), связывается с ней: запись остаётся как
//! есть, а данные строки банка запоминаются в `import_links`. Сами
//! связываются только однозначные совпадения: у строки одна подходящая запись,
//! и на эту запись не претендует другая строка той же выписки. Неоднозначные
//! строки новых выписок требуют решения до записи. Ранее сохранённые
//! совпадения и пары переводов по-прежнему доступны для разбора.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::csv_import::{BankImportDecision, BankImportDecisions, ImportedExclusion};
use crate::error::invalid;
use crate::transactions::{self, TxnInput};
use crate::{ids, time, Error, Result};

/// Новые связи хранят исходное имя отдельно от старых обычных ключей.
pub(crate) const RAW_LINK_PREFIX: &str = "\u{1f}kazna:bank-link:v1:";

/// На сколько дней дата в банке может отличаться от записанной вручную.
pub const SAME_DAYS: i64 = 3;
/// На сколько дней могут расходиться две стороны перевода.
pub const TRANSFER_DAYS: i64 = 2;
/// Больше вариантов к одной строке не предлагаем.
const MAX_CANDIDATES: usize = 5;

pub(crate) const BANK_REVIEW_REQUIRED: &str =
    "выберите действие для каждой строки с возможным совпадением";

/// Откуда импорт: окно «Импорт операций» или папка автоимпорта.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Manual,
    Folder,
}

impl Origin {
    fn key(self) -> &'static str {
        match self {
            Origin::Manual => "manual",
            Origin::Folder => "folder",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub import_id: String,
    /// Только счета исходных строк, без вычисленного назначения перевода.
    pub statement_accounts: Vec<StatementDate>,
    pub restored_accounts: usize,
    pub added: usize,
    /// Строки, сами связанные с уже записанными операциями.
    pub linked: usize,
    /// Возможные совпадения, ждущие подтверждения.
    pub suggested: usize,
    /// Уже загруженные расходом или доходом строки, ставшие переводами.
    pub converted: usize,
    /// Уже загруженные зачисления, для которых в этой выписке нашлась покупка.
    pub matched_refunds: usize,
    /// Обработанные подлинные стороны выписки с известной отметкой аналитики.
    pub analytics_rows: usize,
    #[serde(skip)]
    pub(crate) statement_ids: Vec<(usize, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementDate {
    pub account_id: String,
    /// Последняя видимая операция счёта. День сверки можно изменить.
    pub date: String,
}

/// Запись, с которой можно связать строку выписки: одна операция или
/// разбитый чек целиком (тогда `id` — любая его часть).
#[derive(Debug, Clone, PartialEq)]
struct Candidate {
    id: String,
    split_id: Option<String>,
    transfer: bool,
}

#[derive(Default)]
pub(crate) struct ReservedSources {
    /// По счёту: записи и чеки, уже учтённые при исключении точных повторов.
    pub occupied: HashMap<String, HashSet<String>>,
    /// По индексу обычной строки в inputs: дата первого возврата и необходимая сумма.
    pub refunds: HashMap<usize, (String, i64)>,
    /// Совпадения с правилом, где решение остаётся за человеком.
    pub review_owners: HashSet<usize>,
    /// Явный выбор владельца требует отдельного согласия на привязку.
    pub manual_owners: HashSet<usize>,
    /// Номера обычных покупок и число строк старой выписки со сдвигом времени.
    pub time_conflicts: HashMap<usize, usize>,
}

/// Подходящие ручные записи для строки выписки. Если владелец требует
/// уточнения (None), предлагаем и обычные записи, и переводы без пары.
fn candidates(
    conn: &Connection,
    t: &TxnInput,
    reserved: Option<&HashSet<String>>,
    unpaired_own: Option<bool>,
    refund: Option<&(String, i64)>,
) -> Result<Vec<Candidate>> {
    // Точная дата полного перевода уже проверена в transfer_repeat. Близкая
    // дата требует решения; сравниваем оба счёта и суммы по обеим сторонам.
    if t.kind == "transfer" {
        let mut stmt = conn.prepare_cached(
            "SELECT id FROM transactions WHERE type = 'transfer' AND status = 'cleared'
             AND account_id = ?1 AND to_account_id = ?2 AND amount = ?3 AND to_amount = ?4
             AND abs(julianday(date) - julianday(?5)) BETWEEN 1 AND ?6
             ORDER BY abs(julianday(date) - julianday(?5)), created_at, id",
        )?;
        let found = stmt.query_map(
            params![
                t.account_id,
                t.to_account_id,
                t.amount,
                t.to_amount.unwrap_or(t.amount),
                t.date,
                SAME_DAYS
            ],
            |row| {
                Ok(Candidate {
                    id: row.get(0)?,
                    split_id: None,
                    transfer: true,
                })
            },
        )?;
        return Ok(found.collect::<rusqlite::Result<_>>()?);
    }
    let mut out = Vec::new();
    let near = "abs(julianday(t.date) - julianday(?3)) <= ?4";
    let free = format!("t.status = 'cleared' AND t.import_id IS NULL
         AND NOT EXISTS (SELECT 1 FROM import_links l WHERE l.transaction_id = t.id AND l.account_id = ?1)
         AND NOT EXISTS (SELECT 1 FROM bank_legs b WHERE b.transaction_id = {} AND b.account_id = ?1)", crate::bank_analytics::ANCHOR);
    // Обычная операция того же типа.
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id FROM transactions t
         WHERE t.account_id = ?1 AND t.type = ?2 AND t.amount = ?5 AND t.split_id IS NULL
           AND {near} AND {free}
           AND (?6 IS NOT 0 OR NOT t.unpaired_own_transfer)
           AND (?6 IS NOT 1 OR (NOT t.refund AND t.debt_id IS NULL AND t.spread_months IS NULL
                AND NOT EXISTS (SELECT 1 FROM transactions r WHERE r.refund_of=t.id)))
         ORDER BY abs(julianday(t.date) - julianday(?3)), t.created_at, t.id"
    ))?;
    for id in stmt.query_map(
        params![
            t.account_id,
            t.kind,
            t.date,
            SAME_DAYS,
            t.amount,
            unpaired_own
        ],
        |r| r.get::<_, String>(0),
    )? {
        out.push(Candidate {
            id: id?,
            split_id: None,
            transfer: false,
        });
    }
    // У строки с возвратом должен остаться допустимый расход. В частности,
    // совпадение суммы в окне ±3 дня не делает более позднюю запись покупкой.
    if let Some((date, amount)) = refund {
        let mut eligible = conn.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM transactions t WHERE t.id=?1 AND t.date<=?2
                AND t.debt_id IS NULL AND t.spread_months IS NULL AND NOT t.refund
                AND t.amount-coalesce((SELECT sum(r.amount) FROM transactions r
                                       WHERE r.refund_of=t.id),0)>=?3)",
        )?;
        let mut purchases = Vec::new();
        for candidate in out {
            if !reserved.is_some_and(|ids| ids.contains(&candidate.id))
                && eligible
                    .query_row(params![candidate.id, date, amount], |r| r.get::<_, bool>(0))?
            {
                purchases.push(candidate);
            }
        }
        return Ok(purchases);
    }
    // Разбитый чек: сумма частей равна сумме строки.
    if t.kind == "expense" && unpaired_own != Some(true) {
        let mut stmt = conn.prepare(&format!(
            "SELECT min(t.id), t.split_id FROM transactions t
             WHERE t.account_id = ?1 AND t.type = ?2 AND t.split_id IS NOT NULL
               AND {near} AND {free}
             GROUP BY t.split_id HAVING sum(t.amount) = ?5"
        ))?;
        for r in stmt.query_map(
            params![t.account_id, t.kind, t.date, SAME_DAYS, t.amount],
            |r| {
                Ok(Candidate {
                    id: r.get(0)?,
                    split_id: r.get(1)?,
                    transfer: false,
                })
            },
        )? {
            out.push(r?);
        }
    }
    // Записанный вручную перевод между своими счетами: списание — сторона
    // «откуда», поступление — сторона «куда».
    let side = if t.kind == "expense" {
        "t.account_id = ?1 AND t.amount = ?5"
    } else {
        "t.to_account_id = ?1 AND t.to_amount = ?5"
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id FROM transactions t
         WHERE t.type = 'transfer' AND {side} AND ?2 IN ('expense', 'income')
           AND {near} AND {free}"
    ))?;
    for id in stmt.query_map(
        params![t.account_id, t.kind, t.date, SAME_DAYS, t.amount],
        |r| r.get::<_, String>(0),
    )? {
        out.push(Candidate {
            id: id?,
            split_id: None,
            transfer: true,
        });
    }
    if let Some(reserved) = reserved {
        out.retain(|candidate| {
            !reserved.contains(candidate.split_id.as_ref().unwrap_or(&candidate.id))
        });
    }
    Ok(out)
}

pub(crate) fn has_owner_match(conn: &Connection, input: &TxnInput) -> Result<bool> {
    Ok(!candidates(conn, input, None, None, None)?.is_empty())
}

fn candidate_key<'a>(input: &'a TxnInput, candidate: &'a Candidate) -> (&'a str, &'a str) {
    (
        &input.account_id,
        candidate.split_id.as_deref().unwrap_or(&candidate.id),
    )
}

/// Запомнить у записи `c` строку выписки `t` (у разбитого чека — у всех частей).
fn link(
    conn: &Connection,
    c: &Candidate,
    t: &TxnInput,
    source_payee: Option<&str>,
    import_id: &str,
    auto: bool,
) -> Result<()> {
    let occupied: bool = conn.query_row(
        "SELECT EXISTS (
           SELECT 1 FROM import_links l JOIN transactions old ON old.id = l.transaction_id
           WHERE l.account_id = ?2 AND (old.id = ?1 OR old.split_id = ?3)
         )",
        params![c.id, t.account_id, c.split_id],
        |r| r.get(0),
    )?;
    if occupied {
        return invalid("запись уже связана с другой строкой выписки на этом счёте");
    }
    let bank_payee = match source_payee {
        // Идентификатор строки профиля уже содержит исходное имя и безопасно
        // переносится как есть. Пустое имя остаётся совместимо со старыми ключами.
        Some(raw)
            if raw.is_empty()
                || raw.starts_with(crate::csv_import::profiles::SOURCE_KEY_PREFIX)
                || raw.starts_with(RAW_LINK_PREFIX) =>
        {
            Cow::Borrowed(raw)
        }
        Some(raw) => Cow::Owned(format!("{RAW_LINK_PREFIX}{raw}")),
        None => Cow::Borrowed(t.payee.as_deref().unwrap_or("")),
    };
    // Все части чека добавляются одной командой. Конфликт отменяет вставку целиком.
    let changed = conn.execute(
        "INSERT INTO import_links
           (transaction_id, account_id, import_id, kind, bank_date, bank_amount, bank_payee, auto)
         SELECT id, ?2, ?3, ?4, ?5, ?6, ?7, ?8 FROM transactions
         WHERE id = ?1 OR split_id = ?9",
        params![
            c.id,
            t.account_id,
            import_id,
            t.kind,
            t.date,
            t.amount,
            bank_payee.as_ref(),
            auto,
            c.split_id,
        ],
    )?;
    if changed == 0 {
        return invalid("запись для связи изменилась. Проверьте выписку снова");
    }
    // Старые предложения больше не могут занять уже связанную сторону.
    conn.execute(
        "WITH linked_group AS (SELECT id FROM transactions WHERE id = ?1 OR split_id = ?3)
         DELETE FROM import_suggestions
         WHERE (kind = 'same' AND old_id IN (SELECT id FROM linked_group)
                AND new_id IN (SELECT id FROM transactions WHERE account_id = ?2))
            OR (kind = 'transfer' AND (old_id IN (SELECT id FROM linked_group)
                                   OR new_id IN (SELECT id FROM linked_group)))",
        params![c.id, t.account_id, c.split_id],
    )?;
    Ok(())
}

/// Кандидаты к каждой строке и можно ли связать её саму. Ищутся до вставки:
/// строки этой же выписки ими не бывают.
fn plan(
    conn: &Connection,
    bank: bool,
    inputs: &[TxnInput],
    reserved: &ReservedSources,
    unpaired_own: &[bool],
) -> Result<Vec<(Vec<Candidate>, bool)>> {
    if !bank {
        return Ok(vec![(Vec::new(), false); inputs.len()]);
    }
    let found: Vec<Vec<Candidate>> = inputs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            if reserved.time_conflicts.contains_key(&i) {
                // Это другая банковская строка или повтор. Не привязываем
                // её автоматически к соседней ручной покупке.
                return Ok(Vec::new());
            }
            candidates(
                conn,
                t,
                reserved.occupied.get(&t.account_id),
                if reserved.review_owners.contains(&i) || reserved.manual_owners.contains(&i) {
                    None
                } else {
                    Some(unpaired_own.get(i) == Some(&true))
                },
                reserved.refunds.get(&i),
            )
        })
        .collect::<Result<_>>()?;
    let mut claims = HashMap::new();
    for (input, list) in inputs.iter().zip(&found) {
        for candidate in list {
            *claims.entry(candidate_key(input, candidate)).or_insert(0) += 1;
            // Обе стороны похожего полного перевода требуют разбора. Другая
            // строка не может автоматически занять списание или зачисление.
            if let Some(to) = input.to_account_id.as_deref() {
                *claims.entry((to, candidate.id.as_str())).or_insert(0) += 1;
            }
        }
    }
    let sure: Vec<bool> = found
        .iter()
        .zip(inputs)
        .enumerate()
        .map(|(i, (list, input))| {
            input.kind != "transfer"
                && !reserved.review_owners.contains(&i)
                && !reserved.manual_owners.contains(&i)
                && unpaired_own.get(i) != Some(&true)
                && list.len() == 1
                && !list[0].transfer
                && claims[&candidate_key(input, &list[0])] == 1
        })
        .collect();
    Ok(found.into_iter().zip(sure).collect())
}

/// Что будет со строкой выписки при загрузке (для предпросмотра).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Mark {
    New,
    /// Свяжется сама с этой записью: «19.10 · Продукты».
    Link(String, Box<Side>),
    /// До записи нужно выбрать, что сделать с этой строкой.
    Doubt(usize, Vec<Side>),
}

pub(crate) fn marks(
    conn: &Connection,
    bank: bool,
    inputs: &[TxnInput],
    reserved: &ReservedSources,
    unpaired_own: &[bool],
) -> Result<Vec<Mark>> {
    plan(conn, bank, inputs, reserved, unpaired_own)?
        .into_iter()
        .enumerate()
        .map(|(i, (list, sure))| {
            if let Some(&count) = reserved.time_conflicts.get(&i) {
                return Ok(Mark::Doubt(count, Vec::new()));
            }
            Ok(match (list.first(), sure) {
                (Some(c), true) => {
                    let s = side(conn, &c.id)?;
                    let what = s
                        .category
                        .as_ref()
                        .or(s.payee.as_ref())
                        .cloned()
                        .unwrap_or_else(|| match s.parts {
                            0 => "перевод".into(),
                            n => format!("чек из {n} частей"),
                        });
                    let d = &s.date;
                    Mark::Link(format!("{}.{} · {what}", &d[8..10], &d[5..7]), Box::new(s))
                }
                (None, _) => Mark::New,
                (Some(_), false) => {
                    let examples = list
                        .iter()
                        .take(MAX_CANDIDATES)
                        .map(|c| {
                            let mut matched = side(conn, &c.id)?;
                            if reserved.manual_owners.contains(&i) {
                                matched.link_blocked_reason =
                                    owner_link_problem(conn, c, unpaired_own[i])?;
                            }
                            Ok(matched)
                        })
                        .collect::<Result<Vec<_>>>()?;
                    Mark::Doubt(list.len(), examples)
                }
            })
        })
        .collect()
}

/// Сохранить операции импорта одной записью истории. `inputs` — строки, которых
/// ещё нет в базе; `skipped` — сколько строк пропущено как повтор. `bank` —
/// выписка банка: только её строки сопоставляются с ручными записями (CSV по
/// шаблону — это уже свои записи). Вызывать внутри транзакции.
pub fn save(
    conn: &Connection,
    origin: Origin,
    file_name: &str,
    bank: Option<&str>,
    inputs: &[TxnInput],
    skipped: usize,
) -> Result<Saved> {
    save_with_raw(conn, origin, file_name, bank, inputs, &[], skipped)
}

/// То же, что [`save`]; `raws[i]` — текст получателя строки `inputs[i]` в
/// выписке до правил или внутренний ключ строки CSV. Он запоминается как ключ
/// повтора: новое правило или правка записи не вернут ту же строку в импорт.
pub fn save_with_raw(
    conn: &Connection,
    origin: Origin,
    file_name: &str,
    bank: Option<&str>,
    inputs: &[TxnInput],
    raws: &[Option<String>],
    skipped: usize,
) -> Result<Saved> {
    save_entries(
        conn,
        origin,
        file_name,
        bank,
        ImportEntries {
            inputs,
            raws,
            transfer_sides: &[],
            exclusions: &[],
            unpaired_own: &[],
            purchase_keys: &[],
            skipped,
            reserved: &ReservedSources::default(),
            review: None,
        },
    )
}

pub(crate) struct ImportEntries<'a> {
    pub(crate) inputs: &'a [TxnInput],
    pub(crate) transfer_sides: &'a [Vec<BankSide>],
    pub(crate) unpaired_own: &'a [bool],
    pub(crate) raws: &'a [Option<String>],
    pub(crate) exclusions: &'a [Option<ImportedExclusion>],
    pub(crate) purchase_keys: &'a [Option<String>],
    pub(crate) skipped: usize,
    pub(crate) reserved: &'a ReservedSources,
    pub(crate) review: Option<BankReview<'a>>,
}

/// Исходная сторона банковского перевода. Выписка может содержать обе стороны.
pub(crate) struct BankSide {
    pub(crate) account_id: String,
    pub(crate) kind: &'static str,
    pub(crate) payee: String,
}

pub(crate) fn save_transfer_sides(
    conn: &Connection,
    import_id: &str,
    id: &str,
    date: &str,
    amount: i64,
    sides: &[BankSide],
) -> Result<()> {
    for side in sides {
        conn.execute(
            "INSERT INTO import_links
                (transaction_id, account_id, import_id, kind, bank_date, bank_amount, bank_payee, auto)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)
             ON CONFLICT(transaction_id,account_id) DO NOTHING",
            params![id, side.account_id, import_id, side.kind, date, amount, side.payee],
        )?;
    }
    Ok(())
}

pub(crate) struct BankReview<'a> {
    pub(crate) lines: &'a [usize],
    pub(crate) decisions: &'a BankImportDecisions,
}

enum WriteDecision<'a> {
    Add,
    Skip,
    Link(&'a Candidate, bool),
}

fn write_decisions<'a>(
    inputs: &'a [TxnInput],
    found: &'a [(Vec<Candidate>, bool)],
    review: Option<&BankReview<'_>>,
    reserved: &ReservedSources,
) -> Result<Vec<WriteDecision<'a>>> {
    let mut used_candidates = HashSet::new();
    let mut decisions_used = 0;
    let choices = inputs
        .iter()
        .zip(found)
        .enumerate()
        .map(|(i, (input, (candidates, sure)))| {
            let choice = if reserved.time_conflicts.contains_key(&i) {
                decisions_used += 1;
                match review.and_then(|r| r.decisions.get(&r.lines[i])) {
                    Some(BankImportDecision::Add) => WriteDecision::Add,
                    Some(BankImportDecision::Skip) => WriteDecision::Skip,
                    _ => return invalid(BANK_REVIEW_REQUIRED),
                }
            } else if *sure {
                WriteDecision::Link(&candidates[0], true)
            } else if let Some(review) = review.filter(|_| !candidates.is_empty()) {
                decisions_used += 1;
                match review.decisions.get(&review.lines[i]) {
                    Some(BankImportDecision::Add) => WriteDecision::Add,
                    Some(BankImportDecision::Skip) => WriteDecision::Skip,
                    Some(BankImportDecision::Link { transaction_id }) => {
                        if input.kind == "transfer" {
                            return invalid("для полного перевода выберите добавление или пропуск");
                        }
                        let candidate = candidates
                            .iter()
                            .take(MAX_CANDIDATES)
                            .find(|candidate| &candidate.id == transaction_id)
                            .ok_or_else(|| {
                                Error::Validation(
                                    "выбранное совпадение изменилось. Проверьте выписку снова"
                                        .into(),
                                )
                            })?;
                        WriteDecision::Link(candidate, false)
                    }
                    None | Some(BankImportDecision::RememberSkip) => {
                        return invalid(BANK_REVIEW_REQUIRED)
                    }
                }
            } else if input.kind == "transfer" && !candidates.is_empty() {
                return invalid(BANK_REVIEW_REQUIRED);
            } else {
                WriteDecision::Add
            };
            if let WriteDecision::Link(candidate, _) = &choice {
                let first_use = used_candidates.insert(candidate_key(input, candidate));
                if !first_use {
                    return invalid("одна операция уже выбрана для другой строки выписки");
                }
            }
            Ok(choice)
        })
        .collect::<Result<Vec<_>>>()?;
    if review.is_some_and(|review| review.decisions.len() != decisions_used) {
        return invalid("действия не соответствуют строкам выписки. Проверьте её снова");
    }
    Ok(choices)
}

pub(crate) fn save_entries(
    conn: &Connection,
    origin: Origin,
    file_name: &str,
    bank: Option<&str>,
    entries: ImportEntries<'_>,
) -> Result<Saved> {
    let ImportEntries {
        inputs,
        raws,
        transfer_sides,
        unpaired_own,
        exclusions,
        purchase_keys,
        skipped,
        reserved,
        review,
    } = entries;
    let found = plan(conn, bank.is_some(), inputs, reserved, unpaired_own)?;
    let decisions = write_decisions(inputs, &found, review.as_ref(), reserved)?;
    let skipped = skipped
        + decisions
            .iter()
            .filter(|d| matches!(d, WriteDecision::Skip))
            .count();
    let import_id = ids::new_id();
    let now = time::now_utc();
    conn.execute(
        "INSERT INTO import_batches (id, created_at, origin, file_name, bank, skipped)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            import_id,
            now,
            origin.key(),
            file_name,
            bank,
            skipped as i64
        ],
    )?;
    let mut out = Saved {
        import_id: import_id.clone(),
        ..Default::default()
    };
    let mut new_ids = Vec::new();
    for (i, ((t, (list, _)), decision)) in inputs.iter().zip(&found).zip(decisions).enumerate() {
        let source_payee = raws.get(i).and_then(Option::as_deref);
        let raw = source_payee.or(t.payee.as_deref());
        match decision {
            WriteDecision::Link(candidate, automatic) => {
                let confirm_own = !automatic
                    && reserved.review_owners.contains(&i)
                    && !candidate.transfer
                    && conn.query_row(
                        "SELECT unpaired_own_transfer FROM transactions WHERE id=?1",
                        [&candidate.id],
                        |r| r.get::<_, bool>(0),
                    )?;
                if reserved.manual_owners.contains(&i) || confirm_own {
                    set_linked_owner(conn, &import_id, candidate, confirm_own || unpaired_own[i])?;
                } else if unpaired_own.get(i) == Some(&true) && !candidate.transfer {
                    remember_linked_owner(conn, &import_id, &candidate.id, true)?;
                    transactions::set_own_flag(conn, &candidate.id, true)?;
                }
                link(conn, candidate, t, source_payee, &import_id, automatic)?;
                if let Some(review) = &review {
                    out.statement_ids
                        .push((review.lines[i], candidate.id.clone()));
                }
                out.linked += 1;
                continue;
            }
            WriteDecision::Skip => continue,
            WriteDecision::Add => {}
        }
        let id = transactions::create(conn, t)?;
        if let Some(review) = &review {
            out.statement_ids.push((review.lines[i], id.clone()));
        }
        let assign_batch = match exclusions.get(i).copied().flatten() {
            Some(ImportedExclusion::Individual) => {
                "UPDATE transactions SET import_id = ?2, spending_excluded = 1 WHERE id = ?1"
            }
            // Выгрузка журнала переносит операции. Правила целевого бюджета задаёт пользователь.
            Some(ImportedExclusion::Category) => {
                "UPDATE transactions SET import_id = ?2, spending_excluded = NOT EXISTS (
                    SELECT 1 FROM categories c LEFT JOIN categories p ON p.id = c.parent_id
                    WHERE c.id = transactions.category_id AND (c.spending_excluded OR p.spending_excluded)
                 ) WHERE id = ?1"
            }
            None => "UPDATE transactions SET import_id = ?2 WHERE id = ?1",
        };
        conn.execute(assign_batch, params![id, import_id])?;
        if unpaired_own.get(i) == Some(&true) {
            transactions::set_own_flag(conn, &id, true)?;
        }
        // Ключ строки банка: повтор узнаётся и после правки записи (B3).
        conn.execute(
            "INSERT OR REPLACE INTO import_keys
               (transaction_id, account_id, kind, bank_date, bank_amount, bank_payee)
             VALUES (?1, ?2, ?3, ?4, ?5, coalesce(?6, ''))",
            params![id, t.account_id, t.kind, t.date, t.amount, raw],
        )?;
        out.added += 1;
        if let Some(sides) = transfer_sides.get(i) {
            save_transfer_sides(conn, &import_id, &id, &t.date, t.amount, sides)?;
        }
        if let Some(Some(key)) = purchase_keys.get(i) {
            conn.execute(
                "UPDATE import_keys SET source_purchase_key = ?2 WHERE transaction_id = ?1",
                params![id, key],
            )?;
        }
        if review.is_none() {
            for c in list.iter().take(MAX_CANDIDATES) {
                suggest(conn, &import_id, "same", &id, &c.id, &now)?;
                out.suggested += 1;
            }
        }
        // Перевод уже записан переводом: вторую сторону искать не нужно.
        if list.is_empty() && bank.is_some() && t.kind != "transfer" {
            new_ids.push((id, t));
        }
    }
    // Две стороны перевода: списание с одного своего счёта и поступление той
    // же суммы на другой в пределах двух дней. Всегда на подтверждение.
    if !new_ids.is_empty() {
        let refunds = refund_sides(conn)?;
        for (id, t) in &new_ids {
            for other in transfer_candidates(conn, id, t, &refunds)? {
                if suggest(conn, &import_id, "transfer", id, &other, &now)? {
                    out.suggested += 1;
                }
            }
        }
    }
    conn.execute(
        "UPDATE import_batches SET added = ?2, linked = ?3 WHERE id = ?1",
        params![import_id, out.added as i64, out.linked as i64],
    )?;
    Ok(out)
}

/// Неподходящее совпадение остаётся в списке для разбора: иначе строка
/// загрузилась бы второй раз. Проверка общая для предпросмотра и записи.
fn owner_link_problem(
    conn: &Connection,
    candidate: &Candidate,
    own: bool,
) -> Result<Option<&'static str>> {
    const CONFLICT: &str =
        "В журнале уже указан другой владелец. Проверьте перевод или выберите другую запись.";
    if candidate.transfer {
        return Ok((!own).then_some(CONFLICT));
    }
    let (ineligible, conflict): (bool, bool) = conn.query_row(
        "SELECT t.split_id IS NOT NULL OR t.debt_id IS NOT NULL OR t.refund OR t.spread_months IS NOT NULL
            OR EXISTS(SELECT 1 FROM transactions r WHERE r.refund_of=t.id),
            t.unpaired_own_transfer<>?2 AND (t.unpaired_own_transfer OR
            EXISTS(SELECT 1 FROM transfer_decisions WHERE transaction_id=t.id))
         FROM transactions t WHERE t.id=?1",
        params![candidate.id, own],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(if ineligible {
        Some("У чека, долга, распределённой операции или покупки с возвратом нельзя изменить владельца перевода.")
    } else {
        conflict.then_some(CONFLICT)
    })
}

/// При явном выборе владельца или подтверждении ручного своего перевода
/// банковская аналитика получает тот же ответ, что и журнал.
fn set_linked_owner(
    conn: &Connection,
    import_id: &str,
    candidate: &Candidate,
    own: bool,
) -> Result<()> {
    if let Some(reason) = owner_link_problem(conn, candidate, own)? {
        return invalid(reason);
    }
    if candidate.transfer {
        return Ok(());
    }
    remember_linked_owner(conn, import_id, &candidate.id, own)?;
    transactions::set_own_flag(conn, &candidate.id, own)?;
    conn.execute(
        "INSERT INTO transfer_decisions(transaction_id,account_id,by_rule)
         SELECT id,account_id,0 FROM transactions WHERE id=?1
         ON CONFLICT(transaction_id) DO UPDATE SET by_rule=0",
        [&candidate.id],
    )?;
    Ok(())
}

/// Записать возможное совпадение; пара, уже предложенная в любом порядке, не
/// повторяется. `true` — записано.
fn suggest(
    conn: &Connection,
    import_id: &str,
    kind: &str,
    new_id: &str,
    old_id: &str,
    now: &str,
) -> Result<bool> {
    let known: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM import_suggestions
          WHERE (new_id = ?1 AND old_id = ?2) OR (new_id = ?2 AND old_id = ?1))",
        params![new_id, old_id],
        |r| r.get(0),
    )?;
    if known {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO import_suggestions (id, import_id, kind, new_id, old_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![ids::new_id(), import_id, kind, new_id, old_id, now],
    )?;
    Ok(true)
}

/// Объединение в перевод удаляет обе записи. Защищаем также возможные покупки,
/// пока пользователь выбирает, к какой из них относится зачисление.
fn refund_sides(conn: &Connection) -> Result<HashSet<String>> {
    let mut ids = conn
        .prepare(
            "SELECT id FROM transactions WHERE refund
             UNION ALL SELECT refund_of FROM transactions WHERE refund_of IS NOT NULL
             UNION ALL SELECT credit_id FROM statement_refund_credits WHERE decision='ask'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    for choice in crate::bank_import::late_refunds::choices(conn)? {
        ids.extend(choice.purchases.into_iter().map(|p| p.id));
    }
    Ok(ids)
}

/// Противоположная операция той же суммы на другом своём счёте в той же валюте.
fn transfer_candidates(
    conn: &Connection,
    id: &str,
    t: &TxnInput,
    refunds: &HashSet<String>,
) -> Result<Vec<String>> {
    if refunds.contains(id) {
        return Ok(Vec::new());
    }
    let opposite = if t.kind == "expense" {
        "income"
    } else {
        "expense"
    };
    let mut stmt = conn.prepare(
        "SELECT t.id FROM transactions t
         JOIN accounts a ON a.id = t.account_id
         JOIN accounts me ON me.id = ?1
         WHERE t.type = ?2 AND t.amount = ?3 AND t.account_id <> ?1 AND t.id <> ?4
           AND a.currency_code = me.currency_code AND a.type <> 'debt'
           AND t.status = 'cleared' AND t.split_id IS NULL AND t.debt_id IS NULL
           AND NOT EXISTS (SELECT 1 FROM import_links l WHERE l.transaction_id = t.id)
           AND abs(julianday(t.date) - julianday(?5)) <= ?6
         ORDER BY abs(julianday(t.date) - julianday(?5))",
    )?;
    let rows = stmt.query_map(
        params![t.account_id, opposite, t.amount, id, t.date, TRANSFER_DAYS],
        |r| r.get(0),
    )?;
    Ok(rows
        .filter(|row| !row.as_ref().is_ok_and(|id| refunds.contains(id)))
        .take(MAX_CANDIDATES)
        .collect::<rusqlite::Result<_>>()?)
}

// ---------- История ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub id: String,
    pub created_at: String,
    pub origin: String,
    pub file_name: String,
    pub bank: Option<String>,
    /// Сколько было при импорте.
    pub added: i64,
    pub linked: i64,
    pub skipped: i64,
    /// Сколько операций импорта сейчас в базе.
    pub present: i64,
    /// Из них изменены после импорта.
    pub edited: i64,
    /// Совпадения, ждущие подтверждения.
    pub pending: i64,
    pub undone_at: Option<String>,
}

pub fn history(conn: &Connection, limit: i64) -> Result<Vec<Batch>> {
    let mut pending = HashMap::new();
    for (_, row) in pending_rows(conn, None)? {
        *pending.entry(row.import_id).or_insert(0_i64) += 1;
    }
    let mut stmt = conn.prepare(
        "SELECT b.id, b.created_at, b.origin, b.file_name, b.bank, b.added, b.linked, b.skipped,
                (SELECT count(*) FROM transactions t WHERE t.import_id = b.id),
                (SELECT count(*) FROM transactions t WHERE t.import_id = b.id AND t.updated_at <> t.created_at),
                b.undone_at
         FROM import_batches b ORDER BY b.created_at DESC, b.rowid DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
        let id = r.get::<_, String>(0)?;
        Ok(Batch {
            pending: pending.get(&id).copied().unwrap_or_default(),
            id,
            created_at: r.get(1)?,
            origin: r.get(2)?,
            file_name: r.get(3)?,
            bank: r.get(4)?,
            added: r.get(5)?,
            linked: r.get(6)?,
            skipped: r.get(7)?,
            present: r.get(8)?,
            edited: r.get(9)?,
            undone_at: r.get(10)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// Человек удаляет операции (`filter` — условие на `t`, параметр `?1`):
/// строки банка, из которых они загружены или с которыми связаны, запоминаются,
/// чтобы следующая выписка за тот же период не вернула удалённое. Разбитый чек
/// — одна строка банка. Вызывается до удаления.
pub(crate) fn remember_deleted(conn: &Connection, filter: &str, param: &str) -> Result<()> {
    let anchor = crate::bank_analytics::ANCHOR;
    conn.execute(
        &format!(
            "INSERT INTO import_deleted (id, account_id, kind, bank_date, bank_amount, bank_payee,
                                         to_account_id, deleted_at, source_stamp)
             SELECT lower(hex(randomblob(16))), account_id, kind, bank_date, bank_amount, bank_payee,
                    to_account_id, ?2, source_stamp
             FROM (SELECT k.account_id, k.kind, k.bank_date, k.bank_amount, k.bank_payee,
                          CASE WHEN k.kind = 'transfer' THEN t.to_account_id END AS to_account_id,
                          b.source_stamp
                   FROM import_keys k JOIN transactions t ON t.id = k.transaction_id
                   LEFT JOIN bank_legs b ON b.transaction_id = {anchor} AND b.account_id = k.account_id
                   WHERE {filter}
                   GROUP BY coalesce(t.split_id, t.id)
                   UNION ALL
                   SELECT l.account_id, l.kind, l.bank_date, l.bank_amount, l.bank_payee,
                          CASE WHEN t.type = 'transfer' THEN
                            CASE WHEN t.account_id = l.account_id THEN t.to_account_id ELSE t.account_id END
                          END, b.source_stamp
                   FROM import_links l JOIN transactions t ON t.id = l.transaction_id
                   LEFT JOIN bank_legs b ON b.transaction_id = {anchor} AND b.account_id = l.account_id
                   WHERE {filter}
                   GROUP BY coalesce(t.split_id, t.id), l.account_id, l.kind,
                            l.bank_date, l.bank_amount, l.bank_payee)"
        ),
        params![param, time::now_utc()],
    )?;
    Ok(())
}

/// Отменить импорт: удалить добавленные им операции и забыть связи и
/// совпадения. Ручные записи, с которыми связались строки, остаются как есть.
/// Возвращает число удалённых операций.
pub fn undo(conn: &Connection, import_id: &str) -> Result<usize> {
    let undone: Option<Option<String>> = conn
        .query_row(
            "SELECT undone_at FROM import_batches WHERE id = ?1",
            [import_id],
            |r| r.get(0),
        )
        .optional()?;
    match undone {
        None => return Err(Error::NotFound("импорт")),
        Some(Some(_)) => return invalid("этот импорт уже отменён"),
        Some(None) => {}
    }
    crate::bank_import::late_refunds::undo(conn, import_id)?;
    conn.execute(
        "DELETE FROM bank_leg_versions WHERE import_id = ?1",
        [import_id],
    )?;
    unconvert(conn, import_id)?;
    unmerge(conn, import_id)?;
    conn.execute(
        "DELETE FROM import_suggestions WHERE import_id = ?1",
        [import_id],
    )?;
    conn.execute("DELETE FROM import_links WHERE import_id = ?1", [import_id])?;
    conn.execute(
        "DELETE FROM tbank_roundings WHERE import_id=?1",
        [import_id],
    )?;
    let n = conn.execute("DELETE FROM transactions WHERE import_id = ?1", [import_id])?;
    conn.execute(
        "UPDATE import_batches SET undone_at = ?2 WHERE id = ?1",
        params![import_id, time::now_utc()],
    )?;
    Ok(n)
}

// ---------- Совпадения на подтверждение ----------

/// Одна сторона совпадения, как её видно в списке.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Side {
    pub id: String,
    pub unpaired_own_transfer: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_blocked_reason: Option<&'static str>,
    #[serde(rename = "type")]
    pub kind: String,
    pub date: String,
    pub amount: i64,
    pub account_id: String,
    pub account: String,
    pub to_account: Option<String>,
    pub to_account_id: Option<String>,
    pub to_amount: Option<i64>,
    pub to_currency: Option<String>,
    pub currency: String,
    pub category: Option<String>,
    pub payee: Option<String>,
    pub note: Option<String>,
    /// Частей разбитого чека (0 — обычная операция).
    pub parts: i64,
    pub tags: i64,
    /// Добавлена импортом (а не записана вручную).
    pub imported: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub id: String,
    pub import_id: String,
    /// `same` — одна и та же операция, `transfer` — две стороны перевода.
    pub kind: String,
    /// Строка выписки.
    pub new: Side,
    /// Запись, с которой её предлагается связать.
    pub old: Side,
}

pub(crate) fn side(conn: &Connection, id: &str) -> Result<Side> {
    conn.query_row(
        "SELECT t.id, t.type, t.date,
                CASE WHEN t.split_id IS NULL THEN t.amount
                     ELSE (SELECT sum(p.amount) FROM transactions p WHERE p.split_id = t.split_id) END,
                t.account_id, a.name, ta.name, a.currency_code,
                CASE WHEN t.split_id IS NULL THEN c.name END, t.payee, t.note,
                CASE WHEN t.split_id IS NULL THEN 0
                     ELSE (SELECT count(*) FROM transactions p WHERE p.split_id = t.split_id) END,
                (SELECT count(*) FROM transaction_tags g WHERE g.transaction_id = t.id),
                t.import_id IS NOT NULL, t.to_account_id, t.to_amount, ta.currency_code, t.unpaired_own_transfer
         FROM transactions t
         JOIN accounts a ON a.id = t.account_id
         LEFT JOIN accounts ta ON ta.id = t.to_account_id
         LEFT JOIN categories c ON c.id = t.category_id
         WHERE t.id = ?1",
        [id],
        |r| {
            Ok(Side {
                id: r.get(0)?,
                link_blocked_reason: None,
                kind: r.get(1)?,
                date: r.get(2)?,
                amount: r.get(3)?,
                account_id: r.get(4)?,
                account: r.get(5)?,
                to_account: r.get(6)?,
                currency: r.get(7)?,
                category: r.get(8)?,
                payee: r.get(9)?,
                note: r.get(10)?,
                parts: r.get(11)?,
                tags: r.get(12)?,
                imported: r.get(13)?,
                to_account_id: r.get(14)?,
                to_amount: r.get(15)?,
                to_currency: r.get(16)?,
                unpaired_own_transfer: r.get(17)?,
            })
        },
    )
    .optional()?
    .ok_or(Error::NotFound("операция"))
}

/// В истории и в списке на проверку должны быть одни и те же предложения.
fn pending_rows(conn: &Connection, import_id: Option<&str>) -> Result<Vec<(String, Row)>> {
    let mut stmt = conn.prepare(
        "SELECT import_id, kind, new_id, old_id, id FROM import_suggestions
         WHERE ?1 IS NULL OR import_id=?1
         ORDER BY created_at DESC, rowid",
    )?;
    let mut rows = stmt
        .query_map([import_id], |r| Ok((r.get(4)?, read_suggestion(r)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if rows.iter().any(|(_, row)| row.kind == "transfer") {
        let refunds = refund_sides(conn)?;
        rows.retain(|(_, row)| {
            row.kind != "transfer"
                || !(refunds.contains(&row.new_id) || refunds.contains(&row.old_id))
        });
    }
    Ok(rows)
}

pub(crate) fn pending_count(conn: &Connection, import_id: &str) -> Result<usize> {
    Ok(pending_rows(conn, Some(import_id))?.len())
}

/// Совпадения, ждущие подтверждения, новые сверху.
pub fn suggestions(conn: &Connection) -> Result<Vec<Suggestion>> {
    pending_rows(conn, None)?
        .into_iter()
        .map(|(id, row)| {
            Ok(Suggestion {
                id,
                import_id: row.import_id,
                kind: row.kind,
                new: side(conn, &row.new_id)?,
                old: side(conn, &row.old_id)?,
            })
        })
        .collect()
}

struct Row {
    import_id: String,
    kind: String,
    new_id: String,
    old_id: String,
}

fn read_suggestion(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        import_id: r.get(0)?,
        kind: r.get(1)?,
        new_id: r.get(2)?,
        old_id: r.get(3)?,
    })
}

fn suggestion(conn: &Connection, id: &str) -> Result<Row> {
    conn.query_row(
        "SELECT import_id, kind, new_id, old_id FROM import_suggestions WHERE id = ?1",
        [id],
        read_suggestion,
    )
    .optional()?
    .ok_or(Error::NotFound("совпадение"))
}

/// Данные строки банка у операции, добавленной импортом.
fn as_input(conn: &Connection, id: &str) -> Result<TxnInput> {
    Ok(conn.query_row(
        "SELECT type, date, account_id, amount, payee FROM transactions WHERE id = ?1",
        [id],
        |r| {
            Ok(TxnInput {
                kind: r.get(0)?,
                date: r.get(1)?,
                account_id: r.get(2)?,
                amount: r.get(3)?,
                category_id: None,
                to_account_id: None,
                to_amount: None,
                payee: r.get(4)?,
                note: None,
            })
        },
    )?)
}

fn imported_payee(conn: &Connection, id: &str, input: &TxnInput) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT bank_payee FROM import_keys
             WHERE transaction_id = ?1 AND account_id = ?2 AND kind = ?3",
            params![id, input.account_id, input.kind],
            |row| row.get(0),
        )
        .optional()?)
}

/// Подтвердить совпадение. `same`: операция из выписки удаляется, её строка
/// банка запоминается у ручной записи (категории, части чека, теги и заметки
/// не меняются). `transfer`: две операции становятся одним переводом между
/// своими счетами. Возвращает id оставшейся операции.
pub fn accept(conn: &Connection, id: &str) -> Result<String> {
    let s = suggestion(conn, id)?;
    let bank = as_input(conn, &s.new_id)?;
    if s.kind == "same" {
        let split_id: Option<String> = conn.query_row(
            "SELECT split_id FROM transactions WHERE id = ?1",
            [&s.old_id],
            |r| r.get(0),
        )?;
        let old = Candidate {
            id: s.old_id.clone(),
            split_id,
            transfer: false,
        };
        let source = imported_payee(conn, &s.new_id, &bank)?;
        link(conn, &old, &bank, source.as_deref(), &s.import_id, false)?;
        crate::bank_analytics::move_to(conn, &s.new_id, &s.old_id)?;
        // Что успели прикрепить к строке выписки, переходит к ручной записи.
        carry_attached(conn, &s.new_id, &s.old_id)?;
        conn.execute(
            "INSERT OR IGNORE INTO transaction_tags (transaction_id, tag_id)
             SELECT ?2, tag_id FROM transaction_tags WHERE transaction_id = ?1",
            params![s.new_id, s.old_id],
        )?;
        conn.execute("DELETE FROM transactions WHERE id = ?1", [&s.new_id])?;
        conn.execute(
            "UPDATE import_batches SET added = added - 1, linked = linked + 1 WHERE id = ?1",
            [&s.import_id],
        )?;
        return Ok(s.old_id);
    }
    let refunds = refund_sides(conn)?;
    if refunds.contains(&s.new_id) || refunds.contains(&s.old_id) {
        return invalid("одна из сторон связана с возвратом и не может стать переводом");
    }
    let occupied: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM import_links WHERE transaction_id IN (?1, ?2))",
        params![s.new_id, s.old_id],
        |r| r.get(0),
    )?;
    if occupied {
        return invalid("одна из сторон перевода уже связана со строкой выписки");
    }
    let other = as_input(conn, &s.old_id)?;
    let (out, into, out_id, into_id) = if bank.kind == "expense" {
        (&bank, &other, &s.new_id, &s.old_id)
    } else {
        (&other, &bank, &s.old_id, &s.new_id)
    };
    let notes: Vec<String> = conn
        .prepare("SELECT note FROM transactions WHERE id IN (?1, ?2) AND coalesce(note, '') <> ''")?
        .query_map(params![out_id, into_id], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let transfer = transactions::create(
        conn,
        &TxnInput {
            kind: "transfer".into(),
            date: out.date.clone(),
            account_id: out.account_id.clone(),
            amount: out.amount,
            category_id: None,
            to_account_id: Some(into.account_id.clone()),
            to_amount: Some(into.amount),
            payee: None,
            note: (!notes.is_empty()).then(|| notes.join("; ")),
        },
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO transaction_tags (transaction_id, tag_id)
         SELECT ?1, tag_id FROM transaction_tags WHERE transaction_id IN (?2, ?3)",
        params![transfer, out_id, into_id],
    )?;
    // Стороны, пришедшие из выписок, запоминаются у перевода: повторная выписка
    // их не добавит.
    for (side_id, input) in [(out_id, out), (into_id, into)] {
        let from: Option<String> = conn.query_row(
            "SELECT import_id FROM transactions WHERE id = ?1",
            [side_id],
            |r| r.get(0),
        )?;
        if let Some(import_id) = from {
            let c = Candidate {
                id: transfer.clone(),
                split_id: None,
                transfer: true,
            };
            let source = imported_payee(conn, side_id, input)?;
            link(conn, &c, input, source.as_deref(), &import_id, false)?;
            conn.execute(
                "UPDATE import_batches SET added = added - 1, linked = linked + 1 WHERE id = ?1",
                [&import_id],
            )?;
        }
    }
    for side_id in [out_id, into_id] {
        remember_side(conn, &transfer, side_id)?;
        carry_attached(conn, side_id, &transfer)?;
        crate::bank_analytics::move_to(conn, side_id, &transfer)?;
    }
    conn.execute(
        "DELETE FROM transactions WHERE id IN (?1, ?2)",
        params![out_id, into_id],
    )?;
    Ok(transfer)
}

/// Колонки `transactions`, как они есть в этой версии базы.
fn txn_columns(conn: &Connection) -> Result<Vec<String>> {
    Ok(conn
        .prepare("SELECT name FROM pragma_table_info('transactions')")?
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?)
}

// Нужны и реквизиты до автокатегории, и факт уточнения владельца (включая
// отрицательный ответ). Смена типа или удаление строки очищают эти связи.
const SOURCE_KEYS: &str = "(SELECT json_group_array(json_object(
    'account_id', account_id, 'kind', kind, 'bank_date', bank_date, 'bank_amount', bank_amount,
    'bank_payee', bank_payee, 'source_purchase_key', source_purchase_key))
    FROM import_keys WHERE transaction_id = t.id)";
const OWNER_SOURCE: &str = "(SELECT by_rule FROM transfer_decisions
    WHERE transaction_id=t.id AND account_id=t.account_id)";
// SQLite 3.54 снимает подтип JSON с результата скалярного подзапроса.
// Явно передаём массивы в json_object, иначе json_each при отмене получит
// одну строку со всем списком вместо отдельных идентификаторов.
const ATTACHED_IDS: &str = "'notes', json((SELECT json_group_array(id) FROM notes
    WHERE transaction_id = t.id)),
    'occurrences', json((SELECT json_group_array(id) FROM reminder_occurrences
    WHERE transaction_id = t.id))";

/// В старом снимке свойства нет. В новом null означает отсутствие ответа,
/// 0 — ручное решение, 1 — решение по правилу на дату импорта.
fn restore_owner(conn: &Connection, id: &str, attached: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM transfer_decisions WHERE transaction_id=?1
         AND json_type(?2,'$.ownerSource') IS NOT NULL",
        params![id, attached],
    )?;
    conn.execute(
        "INSERT INTO transfer_decisions(transaction_id,account_id,by_rule)
         SELECT id,account_id,json_extract(?2,'$.ownerSource') FROM transactions
         WHERE id=?1 AND json_extract(?2,'$.ownerSource') IS NOT NULL",
        params![id, attached],
    )?;
    Ok(())
}

fn restore_keys(conn: &Connection, id: &str, source: &str, path: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO import_keys
           (transaction_id, account_id, kind, bank_date, bank_amount, bank_payee, source_purchase_key)
         SELECT ?1, json_extract(value, '$.account_id'), json_extract(value, '$.kind'),
                json_extract(value, '$.bank_date'), json_extract(value, '$.bank_amount'),
                json_extract(value, '$.bank_payee'), json_extract(value, '$.source_purchase_key')
         FROM json_each(?2, ?3)",
        params![id, source, path],
    )?;
    Ok(())
}

/// Отмена может восстановить исходное зачисление раньше даты объединённого перевода.
pub fn undo_checked(conn: &mut Connection, id: &str, approval: Option<&str>) -> Result<usize> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let guard = crate::reconciliation::edits::ImportGuard::read(&tx)?;
    let count = undo(&tx, id)?;
    guard.check_undo(&tx, id, approval)?;
    tx.commit()?;
    Ok(count)
}

/// Запомнить сторону перевода целиком (все колонки и теги) перед удалением.
fn remember_side(conn: &Connection, transfer: &str, side_id: &str) -> Result<()> {
    let fields = txn_columns(conn)?
        .iter()
        .map(|c| format!("'{c}', \"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(
        &format!(
            "INSERT INTO import_merges (transfer_id, side_id, import_id, row_json, tags_json,
                                        attached_json)
             SELECT ?1, id, import_id, json_object({fields}),
                    (SELECT json_group_array(tag_id) FROM transaction_tags
                     WHERE transaction_id = t.id),
                    json_object(
                      'ownerSource', {OWNER_SOURCE},
                      'keys', json({SOURCE_KEYS}),
                      {ATTACHED_IDS})
             FROM transactions t WHERE id = ?2"
        ),
        params![transfer, side_id],
    )?;
    Ok(())
}

/// Заметки и отметки «оплачено» у напоминаний переходят к другой операции:
/// при удалении `from` связь иначе обнулится (ON DELETE SET NULL).
pub(crate) fn carry_attached(conn: &Connection, from: &str, to: &str) -> Result<()> {
    for table in ["notes", "reminder_occurrences"] {
        conn.execute(
            &format!("UPDATE {table} SET transaction_id = ?2 WHERE transaction_id = ?1"),
            params![from, to],
        )?;
    }
    Ok(())
}

/// Связи строк банка и предложения сопоставления у частей чека, который
/// записывается заново (`receipts::update`), переходят к новым частям.
pub(crate) fn carry_matches(conn: &Connection, old: &[String], new: &[String]) -> Result<()> {
    for o in old {
        for n in new {
            conn.execute(
                "INSERT OR IGNORE INTO import_links
                   (transaction_id, account_id, import_id, kind, bank_date, bank_amount,
                    bank_payee, auto)
                 SELECT ?2, account_id, import_id, kind, bank_date, bank_amount, bank_payee, auto
                 FROM import_links WHERE transaction_id = ?1",
                params![o, n],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO import_keys
                   (transaction_id, account_id, kind, bank_date, bank_amount, bank_payee)
                 SELECT ?2, account_id, kind, bank_date, bank_amount, bank_payee
                 FROM import_keys WHERE transaction_id = ?1",
                params![o, n],
            )?;
        }
        if let Some(anchor) = new.iter().max() {
            conn.execute(
                "UPDATE OR IGNORE import_suggestions SET old_id = ?2 WHERE old_id = ?1",
                params![o, anchor],
            )?;
        }
        // У чека один источник. Временное сосуществование старых и новых
        // частей не должно подставить старый id при выборе нового владельца.
        if let Some(anchor) = new.iter().min() {
            conn.execute(
                "UPDATE tbank_roundings SET purchase_id=?2 WHERE purchase_id=?1",
                params![o, anchor],
            )?;
            crate::bank_inclusion::move_to(conn, o, anchor, None)?;
            conn.execute(
                "UPDATE bank_leg_versions SET transaction_id = ?2 WHERE transaction_id = ?1",
                params![o, anchor],
            )?;
            let (from, to): (String, String) = conn.query_row(
                "SELECT old.account_id, new.account_id FROM transactions old, transactions new WHERE old.id=?1 AND new.id=?2",
                params![o, anchor],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            crate::bank_inclusion::change_account(conn, anchor, &from, &to)?;
        }
    }
    Ok(())
}

/// Колонки `transactions` и выражения, достающие их из сохранённого
/// `row_json`. Необязательная ссылка на то, что успели удалить (событие,
/// правило повтора, категорию, второй счёт), возвращается пустой, а не ломает отмену.
fn restore_exprs(conn: &Connection) -> Result<(Vec<String>, Vec<String>)> {
    let cols = txn_columns(conn)?;
    let fks: Vec<(String, String, String)> = conn
        .prepare("SELECT \"from\", \"table\", \"to\" FROM pragma_foreign_key_list('transactions')")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let values = cols
        .iter()
        .map(|c| {
            let v = format!("json_extract(row_json, '$.\"{c}\"')");
            // Снимки до схем 33 и 38 не содержат этих обязательных флагов.
            if c == "spending_excluded" || c == "unpaired_own_transfer" {
                return format!("coalesce({v}, 0)");
            }
            match fks.iter().find(|(from, _, _)| from == c) {
                Some((_, table, to)) if c != "account_id" => format!(
                    "CASE WHEN EXISTS (SELECT 1 FROM \"{table}\" WHERE \"{to}\" = {v}) THEN {v} END"
                ),
                _ => v,
            }
        })
        .collect();
    let names = cols.iter().map(|c| format!("\"{c}\"")).collect();
    Ok((names, values))
}

/// Привязка меняет только решение. Сумма, заметка и теги ручной записи
/// могут измениться после загрузки и не должны участвовать в её отмене.
fn remember_linked_owner(conn: &Connection, import_id: &str, id: &str, own: bool) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO import_converts(import_id,transaction_id,kind,from_import,row_json,attached_json)
             SELECT ?1,t.id,'update',t.import_id,
                    json_object('account_id',t.account_id,'type',t.type,'unpaired_own_transfer',t.unpaired_own_transfer),
                    json_object('ownerSource',{OWNER_SOURCE},'linkedOwner',?3)
             FROM transactions t WHERE t.id=?2"
        ),
        params![import_id, id, own],
    )?;
    Ok(())
}

fn restore_linked_owner(
    conn: &Connection,
    import_id: &str,
    id: &str,
    attached: &str,
) -> Result<()> {
    // Если после привязки изменили сам ответ, тип или счёт, этот выбор
    // важнее прежнего снимка. До схемы 43 при привязке запись сохраняли
    // только перед установкой «Свой», поэтому для таких снимков ожидаем 1.
    let restored = conn.execute(
        "UPDATE transactions AS t SET unpaired_own_transfer=json_extract(c.row_json,'$.unpaired_own_transfer')
         FROM import_converts AS c
         WHERE c.import_id=?1 AND c.transaction_id=?2 AND t.id=c.transaction_id
           AND t.account_id=json_extract(c.row_json,'$.account_id') AND t.type=json_extract(c.row_json,'$.type')
           AND t.debt_id IS NULL AND NOT t.refund AND t.split_id IS NULL AND t.spread_months IS NULL
           AND t.unpaired_own_transfer=coalesce(json_extract(c.attached_json,'$.linkedOwner'),1)",
        params![import_id, id],
    )?;
    if restored == 1 {
        restore_owner(conn, id, attached)?;
    }
    // unconvert и undo удалят снимок и связь вместе с остальными строками загрузки.
    Ok(())
}

/// Снимок операции перед тем, как свежая выписка её изменит (см. [`convert_to_transfer`]).
fn remember_convert(
    conn: &Connection,
    import_id: &str,
    id: &str,
    kind: &str,
    into: Option<&str>,
) -> Result<()> {
    let fields = txn_columns(conn)?
        .iter()
        .map(|c| format!("'{c}', \"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(
        &format!(
            "INSERT INTO import_converts (import_id, transaction_id, kind, into_id, from_import,
                                          row_json, tags_json, attached_json, keys_json)
             SELECT ?1, id, ?3, ?4, import_id, json_object({fields}),
                    (SELECT json_group_array(tag_id) FROM transaction_tags
                     WHERE transaction_id = t.id),
                    json_object(
                      'ownerSource', {OWNER_SOURCE},
                      {ATTACHED_IDS}),
                    {SOURCE_KEYS}
             FROM transactions t WHERE id = ?2"
        ),
        params![import_id, id, kind, into],
    )?;
    Ok(())
}

/// Свежая выписка `import_id`: запись `id`, загруженная раньше расходом или
/// доходом, становится переводом `t` (заметка, теги и история остаются).
/// `absorb` — вторая сторона того же перевода, загруженная раньше отдельно:
/// она входит в перевод (её заметка, теги и прикреплённое переходят к нему),
/// а её строка банка остаётся узнаваемой. «Отменить импорт» вернёт обе как были.
pub(crate) fn convert_to_transfer(
    conn: &Connection,
    import_id: &str,
    id: &str,
    mut t: TxnInput,
    absorb: Option<&str>,
) -> Result<()> {
    remember_convert(conn, import_id, id, "update", None)?;
    let note_of = |id: &str| -> Result<Option<String>> {
        Ok(conn
            .query_row("SELECT note FROM transactions WHERE id = ?1", [id], |r| {
                r.get::<_, Option<String>>(0)
            })?
            .filter(|n| !n.trim().is_empty()))
    };
    let mut notes: Vec<String> = note_of(id)?.into_iter().collect();
    if let Some(b) = absorb {
        remember_convert(conn, import_id, b, "absorb", Some(id))?;
        notes.extend(note_of(b)?);
        conn.execute(
            "INSERT OR IGNORE INTO import_links
               (transaction_id, account_id, import_id, kind, bank_date, bank_amount, bank_payee, auto)
             SELECT ?1, account_id, ?2, kind, bank_date, bank_amount, bank_payee, 1
             FROM import_keys WHERE transaction_id = ?3",
            params![id, import_id, b],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO transaction_tags (transaction_id, tag_id)
             SELECT ?1, tag_id FROM transaction_tags WHERE transaction_id = ?2",
            params![id, b],
        )?;
        carry_attached(conn, b, id)?;
        crate::bank_analytics::move_to(conn, b, id)?;
        conn.execute("DELETE FROM transactions WHERE id = ?1", [b])?;
    }
    t.note = (!notes.is_empty()).then(|| notes.join("; "));
    transactions::update(conn, id, &t)
}

/// Пары (колонка, выражение из `row_json`) для возврата операции, кроме `id`.
fn restore_set(conn: &Connection) -> Result<Vec<(String, String)>> {
    let (names, values) = restore_exprs(conn)?;
    Ok(names
        .into_iter()
        .zip(values)
        .filter(|(n, _)| n != "\"id\"")
        .collect())
}

/// Запись `id`, которую выписка `import_id` сделала переводом, — снова как была.
/// Связи строк банка, добавленные вместе со второй стороной, уходят.
fn restore_update(conn: &Connection, import_id: &str, id: &str) -> Result<()> {
    let snapshot: Option<(String, String, bool)> = conn
        .query_row(
            "SELECT tags_json, attached_json, json_type(attached_json,'$.linkedOwner') IS NOT NULL
                OR (from_import IS NULL AND EXISTS (
                    SELECT 1 FROM import_links l WHERE l.import_id=?1 AND l.transaction_id=?2
                    AND l.account_id=json_extract(row_json,'$.account_id') AND l.kind=json_extract(row_json,'$.type')))
             FROM import_converts
             WHERE import_id = ?1 AND transaction_id = ?2 AND kind = 'update'",
            params![import_id, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((tags, attached, linked_owner)) = snapshot else {
        return Ok(());
    };
    if linked_owner {
        return restore_linked_owner(conn, import_id, id, &attached);
    }
    let set = restore_set(conn)?;
    let cols = set
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let vals = set
        .iter()
        .map(|(_, v)| v.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(
        &format!(
            "UPDATE transactions SET ({cols}) = (SELECT {vals} FROM import_converts
               WHERE import_id = ?1 AND transaction_id = ?2) WHERE id = ?2"
        ),
        params![import_id, id],
    )?;
    restore_owner(conn, id, &attached)?;
    // Теги, пришедшие со второй стороной, уходят вместе с ней.
    // После возврата исходной записи у неё может остаться только своя
    // сторона банка. Вторая уже возвращена своей операции либо отменена.
    conn.execute(
        "DELETE FROM bank_leg_versions WHERE transaction_id = ?1
         AND account_id <> (SELECT account_id FROM transactions WHERE id = ?1)",
        [id],
    )?;
    conn.execute(
        "DELETE FROM operation_inclusion WHERE transaction_id = ?1
         AND account_id <> (SELECT account_id FROM transactions WHERE id = ?1)",
        [id],
    )?;
    conn.execute(
        "DELETE FROM transaction_tags WHERE transaction_id = ?1
           AND tag_id NOT IN (SELECT value FROM json_each(?2))",
        params![id, tags],
    )?;
    conn.execute(
        "DELETE FROM import_links WHERE transaction_id = ?1 AND import_id = ?2",
        params![id, import_id],
    )?;
    conn.execute(
        "DELETE FROM import_converts WHERE import_id = ?1 AND transaction_id = ?2",
        params![import_id, id],
    )?;
    Ok(())
}

/// Вторая сторона `side`, вошедшая в перевод при выписке `import_id`, — снова
/// отдельной записью (с тегами, ключом строки банка и прикреплённым).
fn restore_absorb(conn: &Connection, import_id: &str, side: &str) -> Result<()> {
    let set = restore_set(conn)?;
    let row: Option<(String, String, String, Option<String>)> = conn
        .query_row(
            "SELECT tags_json, attached_json, keys_json, into_id FROM import_converts
             WHERE import_id = ?1 AND transaction_id = ?2 AND kind = 'absorb'",
            params![import_id, side],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((tags, attached, keys, into)) = row else {
        return Ok(());
    };
    let names = std::iter::once("\"id\"".to_string())
        .chain(set.iter().map(|(n, _)| n.clone()))
        .collect::<Vec<_>>()
        .join(", ");
    let vals = std::iter::once("transaction_id".to_string())
        .chain(set.iter().map(|(_, v)| v.clone()))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(
        &format!(
            "INSERT INTO transactions ({names})
             SELECT {vals} FROM import_converts WHERE import_id = ?1 AND transaction_id = ?2"
        ),
        params![import_id, side],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO transaction_tags (transaction_id, tag_id)
         SELECT ?1, value FROM json_each(?2) WHERE value IN (SELECT id FROM tags)",
        params![side, tags],
    )?;
    restore_keys(conn, side, &keys, "$")?;
    restore_owner(conn, side, &attached)?;
    // Заметки и отметки «оплачено» возвращаются, только если их не перевесили
    // с перевода на другую операцию.
    for (table, key) in [("notes", "notes"), ("reminder_occurrences", "occurrences")] {
        conn.execute(
            &format!(
                "UPDATE {table} SET transaction_id = ?1
                 WHERE id IN (SELECT value FROM json_each(?2, '$.{key}'))
                   AND transaction_id IS ?3"
            ),
            params![side, attached, into],
        )?;
    }
    // Ключ этой стороны больше не нужен у перевода.
    if let Some(into) = into {
        crate::bank_analytics::restore_account_side(conn, &into, side)?;
        conn.execute(
            "DELETE FROM import_links WHERE transaction_id = ?1 AND import_id = ?2",
            params![into, import_id],
        )?;
    }
    conn.execute(
        "DELETE FROM import_converts WHERE import_id = ?1 AND transaction_id = ?2",
        params![import_id, side],
    )?;
    Ok(())
}

/// Отмена импорта `import_id` и записи, которые свежие выписки делали переводами:
/// - его собственные преобразования возвращаются как были (вошедшая в перевод
///   вторая сторона — тоже, если её импорт не отменён);
/// - перевод, сделанный из записи этого импорта, уходит вместе с ней, а вошедшая
///   в него сторона другого, действующего импорта возвращается;
/// - сторона этого импорта, вошедшая в перевод другой выписки, уходит, а перевод
///   снова становится записью, какой был.
fn unconvert(conn: &Connection, import_id: &str) -> Result<()> {
    let list = |sql: &str| -> Result<Vec<(String, String, String)>> {
        Ok(conn
            .prepare(sql)?
            .query_map([import_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?)
    };
    let alive = |from: Option<String>| -> Result<bool> {
        Ok(match from {
            None => true,
            Some(f) if f == import_id => false,
            Some(f) => conn
                .query_row(
                    "SELECT undone_at IS NULL FROM import_batches WHERE id = ?1",
                    [&f],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(false),
        })
    };
    let from_of = |c: &str, id: &str| -> Result<Option<String>> {
        Ok(conn.query_row(
            "SELECT from_import FROM import_converts WHERE import_id = ?1 AND transaction_id = ?2",
            params![c, id],
            |r| r.get(0),
        )?)
    };
    // Свои преобразования: сначала стороны (пока перевод ещё есть), потом записи.
    for (c, id, kind) in list(
        "SELECT import_id, transaction_id, kind FROM import_converts WHERE import_id = ?1
         ORDER BY kind = 'update'",
    )? {
        if kind == "absorb" && alive(from_of(&c, &id)?)? {
            restore_absorb(conn, &c, &id)?;
        } else if kind == "update" {
            restore_update(conn, &c, &id)?;
        }
    }
    // Перевод из записи этого импорта: сторона другого импорта возвращается.
    for (c, id, _) in list(
        "SELECT a.import_id, a.transaction_id, a.kind FROM import_converts a
         JOIN transactions t ON t.id = a.into_id
         WHERE a.kind = 'absorb' AND t.import_id = ?1",
    )? {
        if alive(from_of(&c, &id)?)? {
            restore_absorb(conn, &c, &id)?;
        }
    }
    // Сторона этого импорта в чужом переводе: перевод снова запись, как была.
    for (c, into, _) in list(
        "SELECT import_id, into_id, kind FROM import_converts
         WHERE kind = 'absorb' AND from_import = ?1 AND into_id IS NOT NULL",
    )? {
        restore_update(conn, &c, &into)?;
    }
    conn.execute(
        "DELETE FROM import_converts WHERE import_id = ?1 OR from_import = ?1
            OR transaction_id IN (SELECT id FROM transactions WHERE import_id = ?1)",
        [import_id],
    )?;
    Ok(())
}

/// Отмена импорта, одна сторона которого вошла в объединённый перевод:
/// перевод удаляется, а сторона другой выписки (если её импорт не отменён) или
/// ручная запись возвращается как была.
fn unmerge(conn: &Connection, import_id: &str) -> Result<()> {
    let transfers: Vec<String> = conn
        .prepare("SELECT DISTINCT transfer_id FROM import_merges WHERE import_id = ?1")?
        .query_map([import_id], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let (names, values) = restore_exprs(conn)?;
    let (names, values) = (names.join(", "), values.join(", "));
    for transfer in transfers {
        let back: Vec<(String, Option<String>, String, String)> = conn
            .prepare(
                "SELECT m.side_id, m.import_id, m.tags_json, m.attached_json FROM import_merges m
                 LEFT JOIN import_batches b ON b.id = m.import_id
                 WHERE m.transfer_id = ?1
                   AND (m.import_id IS NULL OR (m.import_id <> ?2 AND b.undone_at IS NULL))",
            )?
            .query_map(params![transfer, import_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        for (side, from, tags, attached) in &back {
            conn.execute(
                &format!(
                    "INSERT INTO transactions ({names})
                     SELECT {values} FROM import_merges WHERE transfer_id = ?1 AND side_id = ?2"
                ),
                params![transfer, side],
            )?;
            crate::bank_analytics::restore_account_side(conn, &transfer, side)?;
            restore_keys(conn, side, attached, "$.keys")?;
            restore_owner(conn, side, attached)?;
            conn.execute(
                "INSERT OR IGNORE INTO transaction_tags (transaction_id, tag_id)
                 SELECT ?1, value FROM json_each(?2) WHERE value IN (SELECT id FROM tags)",
                params![side, tags],
            )?;
            // Заметки и отметки «оплачено», если их не перевесили на другое.
            for (table, key) in [("notes", "notes"), ("reminder_occurrences", "occurrences")] {
                conn.execute(
                    &format!(
                        "UPDATE {table} SET transaction_id = ?1
                         WHERE transaction_id = ?2
                           AND id IN (SELECT value FROM json_each(?3, '$.{key}'))"
                    ),
                    params![side, transfer, attached],
                )?;
            }
            if let Some(from) = from {
                conn.execute(
                    "UPDATE import_batches SET added = added + 1, linked = linked - 1 WHERE id = ?1",
                    [from],
                )?;
            }
        }
        // Связи строк банка и сохранённые стороны уходят вместе с переводом.
        conn.execute("DELETE FROM transactions WHERE id = ?1", [&transfer])?;
    }
    Ok(())
}

/// Это разные операции: предложение больше не показывается.
pub fn reject(conn: &Connection, id: &str) -> Result<()> {
    suggestion(conn, id)?;
    conn.execute("DELETE FROM import_suggestions WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, AccountInput};
    use crate::storage::Storage;

    #[test]
    fn one_bank_side_cannot_satisfy_two_review_decisions() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let food = cat(c, "Питание");
        let purchase = op("expense", "2026-10-17", &card, 100, &food, "ручная запись");
        let existing = transactions::create(c, &purchase).unwrap();
        let inputs = [
            op("expense", "2026-10-16", &card, 100, &food, "из банка 1"),
            op("expense", "2026-10-18", &card, 100, &food, "из банка 2"),
        ];
        let link = || BankImportDecision::Link {
            transaction_id: existing.clone(),
        };
        let write = |decisions: &BankImportDecisions| {
            save_entries(
                c,
                Origin::Manual,
                "выписка.csv",
                Some("Т-Банк"),
                ImportEntries {
                    inputs: &inputs,
                    raws: &[],
                    transfer_sides: &[],
                    exclusions: &[],
                    unpaired_own: &[],
                    purchase_keys: &[],
                    skipped: 0,
                    reserved: &ReservedSources::default(),
                    review: Some(BankReview {
                        lines: &[2, 3],
                        decisions,
                    }),
                },
            )
        };
        let saved = write(&[(2, link()), (3, link())].into());
        assert!(saved.unwrap_err().to_string().contains("уже выбрана"));
        let batches: i64 = c
            .query_row("SELECT count(*) FROM import_batches", [], |r| r.get(0))
            .unwrap();
        assert_eq!(batches, 0);

        let saved = write(&[(2, link()), (3, BankImportDecision::Add)].into()).unwrap();
        assert_eq!((saved.added, saved.linked, saved.suggested), (1, 1, 0));
    }

    #[test]
    fn legacy_reviews_cannot_replace_or_remove_an_existing_bank_link() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let savings = account(c, "Копилка");
        let food = cat(c, "Питание");
        let income = cat(c, "Заработная плата");
        let purchase = op("expense", "2026-10-17", &card, 100, &food, "ручная");
        let manual = transactions::create(c, &purchase).unwrap();
        let old_rows = [
            op(
                "expense",
                "2026-10-16",
                &card,
                100,
                &food,
                "из старой выписки",
            ),
            op("income", "2026-10-17", &savings, 100, &income, "зачисление"),
        ];
        let old = save(c, Origin::Manual, "старая.csv", None, &old_rows, 0).unwrap();
        let archived_row = |account: &str| {
            c.query_row(
                "SELECT id FROM transactions WHERE import_id = ?1 AND account_id = ?2",
                params![old.import_id, account],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
        };
        let same = archived_row(&card);
        let other = archived_row(&savings);
        let old_proposals = || {
            for (kind, new) in [("same", &same), ("transfer", &other)] {
                assert!(suggest(c, &old.import_id, kind, new, &manual, &time::now_utc()).unwrap());
            }
        };
        old_proposals();
        let fresh = [op(
            "expense",
            "2026-10-18",
            &card,
            100,
            &food,
            "из новой выписки",
        )];
        let saved = save_entries(
            c,
            Origin::Manual,
            "новая.csv",
            Some("Т-Банк"),
            ImportEntries {
                inputs: &fresh,
                raws: &[],
                transfer_sides: &[],
                exclusions: &[],
                unpaired_own: &[],
                purchase_keys: &[],
                skipped: 0,
                reserved: &ReservedSources::default(),
                review: Some(BankReview {
                    lines: &[2],
                    decisions: &BankImportDecisions::new(),
                }),
            },
        )
        .unwrap();
        assert_eq!((saved.added, saved.linked), (0, 1));
        assert!(suggestions(c).unwrap().is_empty());
        assert!(
            !transfer_candidates(c, &other, &old_rows[1], &refund_sides(c).unwrap())
                .unwrap()
                .contains(&manual)
        );

        // Такая устаревшая очередь могла сохраниться в базе до обновления.
        old_proposals();
        for suggestion in suggestions(c).unwrap() {
            assert!(accept(c, &suggestion.id)
                .unwrap_err()
                .to_string()
                .contains("уже связана"));
        }
        assert_eq!(count(c), 3);
        let retained: String = c
            .query_row(
                "SELECT import_id FROM import_links WHERE transaction_id = ?1 AND account_id = ?2",
                params![manual, card],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(retained, saved.import_id);
    }

    #[test]
    fn linking_one_transfer_side_keeps_suggestions_for_the_other_side() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let savings = account(c, "Копилка");
        let expense = op(
            "expense",
            "2026-10-17",
            &card,
            100,
            &cat(c, "Питание"),
            "списание",
        );
        let income = op(
            "income",
            "2026-10-17",
            &savings,
            100,
            &cat(c, "Заработная плата"),
            "зачисление",
        );
        let transfer = transactions::create(
            c,
            &TxnInput {
                kind: "transfer".into(),
                category_id: None,
                to_account_id: Some(savings.clone()),
                ..expense.clone()
            },
        )
        .unwrap();
        let old = save(
            c,
            Origin::Manual,
            "старая.csv",
            None,
            &[expense.clone(), income],
            0,
        )
        .unwrap();
        for account in [&card, &savings] {
            let old_row: String = c
                .query_row(
                    "SELECT id FROM transactions WHERE import_id = ?1 AND account_id = ?2",
                    params![old.import_id, account],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(suggest(
                c,
                &old.import_id,
                "same",
                &old_row,
                &transfer,
                &time::now_utc()
            )
            .unwrap());
        }
        let linked = save_entries(
            c,
            Origin::Manual,
            "новая.csv",
            Some("Т-Банк"),
            ImportEntries {
                inputs: &[expense],
                raws: &[],
                exclusions: &[],
                purchase_keys: &[],
                transfer_sides: &[],
                unpaired_own: &[],
                skipped: 0,
                reserved: &ReservedSources::default(),
                review: Some(BankReview {
                    lines: &[2],
                    decisions: &[(
                        2,
                        BankImportDecision::Link {
                            transaction_id: transfer.clone(),
                        },
                    )]
                    .into(),
                }),
            },
        )
        .unwrap();
        assert_eq!(linked.linked, 1);
        let pending = suggestions(c).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].new.account_id, savings);
        assert_eq!(accept(c, &pending[0].id).unwrap(), transfer);
        let sides: i64 = c
            .query_row(
                "SELECT count(*) FROM import_links WHERE transaction_id = ?1",
                [&transfer],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sides, 2);
    }

    fn account(c: &Connection, name: &str) -> String {
        accounts::create(
            c,
            &AccountInput {
                name: name.into(),
                kind: "debit".into(),
                currency_code: "RUB".into(),
                opening_balance: 0,
                opening_date: "2026-01-01".into(),
                credit_limit: None,
                include_in_total: true,
                invest_kind: None,
            },
        )
        .unwrap()
    }

    fn cat(c: &Connection, name: &str) -> String {
        c.query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| {
            r.get(0)
        })
        .unwrap()
    }

    fn op(kind: &str, date: &str, acc: &str, amount: i64, cat: &str, payee: &str) -> TxnInput {
        TxnInput {
            kind: kind.into(),
            date: date.into(),
            account_id: acc.into(),
            amount,
            category_id: Some(cat.into()),
            to_account_id: None,
            to_amount: None,
            payee: Some(payee.into()),
            note: None,
        }
    }

    fn count(c: &Connection) -> i64 {
        c.query_row("SELECT count(*) FROM transactions", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn manual_entry_is_linked_and_kept() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let food = cat(c, "Питание");
        let other = cat(c, "Прочие расходы");
        let mut manual = op("expense", "2026-10-19", &card, 125_000, &food, "Питание");
        manual.note = Some("на неделю".into());
        let mine = transactions::create(c, &manual).unwrap();

        let bank = op(
            "expense",
            "2026-10-20",
            &card,
            125_000,
            &other,
            "PYATEROCHKA 1250",
        );
        let preview = marks(
            c,
            true,
            std::slice::from_ref(&bank),
            &ReservedSources::default(),
            &[],
        )
        .unwrap();
        assert!(matches!(preview.as_slice(), [Mark::Link(label, record)]
            if label == "19.10 · Питание" && record.id == mine && record.amount == 125_000));
        let r = save(
            c,
            Origin::Manual,
            "выписка.pdf",
            Some("Сбер"),
            std::slice::from_ref(&bank),
            0,
        )
        .unwrap();
        assert_eq!((r.added, r.linked, r.suggested), (0, 1, 0));
        assert_eq!(count(c), 1, "покупка одна");
        let (cat_id, note): (String, String) = c
            .query_row(
                "SELECT category_id, note FROM transactions WHERE id = ?1",
                [&mine],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((cat_id, note.as_str()), (food, "на неделю"));
        // Повторная выписка узнаёт строку по связи.
        assert!(crate::bank_import::exists(c, &bank).unwrap());
        let h = history(c, 10).unwrap();
        assert_eq!((h[0].added, h[0].linked, h[0].present), (0, 1, 0));
    }

    #[test]
    fn split_receipt_and_manual_transfer_are_matched() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Карта");
        let save_acc = account(db.conn(), "Накопительный");
        let food = cat(db.conn(), "Питание");
        let other = cat(db.conn(), "Прочие расходы");
        crate::receipts::create(
            db.conn_mut(),
            &crate::receipts::ReceiptInput {
                date: "2026-10-05".into(),
                account_id: card.clone(),
                payee: Some("Ашан".into()),
                note: None,
                total: 300_000,
                parts: vec![
                    crate::receipts::PartInput {
                        category_id: food.clone(),
                        amount: 200_000,
                        note: None,
                    },
                    crate::receipts::PartInput {
                        category_id: other.clone(),
                        amount: 100_000,
                        note: None,
                    },
                ],
                tags: Vec::new(),
                event_id: None,
            },
        )
        .unwrap();
        let c = db.conn();
        let transfer = transactions::create(
            c,
            &TxnInput {
                kind: "transfer".into(),
                date: "2026-10-10".into(),
                account_id: card.clone(),
                amount: 1_000_000,
                category_id: None,
                to_account_id: Some(save_acc.clone()),
                to_amount: Some(1_000_000),
                payee: None,
                note: None,
            },
        )
        .unwrap();
        let matched_side = side(c, &transfer).unwrap();
        assert_eq!(
            matched_side.to_account_id.as_deref(),
            Some(save_acc.as_str())
        );
        assert_eq!(matched_side.to_amount, Some(1_000_000));
        assert_eq!(matched_side.to_currency.as_deref(), Some("RUB"));
        let before = count(c);
        let rows = [
            op("expense", "2026-10-06", &card, 300_000, &other, "AUCHAN"),
            op(
                "expense",
                "2026-10-10",
                &card,
                1_000_000,
                &other,
                "Перевод между счетами",
            ),
        ];
        let r = save(c, Origin::Manual, "t.csv", Some("Т-Банк"), &rows, 0).unwrap();
        assert_eq!((r.added, r.linked, r.suggested), (1, 1, 1));
        let suggestion = suggestions(c)
            .unwrap()
            .into_iter()
            .find(|s| s.old.id == transfer)
            .unwrap();
        accept(c, &suggestion.id).unwrap();
        assert_eq!(count(c), before);
        let links: i64 = c
            .query_row("SELECT count(*) FROM import_links", [], |r| r.get(0))
            .unwrap();
        assert_eq!(links, 3, "обе части чека и перевод");
    }

    #[test]
    fn doubtful_matches_wait_and_can_be_accepted() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let cafe = cat(c, "Общепит");
        let other = cat(c, "Прочие расходы");
        let coffee = op("expense", "2026-10-02", &card, 25_000, &cafe, "Кофе");
        let mine = transactions::create(c, &coffee).unwrap();
        crate::tags::set_for(c, &mine, &["работа".to_string()]).unwrap();
        // Два одинаковых кофе в выписке, а записан один: какой из них — неясно.
        let a = op("expense", "2026-10-02", &card, 25_000, &other, "KOFEMANIYA");
        let b = op("expense", "2026-10-03", &card, 25_000, &other, "KOFEMANIYA");
        let r = save_with_raw(
            c,
            Origin::Folder,
            "a.csv",
            Some("Т-Банк"),
            &[a, b],
            &[
                Some("KOFEMANIYA STORE A".into()),
                Some("KOFEMANIYA STORE B".into()),
            ],
            0,
        )
        .unwrap();
        assert_eq!((r.added, r.linked, r.suggested), (2, 0, 2));
        let list = suggestions(c).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].old.tags, 1);
        let kept = accept(c, &list[0].id).unwrap();
        assert_eq!(kept, mine);
        let original = if list[0].new.date == "2026-10-02" {
            "KOFEMANIYA STORE A"
        } else {
            "KOFEMANIYA STORE B"
        };
        let key: String = c
            .query_row(
                "SELECT bank_payee FROM import_links WHERE transaction_id = ?1",
                [&kept],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(key.strip_prefix(RAW_LINK_PREFIX), Some(original));
        assert!(
            suggestions(c).unwrap().is_empty(),
            "второе предложение к той же записи убрано"
        );
        assert_eq!(count(c), 2, "своя запись с тегом + второй кофе");
        let h = history(c, 1).unwrap();
        assert_eq!((h[0].added, h[0].linked), (1, 1));
    }

    #[test]
    fn refunds_and_possible_purchases_cannot_be_merged_as_transfers() {
        for ambiguous in [false, true] {
            let mut db = Storage::open_in_memory().unwrap();
            crate::categories::seed_defaults(db.conn()).unwrap();
            let card = account(db.conn(), "Карта");
            let other = account(db.conn(), "Запас");
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("выписка.csv");
            let header = "Имя счёта;Дата операции;Сумма операции;Валюта операции;Категория;Описание;Учёт в аналитике\n";
            let mut purchases = "Карта;01.11.2026;-500;RUB;Продукты;Магазин;Да\n".to_string();
            if ambiguous {
                purchases.push_str("Карта;02.11.2026;-600;RUB;Продукты;Магазин;Да\n");
            }
            for rows in ["Карта;03.11.2026;100;RUB;Продукты;Магазин;Да\n", &purchases]
            {
                std::fs::write(&file, format!("{header}{rows}")).unwrap();
                crate::csv_import::import(db.conn_mut(), &file, false, None).unwrap();
            }
            let c = db.conn();
            let choices = crate::bank_import::late_refunds::choices(c).unwrap();
            assert_eq!(choices.len(), usize::from(ambiguous));
            let saved = save(
                c,
                Origin::Manual,
                "другой.csv",
                Some("Т-Банк"),
                &[
                    op(
                        "income",
                        "2026-11-02",
                        &other,
                        50_000,
                        &cat(c, "Прочие доходы"),
                        "А",
                    ),
                    op(
                        "expense",
                        "2026-11-02",
                        &other,
                        10_000,
                        &cat(c, "Питание"),
                        "Б",
                    ),
                ],
                0,
            )
            .unwrap();
            assert_eq!((saved.added, saved.suggested), (2, 0));
            let id = |account: &str, amount: i64| -> String {
                c.query_row(
                    "SELECT id FROM transactions WHERE account_id=?1 AND amount=?2",
                    params![account, amount],
                    |r| r.get(0),
                )
                .unwrap()
            };
            // Подсказка, сохранённая до обновления, в обоих порядках сторон.
            for (new, old) in [
                (id(&card, 10_000), id(&other, 10_000)),
                (id(&other, 50_000), id(&card, 50_000)),
            ] {
                assert!(suggest(
                    c,
                    &saved.import_id,
                    "transfer",
                    &new,
                    &old,
                    &time::now_utc()
                )
                .unwrap());
                assert!(suggestions(c).unwrap().is_empty());
                assert_eq!(pending_count(c, &saved.import_id).unwrap(), 0);
                assert_eq!(history(c, 1).unwrap()[0].pending, 0);
                let stale: String = c
                    .query_row(
                        "SELECT id FROM import_suggestions WHERE new_id=?1 AND old_id=?2",
                        params![new, old],
                        |r| r.get(0),
                    )
                    .unwrap();
                let before = c.total_changes();
                assert!(accept(c, &stale)
                    .unwrap_err()
                    .to_string()
                    .contains("возврат"));
                assert_eq!(c.total_changes(), before);
            }
        }
    }

    #[test]
    fn two_imported_sides_become_a_transfer() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let sber = account(c, "Сбер");
        let tbank = account(c, "Т-Банк");
        let other = cat(c, "Прочие расходы");
        let inc = cat(c, "Прочие доходы");
        save(
            c,
            Origin::Manual,
            "sber.pdf",
            Some("Сбер"),
            &[op(
                "expense",
                "2026-10-10",
                &sber,
                500_000,
                &other,
                "Перевод на Т-Банк",
            )],
            0,
        )
        .unwrap();
        let r = save(
            c,
            Origin::Manual,
            "tbank.csv",
            Some("Т-Банк"),
            &[op(
                "income",
                "2026-10-11",
                &tbank,
                500_000,
                &inc,
                "Пополнение",
            )],
            0,
        )
        .unwrap();
        assert_eq!(r.suggested, 1);
        let s = suggestions(c).unwrap();
        assert_eq!(s[0].kind, "transfer");
        // Перевод даст поступление десятого числа, хотя доход пришёл одиннадцатого.
        c.execute(
            "INSERT INTO account_reconciliations(account_id,statement_date,balance,revision)
            VALUES (?1,'2026-10-10',0,'test')",
            [&tbank],
        )
        .unwrap();
        use crate::reconciliation::edits::{confirm, Selection};
        let blocked = confirm(
            c,
            "import_accept",
            Selection::Match(&s[0].id),
            Default::default(),
            None,
        )
        .unwrap_err();
        assert!(blocked.to_string().starts_with("KAZNA_RECONCILED|"));
        let id = accept(c, &s[0].id).unwrap();
        let (kind, from, to): (String, String, String) = c
            .query_row(
                "SELECT type, account_id, to_account_id FROM transactions WHERE id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (kind.as_str(), from, to),
            ("transfer", sber.clone(), tbank.clone())
        );
        assert_eq!(count(c), 1);
        // Обе выписки снова — ничего не добавится.
        assert!(crate::bank_import::exists(
            c,
            &op(
                "expense",
                "2026-10-10",
                &sber,
                500_000,
                &other,
                "Перевод на Т-Банк"
            )
        )
        .unwrap());
        assert!(crate::bank_import::exists(
            c,
            &op("income", "2026-10-11", &tbank, 500_000, &inc, "Пополнение")
        )
        .unwrap());
    }

    /// Две стороны перевода: Сбер (выписка или ручная запись) и Т-Банк
    /// (выписка), объединены в перевод. Возвращает (сбер, т-банк, импорт Сбера
    /// или None, импорт Т-Банка, перевод).
    fn merged(
        c: &Connection,
        sber_manual: bool,
    ) -> (String, String, Option<String>, String, String) {
        crate::categories::seed_defaults(c).unwrap();
        let sber = account(c, "Сбер");
        let tbank = account(c, "Т-Банк");
        let other = cat(c, "Прочие расходы");
        let inc = cat(c, "Прочие доходы");
        let out = op(
            "expense",
            "2026-10-10",
            &sber,
            500_000,
            &other,
            "Перевод на Т-Банк",
        );
        let first = if sber_manual {
            let id = transactions::create(
                c,
                &TxnInput {
                    note: Some("маме".into()),
                    ..out
                },
            )
            .unwrap();
            c.execute("INSERT INTO tags (id, name) VALUES ('t1', 'семья')", [])
                .unwrap();
            c.execute("INSERT INTO transaction_tags VALUES (?1, 't1')", [&id])
                .unwrap();
            // Своя категория и прикреплённая заметка.
            let gifts = crate::categories::create(
                c,
                &crate::categories::CategoryInput {
                    name: "Маме".into(),
                    kind: "expense".into(),
                    parent_id: None,
                },
            )
            .unwrap();
            c.execute(
                "UPDATE transactions SET category_id = ?2 WHERE id = ?1",
                params![id, gifts],
            )
            .unwrap();
            crate::notes::create(
                c,
                &crate::notes::NoteInput {
                    body: "на день рождения".into(),
                    date: None,
                    transaction_id: Some(id),
                    account_id: None,
                    debt_id: None,
                    budget_id: None,
                },
            )
            .unwrap();
            None
        } else {
            Some(
                save(c, Origin::Manual, "sber.pdf", Some("Сбер"), &[out], 0)
                    .unwrap()
                    .import_id,
            )
        };
        let r = save(
            c,
            Origin::Manual,
            "tbank.csv",
            Some("Т-Банк"),
            &[op(
                "income",
                "2026-10-11",
                &tbank,
                500_000,
                &inc,
                "Пополнение",
            )],
            0,
        )
        .unwrap();
        let s = suggestions(c).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].kind, "transfer");
        let transfer = accept(c, &s[0].id).unwrap();
        (sber, tbank, first, r.import_id, transfer)
    }

    fn bal(c: &Connection, acc: &str) -> i64 {
        accounts::balance(c, acc, None).unwrap()
    }

    fn counters(c: &Connection, id: &str) -> (i64, i64) {
        c.query_row(
            "SELECT added, linked FROM import_batches WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn undo_guards_restored_rows_that_precede_the_transfer() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn_mut();
        let (_, tbank, first, _, transfer) = merged(c, false);
        c.execute(
            "UPDATE import_merges SET row_json=json_set(row_json,'$.date','2026-10-09')
            WHERE json_extract(row_json,'$.account_id')=?1",
            [&tbank],
        )
        .unwrap();
        c.execute(
            "INSERT INTO account_reconciliations(account_id,statement_date,balance,revision)
            VALUES (?1,'2026-10-09',0,'test')",
            [&tbank],
        )
        .unwrap();
        let first = first.unwrap();
        let blocked = undo_checked(c, &first, None).unwrap_err().to_string();
        assert!(blocked.starts_with("KAZNA_RECONCILED|"), "{blocked}");
        assert!(crate::transactions::get(c, &transfer).is_ok());
        undo_checked(c, &first, blocked.split('|').nth(1)).unwrap();
        assert!(crate::transactions::get(c, &transfer).is_err());
    }

    #[test]
    fn undoing_both_imports_removes_merged_transfer() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let (sber, tbank, first, second, _) = merged(c, false);
        let before = (bal(c, &sber), bal(c, &tbank));
        undo(c, &first.unwrap()).unwrap();
        undo(c, &second).unwrap();
        assert_eq!(count(c), 0, "перевода не осталось");
        assert_eq!(
            (bal(c, &sber), bal(c, &tbank)),
            (0, 0),
            "балансы как до выписок"
        );
        assert_eq!(before, (-500_000, 500_000));
        let left: i64 = c
            .query_row("SELECT count(*) FROM import_merges", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn undoing_one_import_brings_back_the_other_side() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let (sber, tbank, first, second, _) = merged(c, false);
        let first = first.unwrap();
        undo(c, &second).unwrap();
        // Осталась строка выписки Сбера, как до объединения.
        let (kind, amount, payee, from): (String, i64, String, String) = c
            .query_row(
                "SELECT type, amount, payee, import_id FROM transactions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            (kind.as_str(), amount, payee.as_str()),
            ("expense", 500_000, "Перевод на Т-Банк")
        );
        assert_eq!(from, first);
        assert_eq!(counters(c, &first), (1, 0));
        assert_eq!((bal(c, &sber), bal(c, &tbank)), (-500_000, 0));
        // Повторная выписка Т-Банка снова предложит перевод, отмена Сбера — уберёт всё.
        assert!(!crate::bank_import::exists(
            c,
            &op(
                "income",
                "2026-10-11",
                &tbank,
                500_000,
                &cat(c, "Прочие доходы"),
                "Пополнение"
            )
        )
        .unwrap());
        assert_eq!(undo(c, &first).unwrap(), 1);
        assert_eq!(count(c), 0);
    }

    #[test]
    fn operation_inclusion_survives_unmerging_import_into_manual_side() {
        let mut db = Storage::open_in_memory().unwrap();
        let (from, to, _, batch, transfer) = merged(db.conn(), true);
        crate::bank_inclusion::set(db.conn_mut(), &transfer, Some(&from), Some(false)).unwrap();
        crate::bank_inclusion::set(db.conn_mut(), &transfer, Some(&to), Some(true)).unwrap();
        undo(db.conn(), &batch).unwrap();
        let remaining = transactions::list(db.conn(), &Default::default()).unwrap();
        assert_eq!(remaining.total, 1);
        assert_eq!(remaining.items[0].account_id, from);
        assert_eq!(remaining.items[0].inclusion_override, Some(false));
        assert_eq!(
            transactions::sum_filter(db.conn(), &Default::default())
                .unwrap()
                .expense,
            0
        );
        assert_eq!((bal(db.conn(), &from), bal(db.conn(), &to)), (-500_000, 0));
    }

    #[test]
    fn undoing_import_restores_manual_side_with_tags() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let (sber, tbank, _, second, transfer) = merged(c, true);
        let old: String = c
            .query_row(
                "SELECT side_id FROM import_merges WHERE import_id IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(old, transfer);
        undo(c, &second).unwrap();
        let (id, note, category): (String, String, Option<String>) = c
            .query_row("SELECT id, note, category_id FROM transactions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!((id.as_str(), note.as_str()), (old.as_str(), "маме"));
        assert_eq!(category, Some(cat(c, "Маме")));
        assert_eq!(note_of(c), Some(id.clone()), "заметка вернулась к записи");
        let tag: String = c
            .query_row(
                "SELECT tag_id FROM transaction_tags WHERE transaction_id = ?1",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tag, "t1");
        assert_eq!((bal(c, &sber), bal(c, &tbank)), (-500_000, 0));
    }

    fn note_of(c: &Connection) -> Option<String> {
        c.query_row("SELECT transaction_id FROM notes", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn undoing_conversion_restores_note_and_paid_reminder_to_absorbed_side() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let (a, b) = (account(c, "А"), account(c, "Б"));
        let out = op(
            "expense",
            "2026-10-10",
            &a,
            500,
            &cat(c, "Прочие расходы"),
            "",
        );
        let inc = op(
            "income",
            "2026-10-10",
            &b,
            500,
            &cat(c, "Прочие доходы"),
            "",
        );
        let side = transactions::create(c, &out).unwrap();
        let kept = transactions::create(c, &inc).unwrap();
        c.execute(
            "INSERT INTO notes(id,body,transaction_id,created_at,updated_at)
             VALUES ('n','Оплата',?1,?2,?2)",
            params![side, time::now_utc()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO reminders(id,title,start_at,created_at,updated_at)
             VALUES ('r','Оплата','2026-10-10T09:00',?1,?1)",
            [time::now_utc()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO reminder_occurrences(id,source,reminder_id,scheduled_at,status,transaction_id)
             VALUES ('p','reminder','r','2026-10-10T09:00','done',?1)",
            [&side],
        )
        .unwrap();
        let paid = || {
            c.query_row(
                "SELECT transaction_id FROM reminder_occurrences WHERE status='done'",
                [],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap()
        };
        let batch = save(c, Origin::Manual, "both.csv", None, &[], 0).unwrap();
        let transfer = TxnInput {
            kind: "transfer".into(),
            category_id: None,
            to_account_id: Some(b.clone()),
            to_amount: Some(out.amount),
            ..out
        };
        convert_to_transfer(c, &batch.import_id, &kept, transfer, Some(&side)).unwrap();
        assert_eq!(note_of(c).as_ref(), Some(&kept));
        assert_eq!(paid().as_ref(), Some(&kept));
        undo(c, &batch.import_id).unwrap();
        assert_eq!(note_of(c).as_ref(), Some(&side));
        assert_eq!(paid().as_ref(), Some(&side));
        assert_eq!((bal(c, &a), bal(c, &b)), (-500, 500));
    }

    #[test]
    fn merge_keeps_note_and_undo_survives_deleted_tag_and_category() {
        let mut db = Storage::open_in_memory().unwrap();
        let (_, _, _, second, transfer) = merged(db.conn(), true);
        let c = db.conn();
        assert_eq!(note_of(c), Some(transfer), "заметка перешла к переводу");
        // После объединения удалили тег и категорию: без переноса нельзя —
        // в ней сторона перевода.
        c.execute("DELETE FROM tags WHERE id = 't1'", []).unwrap();
        let (gifts, other) = (cat(c, "Маме"), cat(c, "Прочие расходы"));
        assert!(crate::categories::delete(db.conn_mut(), &gifts, None).is_err());
        crate::categories::delete(db.conn_mut(), &gifts, Some(&other)).unwrap();
        let c = db.conn();
        undo(c, &second).unwrap();
        let (id, category): (String, Option<String>) = c
            .query_row("SELECT id, category_id FROM transactions", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(category, Some(other));
        assert_eq!(note_of(c), Some(id));
        let tags: i64 = c
            .query_row("SELECT count(*) FROM transaction_tags", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tags, 0);
    }

    #[test]
    fn confirmed_same_match_keeps_what_was_attached_to_bank_row() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let fun = cat(c, "Досуг");
        let mine = |d: &str| {
            transactions::create(c, &op("expense", d, &card, 120_000, &fun, "Игра")).unwrap()
        };
        let (a, b) = (mine("2026-10-17"), mine("2026-10-19"));
        let row = op("expense", "2026-10-18", &card, 120_000, &fun, "STEAM");
        let r = save(c, Origin::Manual, "t.csv", Some("Т-Банк"), &[row], 0).unwrap();
        assert_eq!(r.suggested, 2);
        let new_id: String = c
            .query_row(
                "SELECT id FROM transactions WHERE import_id IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        crate::notes::create(
            c,
            &crate::notes::NoteInput {
                body: "чек в почте".into(),
                date: None,
                transaction_id: Some(new_id.clone()),
                account_id: None,
                debt_id: None,
                budget_id: None,
            },
        )
        .unwrap();
        c.execute("INSERT INTO tags (id, name) VALUES ('g', 'игры')", [])
            .unwrap();
        c.execute("INSERT INTO transaction_tags VALUES (?1, 'g')", [&new_id])
            .unwrap();
        let s = suggestions(c).unwrap();
        let kept = accept(c, &s[0].id).unwrap();
        assert!(kept == a || kept == b);
        assert_eq!(note_of(c), Some(kept.clone()));
        let tag: String = c
            .query_row("SELECT transaction_id FROM transaction_tags", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(tag, kept);
    }

    #[test]
    fn edited_receipt_stays_linked_to_bank_row() {
        let mut db = Storage::open_in_memory().unwrap();
        crate::categories::seed_defaults(db.conn()).unwrap();
        let card = account(db.conn(), "Карта");
        let food = cat(db.conn(), "Питание");
        let other = cat(db.conn(), "Прочие расходы");
        let receipt = |a: i64, b: i64| crate::receipts::ReceiptInput {
            date: "2026-10-05".into(),
            account_id: card.clone(),
            payee: Some("Ашан".into()),
            note: None,
            total: a + b,
            parts: [(&food, a), (&other, b)]
                .into_iter()
                .map(|(c, amount)| crate::receipts::PartInput {
                    category_id: c.clone(),
                    amount,
                    note: None,
                })
                .collect(),
            tags: Vec::new(),
            event_id: None,
        };
        let split = crate::receipts::create(db.conn_mut(), &receipt(200_000, 100_000)).unwrap();
        let row = op("expense", "2026-10-06", &card, 300_000, &food, "AUCHAN");
        let r = save(
            db.conn(),
            Origin::Manual,
            "s.pdf",
            Some("Сбер"),
            std::slice::from_ref(&row),
            0,
        )
        .unwrap();
        assert_eq!(r.linked, 1);
        // Перераспределили сумму между частями и добавили третью.
        let mut edited = receipt(150_000, 100_000);
        edited.total = 300_000;
        edited.parts.push(crate::receipts::PartInput {
            category_id: food.clone(),
            amount: 50_000,
            note: None,
        });
        crate::receipts::update(db.conn_mut(), &split, &edited).unwrap();
        let c = db.conn();
        assert!(
            crate::bank_import::exists(c, &row).unwrap(),
            "повтор выписки узнаётся"
        );
        let again = save(c, Origin::Manual, "s.pdf", Some("Сбер"), &[], 1).unwrap();
        assert_eq!(again.added, 0);
        assert_eq!(count(c), 3);
        // Отмена импорта снимает связи и с новых частей.
        undo(c, &r.import_id).unwrap();
        assert!(!crate::bank_import::exists(c, &row).unwrap());
        assert_eq!(count(c), 3);
    }

    #[test]
    fn undo_removes_only_imported_operations() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let food = cat(c, "Питание");
        let mine = transactions::create(
            c,
            &op("expense", "2026-10-01", &card, 10_000, &food, "Хлеб"),
        )
        .unwrap();
        let rows = [
            op("expense", "2026-10-01", &card, 10_000, &food, "MAGNIT"),
            op("expense", "2026-10-04", &card, 77_700, &food, "VKUSVILL"),
        ];
        let r = save(c, Origin::Manual, "x.pdf", Some("Сбер"), &rows, 3).unwrap();
        assert_eq!((r.added, r.linked), (1, 1));
        assert_eq!(undo(c, &r.import_id).unwrap(), 1);
        assert_eq!(count(c), 1);
        let left: String = c
            .query_row("SELECT id FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, mine);
        assert!(
            !crate::bank_import::exists(c, &rows[0]).unwrap(),
            "связь забыта"
        );
        let h = history(c, 1).unwrap();
        assert!(h[0].undone_at.is_some());
        assert_eq!(h[0].skipped, 3);
        assert!(undo(c, &r.import_id).is_err());
    }

    #[test]
    fn template_csv_is_not_matched() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        crate::categories::seed_defaults(c).unwrap();
        let card = account(c, "Карта");
        let food = cat(c, "Питание");
        transactions::create(
            c,
            &op("expense", "2026-10-01", &card, 10_000, &food, "Хлеб"),
        )
        .unwrap();
        let r = save(
            c,
            Origin::Manual,
            "шаблон.csv",
            None,
            &[op("expense", "2026-10-01", &card, 10_000, &food, "Молоко")],
            0,
        )
        .unwrap();
        assert_eq!((r.added, r.linked, r.suggested), (1, 0, 0));
    }
}
