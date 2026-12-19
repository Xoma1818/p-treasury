//! Категории доходов и расходов: двухуровневое дерево.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::invalid;
use crate::{ids, time, Error, Result};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub kind: String,
    pub sort_order: i64,
    pub archived: bool,
    /// Сколько операций в категории (без подкатегорий).
    pub transaction_count: i64,
    /// Р22: имя значка (набор интерфейса) и цвет из палитры; пусто — как у родителя.
    pub icon: Option<String>,
    pub color: Option<String>,
    pub spending_excluded: bool,
    /// Включает унаследованную отметку родительской категории.
    pub spending_excluded_effective: bool,
}

/// Р22: приглушённые цвета категорий. Хранится имя, а не код цвета, чтобы
/// светлая и тёмная темы подбирали свой оттенок.
pub const COLORS: &[&str] = &[
    "mint", "teal", "sky", "blue", "violet", "pink", "rose", "orange", "amber", "olive",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryInput {
    pub name: String,
    pub kind: String,
    pub parent_id: Option<String>,
}

/// Набор категорий по умолчанию (architecture.md: в том числе «Кешбэк и бонусы»
/// и обе категории процентов для долгов).
const DEFAULTS: &[(&str, &str, &[&str])] = &[
    ("expense", "Питание", &["Магазины", "Рынки"]),
    ("expense", "Общепит", &["Обеды", "Доставка"]),
    (
        "expense",
        "Транспорт",
        &["Общественный", "Такси", "Топливо", "Содержание авто"],
    ),
    (
        "expense",
        "Жильё",
        &["Аренда", "Коммунальные платежи", "Связь", "Ремонт"],
    ),
    ("expense", "Медицина", &["Лекарства", "Медуслуги"]),
    ("expense", "Одежда и обувь", &[]),
    (
        "expense",
        "Дети",
        &["Школа", "Дополнительное образование", "Одежда"],
    ),
    ("expense", "Досуг", &["Культура", "Подписки", "Увлечения"]),
    ("expense", "Подарки", &[]),
    ("expense", "Путешествия", &[]),
    ("expense", "Образование", &[]),
    ("expense", "Проценты по кредитам", &[]),
    ("expense", "Прочие расходы", &[]),
    ("income", "Заработная плата", &[]),
    ("income", "Дополнительный доход", &[]),
    ("income", "Кешбэк и бонусы", &[]),
    ("income", "Проценты по вкладам", &[]),
    ("income", "Проценты по выданным займам", &[]),
    ("income", "Дивиденды и купоны", &[]),
    ("income", "Полученные подарки", &[]),
    ("income", "Прочие доходы", &[]),
];

/// Прежние названия набора по умолчанию (до 0.28) → новые «деловые короткие».
/// (вид, прежнее название родителя или `None` для верхнего уровня, было, стало).
/// Нужны, чтобы предложить переименование старым базам и находить категории по любому имени.
pub const RENAMES: &[(&str, Option<&str>, &str, &str)] = &[
    ("expense", None, "Продукты", "Питание"),
    ("expense", Some("Продукты"), "Супермаркет", "Магазины"),
    ("expense", Some("Продукты"), "Рынок", "Рынки"),
    ("expense", None, "Кафе и рестораны", "Общепит"),
    (
        "expense",
        Some("Транспорт"),
        "Общественный транспорт",
        "Общественный",
    ),
    (
        "expense",
        Some("Транспорт"),
        "Обслуживание авто",
        "Содержание авто",
    ),
    ("expense", Some("Жильё"), "ЖКХ", "Коммунальные платежи"),
    ("expense", Some("Жильё"), "Интернет и связь", "Связь"),
    ("expense", None, "Здоровье", "Медицина"),
    ("expense", Some("Здоровье"), "Аптека", "Лекарства"),
    ("expense", Some("Здоровье"), "Врачи", "Медуслуги"),
    (
        "expense",
        Some("Дети"),
        "Кружки",
        "Дополнительное образование",
    ),
    ("expense", None, "Развлечения", "Досуг"),
    ("expense", Some("Развлечения"), "Кино и театр", "Культура"),
    ("expense", Some("Развлечения"), "Хобби", "Увлечения"),
    ("income", None, "Зарплата", "Заработная плата"),
    ("income", None, "Подработка", "Дополнительный доход"),
    (
        "income",
        None,
        "Проценты по займам",
        "Проценты по выданным займам",
    ),
    ("income", None, "Подарки", "Полученные подарки"),
];

/// Новое название для прежнего имени набора по умолчанию (любой уровень).
pub fn renamed(kind: &str, old: &str) -> Option<&'static str> {
    RENAMES
        .iter()
        .find(|r| r.0 == kind && r.2 == old)
        .map(|r| r.3)
}

/// Строка предпросмотра «было → стало».
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameItem {
    pub id: String,
    pub kind: String,
    pub parent: Option<String>,
    pub from: String,
    pub to: String,
}

/// Какие категории старой базы можно переименовать по новому списку. Берутся только
/// категории с прежним названием на своём месте (верхний уровень или под прежним/новым
/// родителем) и только если рядом нет категории с новым названием.
pub fn rename_preview(conn: &Connection) -> Result<Vec<RenameItem>> {
    let mut stmt = conn.prepare(
        "SELECT c.id, c.kind, c.name, p.name FROM categories c
         LEFT JOIN categories p ON p.id = c.parent_id
         ORDER BY COALESCE(p.sort_order, c.sort_order), c.parent_id IS NOT NULL, c.sort_order",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for (id, kind, name, parent) in &rows {
        let Some(r) = RENAMES
            .iter()
            .find(|r| r.1.is_some() == parent.is_some() && r.0 == kind && r.2 == name)
        else {
            continue;
        };
        if let (Some(want), Some(have)) = (r.1, parent.as_deref()) {
            let new_parent = renamed(kind, want).unwrap_or(want);
            if have != want && have != new_parent {
                continue;
            }
        }
        let clash = rows.iter().any(|(oid, okind, oname, oparent)| {
            oid != id
                && okind == kind
                && oname == r.3
                && oparent.is_some() == parent.is_some()
                && (parent.is_none() || oparent == parent)
        });
        if clash {
            continue;
        }
        out.push(RenameItem {
            id: id.clone(),
            kind: kind.clone(),
            parent: parent.clone(),
            from: name.clone(),
            to: r.3.to_string(),
        });
    }
    Ok(out)
}

/// Переименовать выбранные строки предпросмотра. Каждая строка проверяется заново,
/// чтобы не переименовать то, что успели изменить. Возвращает число переименованных.
pub fn rename_apply(conn: &Connection, ids: &[String]) -> Result<usize> {
    let now = time::now_utc();
    let mut n = 0;
    for item in rename_preview(conn)? {
        if ids.iter().any(|i| i == &item.id) {
            n += conn.execute(
                "UPDATE categories SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![item.to, now, item.id],
            )?;
        }
    }
    Ok(n)
}

/// Создать набор по умолчанию, если категорий ещё нет. Возвращает, создан ли он.
pub fn seed_defaults(conn: &Connection) -> Result<bool> {
    let existing: i64 = conn.query_row("SELECT count(*) FROM categories", [], |r| r.get(0))?;
    if existing > 0 {
        return Ok(false);
    }
    let now = time::now_utc();
    let mut insert = conn.prepare(
        "INSERT INTO categories (id, parent_id, name, kind, sort_order, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
    )?;
    for (i, (kind, name, children)) in DEFAULTS.iter().enumerate() {
        let id = ids::new_id();
        insert.execute(params![id, None::<String>, name, kind, i as i64, now])?;
        for (j, child) in children.iter().enumerate() {
            insert.execute(params![ids::new_id(), id, child, kind, j as i64, now])?;
        }
    }
    Ok(true)
}

/// Все категории: сначала верхний уровень по порядку, подкатегории сразу за родителем.
pub fn list(conn: &Connection, include_archived: bool) -> Result<Vec<Category>> {
    let mut stmt = conn.prepare(
        "SELECT c.id, c.parent_id, c.name, c.kind, c.sort_order, c.archived_at IS NOT NULL,
                (SELECT count(*) FROM transactions t WHERE t.category_id = c.id), c.icon, c.color,
                c.spending_excluded, c.spending_excluded OR coalesce(p.spending_excluded, 0)
         FROM categories c
         LEFT JOIN categories p ON p.id = c.parent_id
         WHERE ?1 OR (c.archived_at IS NULL AND (p.id IS NULL OR p.archived_at IS NULL))
         ORDER BY c.kind = 'income', COALESCE(p.sort_order, c.sort_order), COALESCE(p.name, c.name),
                  c.parent_id IS NOT NULL, c.sort_order, c.name",
    )?;
    let rows = stmt.query_map([include_archived], |r| {
        Ok(Category {
            id: r.get(0)?,
            parent_id: r.get(1)?,
            name: r.get(2)?,
            kind: r.get(3)?,
            sort_order: r.get(4)?,
            archived: r.get(5)?,
            transaction_count: r.get(6)?,
            icon: r.get(7)?,
            color: r.get(8)?,
            spending_excluded: r.get(9)?,
            spending_excluded_effective: r.get(10)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

struct Row {
    parent_id: Option<String>,
    kind: String,
}

fn row(conn: &Connection, id: &str) -> Result<Row> {
    conn.query_row(
        "SELECT parent_id, kind FROM categories WHERE id = ?1",
        [id],
        |r| {
            Ok(Row {
                parent_id: r.get(0)?,
                kind: r.get(1)?,
            })
        },
    )
    .optional()?
    .ok_or(Error::NotFound("категория"))
}

/// Категория операции должна существовать и подходить по типу.
pub fn kind_of(conn: &Connection, id: &str) -> Result<String> {
    Ok(row(conn, id)?.kind)
}

pub fn set_spending_excluded(conn: &Connection, id: &str, excluded: bool) -> Result<()> {
    if kind_of(conn, id)? != "expense" {
        return invalid("правило учёта расходов доступно для категории расходов");
    }
    conn.execute(
        "UPDATE categories SET spending_excluded = ?2, updated_at = ?3
         WHERE id = ?1 AND spending_excluded <> ?2",
        params![id, excluded, time::now_utc()],
    )?;
    Ok(())
}

fn check_parent(
    conn: &Connection,
    id: Option<&str>,
    parent_id: Option<&str>,
    kind: &str,
) -> Result<()> {
    let Some(parent_id) = parent_id else {
        return Ok(());
    };
    if Some(parent_id) == id {
        return invalid("категория не может быть подкатегорией самой себя");
    }
    let parent = row(conn, parent_id)?;
    if parent.parent_id.is_some() {
        return invalid("категорий только два уровня: подкатегорию нельзя вложить в подкатегорию");
    }
    if parent.kind != kind {
        return invalid("родительская категория должна быть того же типа (доход или расход)");
    }
    if let Some(id) = id {
        let children: i64 = conn.query_row(
            "SELECT count(*) FROM categories WHERE parent_id = ?1",
            [id],
            |r| r.get(0),
        )?;
        if children > 0 {
            return invalid(
                "у категории есть подкатегории, поэтому её нельзя сделать подкатегорией",
            );
        }
    }
    Ok(())
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return invalid("укажите название категории");
    }
    Ok(name.to_string())
}

pub fn create(conn: &Connection, input: &CategoryInput) -> Result<String> {
    let name = clean_name(&input.name)?;
    if !matches!(input.kind.as_str(), "expense" | "income") {
        return invalid("тип категории: расход или доход");
    }
    check_parent(conn, None, input.parent_id.as_deref(), &input.kind)?;
    let id = ids::new_id();
    let now = time::now_utc();
    let order: i64 = conn.query_row(
        "SELECT COALESCE(max(sort_order) + 1, 0) FROM categories WHERE kind = ?1 AND parent_id IS ?2",
        params![input.kind, input.parent_id],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO categories (id, parent_id, name, kind, sort_order, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![id, input.parent_id, name, input.kind, order, now],
    )?;
    Ok(id)
}

/// Сохраняет ручной выбор. При `None` интерфейс подбирает оформление, а `icon="none"` скрывает значок.
pub fn set_look(
    conn: &Connection,
    id: &str,
    icon: Option<&str>,
    color: Option<&str>,
) -> Result<()> {
    row(conn, id)?;
    let icon = icon.map(str::trim).filter(|s| !s.is_empty());
    let color = color.map(str::trim).filter(|s| !s.is_empty());
    if let Some(i) = icon {
        if i.len() > 32
            || !i
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return invalid("неизвестный значок категории");
        }
    }
    if let Some(c) = color {
        if !COLORS.contains(&c) {
            return invalid("неизвестный цвет категории");
        }
    }
    conn.execute(
        "UPDATE categories SET icon = ?2, color = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, icon, color, time::now_utc()],
    )?;
    Ok(())
}

/// Переименовать и/или переместить (сменить родителя). Тип не меняется.
pub fn update(conn: &Connection, id: &str, name: &str, parent_id: Option<&str>) -> Result<()> {
    let name = clean_name(name)?;
    let current = row(conn, id)?;
    check_parent(conn, Some(id), parent_id, &current.kind)?;
    conn.execute(
        "UPDATE categories SET name = ?2, parent_id = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, name, parent_id, time::now_utc()],
    )?;
    Ok(())
}

pub fn set_archived(conn: &Connection, id: &str, archived: bool) -> Result<()> {
    row(conn, id)?;
    let at = archived.then(time::now_utc);
    conn.execute(
        "UPDATE categories SET archived_at = ?2, updated_at = ?3 WHERE id = ?1 OR parent_id = ?1",
        params![id, at, time::now_utc()],
    )?;
    Ok(())
}

/// Удалить категорию вместе с подкатегориями. Если у них есть операции,
/// шаблоны, напоминания или строки бюджета, нужно указать `move_to`: всё
/// это переносится туда (так «Рестораны» объединяются с «Кафе»).
pub fn delete(conn: &mut Connection, id: &str, move_to: Option<&str>) -> Result<()> {
    let tx = conn.transaction()?;
    delete_in(&tx, id, move_to)?;
    tx.commit()?;
    Ok(())
}

/// Р23: объединить категорию `from` с `into`. Операции, лимиты, правила,
/// шаблоны и напоминания переходят в `into`. Подкатегории верхней категории
/// переезжают под `into` (если она верхняя); одноимённые — сливаются с её
/// подкатегориями. Если `into` — подкатегория, всё сливается в неё.
pub fn merge(conn: &mut Connection, from: &str, into: &str) -> Result<()> {
    if from == into {
        return invalid("выберите другую категорию");
    }
    let a = row(conn, from)?;
    let b = row(conn, into)?;
    if a.kind != b.kind {
        return invalid("объединить можно только категории одного типа");
    }
    if b.parent_id.as_deref() == Some(from) {
        return invalid("нельзя объединить категорию с её же подкатегорией");
    }
    let tx = conn.transaction()?;
    if b.parent_id.is_none() {
        let children: Vec<(String, String)> = {
            let mut stmt = tx.prepare("SELECT id, name FROM categories WHERE parent_id = ?1")?;
            let rows = stmt.query_map([from], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (cid, name) in children {
            let twin: Option<String> = {
                let mut stmt =
                    tx.prepare("SELECT id, name FROM categories WHERE parent_id = ?1")?;
                let rows = stmt.query_map([into], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                let mut found = None;
                for r in rows {
                    let (id, n) = r?;
                    if n.to_lowercase() == name.to_lowercase() {
                        found = Some(id);
                    }
                }
                found
            };
            match twin {
                Some(t) => delete_in(&tx, &cid, Some(&t))?,
                None => {
                    tx.execute(
                        "UPDATE categories SET parent_id = ?2, updated_at = ?3 WHERE id = ?1",
                        params![cid, into, time::now_utc()],
                    )?;
                }
            }
        }
    }
    delete_in(&tx, from, Some(into))?;
    tx.commit()?;
    Ok(())
}

fn delete_in(tx: &Connection, id: &str, move_to: Option<&str>) -> Result<()> {
    let current = row(tx, id)?;
    let doomed: Vec<String> = {
        let mut stmt = tx.prepare("SELECT id FROM categories WHERE id = ?1 OR parent_id = ?1")?;
        let rows = stmt.query_map([id], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let used: i64 = doomed.iter().try_fold(0i64, |acc, cid| {
        tx.query_row(
            "SELECT (SELECT count(*) FROM transactions WHERE category_id = ?1)
                  + (SELECT count(*) FROM budget_lines WHERE category_id = ?1)
                  + (SELECT count(*) FROM recurring_rules WHERE category_id = ?1)
                  + (SELECT count(*) FROM statement_refund_credits WHERE income_category_id = ?1
                      AND purchase_id IS NOT NULL)
                  + (SELECT count(*) FROM import_merges
                     WHERE json_extract(row_json, '$.category_id') = ?1)",
            [cid],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| acc + n)
    })?;

    if let Some(target) = move_to {
        if doomed.iter().any(|d| d == target) {
            return invalid("нельзя перенести операции в удаляемую категорию");
        }
        if row(tx, target)?.kind != current.kind {
            return invalid("операции можно перенести только в категорию того же типа");
        }
        for cid in &doomed {
            tx.execute(
                "UPDATE transactions SET category_id = ?2 WHERE category_id = ?1",
                params![cid, target],
            )?;
            tx.execute(
                "UPDATE statement_refund_credits SET income_category_id=?2 WHERE income_category_id=?1",
                params![cid, target],
            )?;
            tx.execute(
                "UPDATE recurring_rules SET category_id = ?2 WHERE category_id = ?1",
                params![cid, target],
            )?;
            // Р23: правила, шаблоны и напоминания идут за операциями, а не теряются.
            tx.execute(
                "UPDATE payee_rules SET category_id = ?2 WHERE category_id = ?1",
                params![cid, target],
            )?;
            tx.execute(
                "UPDATE transaction_templates SET category_id = ?2 WHERE category_id = ?1",
                params![cid, target],
            )?;
            tx.execute(
                "UPDATE reminders SET category_id = ?2 WHERE category_id = ?1",
                params![cid, target],
            )?;
            // Стороны объединённых переводов вернутся при отмене импорта уже с
            // новой категорией.
            tx.execute(
                "UPDATE import_merges SET row_json = json_set(row_json, '$.category_id', ?2)
                 WHERE json_extract(row_json, '$.category_id') = ?1",
                params![cid, target],
            )?;
            // Лимит переносится, если у цели его в этом бюджете ещё нет. Если есть — лимиты
            // складываются по их сумме на месяц (неделя и доля дохода пересчитываются, как
            // в бюджете), строка становится месячной, перенос остатка включён, если был у любой.
            let both: Vec<String> = {
                let mut stmt = tx.prepare(
                    "SELECT a.budget_id FROM budget_lines a JOIN budget_lines b ON b.budget_id = a.budget_id
                     WHERE a.category_id = ?1 AND b.category_id = ?2",
                )?;
                let rows = stmt.query_map(params![cid, target], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for budget in both {
                let (src, src_roll) = crate::budgets::effective_limit(tx, &budget, cid)?;
                let (dst, dst_roll) = crate::budgets::effective_limit(tx, &budget, target)?;
                tx.execute(
                    "UPDATE budget_lines SET limit_amount = ?3, limit_kind = 'month', limit_value = NULL, rollover = ?4
                     WHERE budget_id = ?1 AND category_id = ?2",
                    params![budget, target, src + dst, src_roll || dst_roll],
                )?;
                tx.execute(
                    "DELETE FROM budget_lines WHERE budget_id = ?1 AND category_id = ?2",
                    params![budget, cid],
                )?;
            }
            tx.execute(
                "UPDATE budget_lines SET category_id = ?2 WHERE category_id = ?1",
                params![cid, target],
            )?;
        }
    } else if used > 0 {
        return invalid("в категории есть операции: выберите, куда их перенести");
    }

    if current.kind == "income" {
        crate::free_money::salary::remap_categories(tx, &doomed, move_to)?;
    }
    // Подкатегории первыми из-за внешнего ключа parent_id.
    tx.execute("DELETE FROM categories WHERE parent_id = ?1", [id])?;
    tx.execute("DELETE FROM categories WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;

    fn by_name(conn: &Connection, name: &str, kind: &str) -> String {
        conn.query_row(
            "SELECT id FROM categories WHERE name = ?1 AND kind = ?2",
            [name, kind],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn salary_selection_tracks_merged_subcategories_and_removes_deleted_ids() {
        let mut db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        seed_defaults(c).unwrap();
        let source = by_name(c, "Дополнительный доход", "income");
        let target = by_name(c, "Прочие доходы", "income");
        let child = |parent: &str| {
            create(
                c,
                &CategoryInput {
                    name: "Оклад".into(),
                    kind: "income".into(),
                    parent_id: Some(parent.into()),
                },
            )
            .unwrap()
        };
        let first = child(&source);
        let twin = child(&target);
        let selection = |c: &Connection| {
            let raw = crate::settings::get(c, "salary_categories")
                .unwrap()
                .unwrap();
            serde_json::from_str::<Vec<String>>(&raw).unwrap()
        };
        let raw = serde_json::to_string(&[&first, &twin]).unwrap();
        crate::settings::set(c, "salary_categories", &raw).unwrap();
        merge(db.conn_mut(), &source, &target).unwrap();
        assert_eq!(selection(db.conn()), [twin]);
        delete(db.conn_mut(), &target, None).unwrap();
        assert!(selection(db.conn()).is_empty());
    }

    #[test]
    fn merge_moves_everything_and_children() {
        // «Кафе» с подкатегориями «Обеды» и «Кофе» вливается в «Общепит», где «Обеды» уже есть.
        let mut db = Storage::open_in_memory().unwrap();
        seed_defaults(db.conn()).unwrap();
        let c = db.conn();
        let food = by_name(c, "Общепит", "expense");
        let lunch = create(
            c,
            &CategoryInput {
                name: "Обеды".into(),
                kind: "expense".into(),
                parent_id: Some(food.clone()),
            },
        )
        .unwrap_or_else(|_| by_name(c, "Обеды", "expense"));
        let cafe = create(
            c,
            &CategoryInput {
                name: "Кафе".into(),
                kind: "expense".into(),
                parent_id: None,
            },
        )
        .unwrap();
        let cafe_lunch = create(
            c,
            &CategoryInput {
                name: "обеды".into(),
                kind: "expense".into(),
                parent_id: Some(cafe.clone()),
            },
        )
        .unwrap();
        let coffee = create(
            c,
            &CategoryInput {
                name: "Кофе".into(),
                kind: "expense".into(),
                parent_id: Some(cafe.clone()),
            },
        )
        .unwrap();
        let card = crate::accounts::create(
            c,
            &crate::accounts::tests::input("Карта", "debit", "RUB", 0),
        )
        .unwrap();
        let spend = |cat: &str| {
            crate::transactions::create(
                c,
                &crate::transactions::TxnInput {
                    kind: "expense".into(),
                    date: "2026-11-01".into(),
                    account_id: card.clone(),
                    amount: 10_000,
                    category_id: Some(cat.into()),
                    to_account_id: None,
                    to_amount: None,
                    payee: None,
                    note: None,
                },
            )
            .unwrap()
        };
        let t1 = spend(&cafe);
        let t2 = spend(&cafe_lunch);
        let t3 = spend(&coffee);
        crate::rules::create(
            c,
            &crate::rules::RuleInput {
                pattern: "Шоколадница".into(),
                category_id: cafe.clone(),
                payee: None,
            },
        )
        .unwrap();

        assert!(
            merge(db.conn_mut(), &cafe, &cafe_lunch).is_err(),
            "в свою подкатегорию нельзя"
        );
        let salary = by_name(db.conn(), "Заработная плата", "income");
        assert!(merge(db.conn_mut(), &cafe, &salary).is_err());
        merge(db.conn_mut(), &cafe, &food).unwrap();
        let c = db.conn();
        let cat_of = |t: &str| -> String {
            c.query_row(
                "SELECT category_id FROM transactions WHERE id = ?1",
                [t],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(cat_of(&t1), food);
        assert_eq!(cat_of(&t2), lunch, "одноимённая подкатегория слилась");
        assert_eq!(cat_of(&t3), coffee, "«Кофе» переехала под «Общепит»");
        let parent: Option<String> = c
            .query_row(
                "SELECT parent_id FROM categories WHERE id = ?1",
                [&coffee],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(parent.as_deref(), Some(food.as_str()));
        let rule_cat: String = c
            .query_row("SELECT category_id FROM payee_rules", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rule_cat, food, "правило не потерялось");
        assert!(row(c, &cafe).is_err());
    }

    /// База до 0.28: набор с прежними названиями.
    fn legacy_db() -> Storage {
        let db = Storage::open_in_memory().unwrap();
        seed_defaults(db.conn()).unwrap();
        for (kind, _, old, new) in RENAMES {
            db.conn()
                .execute(
                    "UPDATE categories SET name = ?1 WHERE name = ?2 AND kind = ?3",
                    params![old, new, kind],
                )
                .unwrap();
        }
        db
    }

    #[test]
    fn look_is_stored_and_validated() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        seed_defaults(c).unwrap();
        let food = by_name(c, "Питание", "expense");
        set_look(c, &food, Some("shopping-cart"), Some("mint")).unwrap();
        let got = list(c, false)
            .unwrap()
            .into_iter()
            .find(|x| x.id == food)
            .unwrap();
        assert_eq!(
            (got.icon.as_deref(), got.color.as_deref()),
            (Some("shopping-cart"), Some("mint"))
        );
        assert!(
            set_look(c, &food, None, Some("#ff0000")).is_err(),
            "цвет только из палитры"
        );
        assert!(set_look(c, &food, Some("<svg>"), None).is_err());
        set_look(c, &food, Some(" "), None).unwrap();
        let got = list(c, false)
            .unwrap()
            .into_iter()
            .find(|x| x.id == food)
            .unwrap();
        assert_eq!(
            (got.icon, got.color),
            (None, None),
            "пусто — как у родителя"
        );
        assert!(set_look(c, "нет", None, None).is_err());
    }

    #[test]
    fn old_names_are_offered_new_ones_and_renamed_selectively() {
        let db = legacy_db();
        let c = db.conn();
        // Свою категорию пользователь уже переименовал — её не трогаем.
        c.execute(
            "UPDATE categories SET name = 'Еда' WHERE name = 'Продукты'",
            [],
        )
        .unwrap();
        // Рядом с «Хобби» уже есть «Увлечения» — переименование дало бы два одинаковых имени.
        let fun: String = c
            .query_row(
                "SELECT id FROM categories WHERE name = 'Развлечения'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        create(
            c,
            &CategoryInput {
                name: "Увлечения".into(),
                kind: "expense".into(),
                parent_id: Some(fun),
            },
        )
        .unwrap();

        let items = rename_preview(c).unwrap();
        let pairs: Vec<(&str, &str)> = items
            .iter()
            .map(|i| (i.from.as_str(), i.to.as_str()))
            .collect();
        assert!(!pairs.iter().any(|p| p.0 == "Продукты" || p.0 == "Еда"));
        assert!(
            !pairs.iter().any(|p| p.0 == "Хобби"),
            "есть «Увлечения» рядом"
        );
        // Подкатегории «Продуктов» узнаются и под переименованным пользователем родителем? Нет:
        // родитель «Еда» — не прежнее и не новое имя, поэтому «Супермаркет» не предлагается.
        assert!(!pairs.iter().any(|p| p.0 == "Супермаркет"));
        assert!(pairs.contains(&("Зарплата", "Заработная плата")));
        assert!(pairs.contains(&("ЖКХ", "Коммунальные платежи")));
        assert!(pairs.contains(&("Подарки", "Полученные подарки")));
        assert!(items
            .iter()
            .any(|i| i.from == "Подарки" && i.kind == "income"));
        assert!(
            !items
                .iter()
                .any(|i| i.from == "Подарки" && i.kind == "expense"),
            "расходные «Подарки» не меняются"
        );

        // Переименовываем только выбранные.
        let pick: Vec<String> = items
            .iter()
            .filter(|i| i.from == "Зарплата" || i.from == "ЖКХ")
            .map(|i| i.id.clone())
            .collect();
        assert_eq!(rename_apply(c, &pick).unwrap(), 2);
        let names: Vec<String> = list(c, true).unwrap().into_iter().map(|c| c.name).collect();
        assert!(names.contains(&"Заработная плата".to_string()));
        assert!(names.contains(&"Коммунальные платежи".to_string()));
        assert!(
            names.contains(&"Здоровье".to_string()),
            "не выбрана — осталась"
        );
        // Повторно уже переименованные не предлагаются.
        assert!(!rename_preview(c)
            .unwrap()
            .iter()
            .any(|i| i.from == "Зарплата"));
    }

    #[test]
    fn children_follow_renamed_parent() {
        let db = legacy_db();
        let c = db.conn();
        let all: Vec<String> = rename_preview(c)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        rename_apply(c, &all).unwrap();
        let names: Vec<String> = list(c, true).unwrap().into_iter().map(|c| c.name).collect();
        for (_, _, _, new) in RENAMES {
            assert!(names.iter().any(|n| n == new), "{new}");
        }
        assert!(rename_preview(c).unwrap().is_empty());
    }

    #[test]
    fn fresh_database_has_nothing_to_rename() {
        let db = Storage::open_in_memory().unwrap();
        seed_defaults(db.conn()).unwrap();
        assert!(rename_preview(db.conn()).unwrap().is_empty());
    }

    #[test]
    fn defaults_seeded_once() {
        let db = Storage::open_in_memory().unwrap();
        assert!(seed_defaults(db.conn()).unwrap());
        assert!(!seed_defaults(db.conn()).unwrap());
        let all = list(db.conn(), false).unwrap();
        for name in ["Кешбэк и бонусы", "Проценты по выданным займам"]
        {
            assert!(
                all.iter().any(|c| c.name == name && c.kind == "income"),
                "{name}"
            );
        }
        assert!(all
            .iter()
            .any(|c| c.name == "Проценты по кредитам" && c.kind == "expense"));
        // Подкатегория идёт сразу за родителем.
        let i = all.iter().position(|c| c.name == "Питание").unwrap();
        assert_eq!(all[i + 1].name, "Магазины");
        assert_eq!(all[i + 1].parent_id.as_deref(), Some(all[i].id.as_str()));
    }

    #[test]
    fn two_levels_only_and_same_kind() {
        let db = Storage::open_in_memory().unwrap();
        let c = db.conn();
        let kids = create(
            c,
            &CategoryInput {
                name: "Дети".into(),
                kind: "expense".into(),
                parent_id: None,
            },
        )
        .unwrap();
        let school = create(
            c,
            &CategoryInput {
                name: "Школа".into(),
                kind: "expense".into(),
                parent_id: Some(kids.clone()),
            },
        )
        .unwrap();
        assert!(create(
            c,
            &CategoryInput {
                name: "Учебники".into(),
                kind: "expense".into(),
                parent_id: Some(school)
            }
        )
        .is_err());
        assert!(create(
            c,
            &CategoryInput {
                name: "Бонус".into(),
                kind: "income".into(),
                parent_id: Some(kids.clone())
            }
        )
        .is_err());
        assert!(create(
            c,
            &CategoryInput {
                name: "  ".into(),
                kind: "expense".into(),
                parent_id: None
            }
        )
        .is_err());
        let other = create(
            c,
            &CategoryInput {
                name: "Семья".into(),
                kind: "expense".into(),
                parent_id: None,
            },
        )
        .unwrap();
        assert!(
            update(c, &kids, "Дети", Some(&other)).is_err(),
            "у «Дети» есть подкатегории"
        );
    }

    #[test]
    fn delete_with_transactions_requires_target() {
        let mut db = Storage::open_in_memory().unwrap();
        seed_defaults(db.conn()).unwrap();
        let c = db.conn();
        let cafe = by_name(c, "Общепит", "expense");
        let lunch = by_name(c, "Обеды", "expense");
        let food = by_name(c, "Питание", "expense");
        let salary = by_name(c, "Заработная плата", "income");
        let now = time::now_utc();
        c.execute(
            "INSERT INTO accounts (id, name, type, currency_code, opening_date, created_at, updated_at)
             VALUES ('a', 'Карта', 'debit', 'RUB', '2026-10-01', ?1, ?1)",
            [&now],
        )
        .unwrap();
        c.execute(
            "INSERT INTO transactions (id, type, date, account_id, amount, category_id, created_at, updated_at)
             VALUES ('t1', 'expense', '2026-10-20', 'a', 50000, ?1, ?2, ?2)",
            params![lunch, now],
        )
        .unwrap();

        assert!(delete(db.conn_mut(), &cafe, None).is_err());
        assert!(
            delete(db.conn_mut(), &cafe, Some(&salary)).is_err(),
            "другой тип"
        );
        assert!(
            delete(db.conn_mut(), &cafe, Some(&lunch)).is_err(),
            "цель удаляется"
        );
        delete(db.conn_mut(), &cafe, Some(&food)).unwrap();

        let c = db.conn();
        let moved: String = c
            .query_row(
                "SELECT category_id FROM transactions WHERE id = 't1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(moved, food);
        let left: i64 = c
            .query_row(
                "SELECT count(*) FROM categories WHERE id IN (?1, ?2)",
                [&cafe, &lunch],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);

        // Пустую категорию можно удалить без переноса.
        let gifts = by_name(c, "Подарки", "expense");
        delete(db.conn_mut(), &gifts, None).unwrap();
    }

    #[test]
    fn archive_hides_with_children() {
        let db = Storage::open_in_memory().unwrap();
        seed_defaults(db.conn()).unwrap();
        let c = db.conn();
        let food = by_name(c, "Питание", "expense");
        set_archived(c, &food, true).unwrap();
        let visible = list(c, false).unwrap();
        assert!(!visible
            .iter()
            .any(|x| x.name == "Питание" || x.name == "Магазины"));
        assert!(list(c, true)
            .unwrap()
            .iter()
            .any(|x| x.name == "Магазины" && x.archived));
    }
}
