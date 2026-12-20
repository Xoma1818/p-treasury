//! Одна цель на 28 активных дней. В промежуточный и окончательный
//! результат входят лишь полностью закончившиеся дни. Текущий день
//! виден в расходах и остатке покупок, но не участвует в прогнозе.

use super::Spending;
use crate::error::invalid;
use crate::{time, Result};
use chrono::Duration;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

mod coverage;
mod progress;
mod store;

pub(super) use coverage::statement_gaps;
pub use store::{create, finish, history, pause, preview, start, view};

const DAYS: i64 = 28;
const STALE: &str = "Цель изменилась. Обновите отчёт.";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitGoal<S = &'static str> {
    pub scope: Scope,
    pub id: Option<String>,
    pub category_id: Option<String>,
    pub category_name: String,
    pub available: bool,
    pub base_currency: String,
    pub state: S,
    pub from: String,
    pub to: String,
    pub through: Option<String>,
    pub prev_from: String,
    pub prev_to: String,
    pub days: i64,
    pub target: Option<i64>,
    /// При повторе того же успешно пройденного цикла разрешаем
    /// закрепить прежний лимит, даже если покупок уже стало меньше.
    #[serde(default)]
    pub repeat_target: Option<i64>,
    pub previous: Spending,
    pub current: Spending,
    pub coverage: Vec<Coverage>,
    pub missing_rates: Vec<String>,
    /// Стоимость целевого числа покупок по прежнему среднему чеку.
    pub expected: Option<i64>,
    pub expected_saving: Option<i64>,
    /// Только по полным и сопоставимым периодам.
    pub met: Option<bool>,
    pub purchase_change: Option<i64>,
    pub expense_change: Option<i64>,
    pub frequency_effect: Option<i64>,
    pub average_effect: Option<i64>,
    pub remaining: Option<i64>,
    pub projected_count: Option<i64>,
    pub projected_purchases: Option<i64>,
    pub checkpoints: Vec<Checkpoint>,
    pub pauses: Vec<Pause>,
    /// После паузы и для связанных возвратов по магазину обычного
    /// фильтра по датам и названию недостаточно для перехода в журнал.
    pub previous_payment_ids: Option<Vec<String>>,
    pub current_payment_ids: Option<Vec<String>>,
    #[serde(default)]
    pub counted_dates: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    #[serde(default)]
    pub account_id: String,
    pub name: String,
    pub bank: bool,
    pub first: Option<String>,
    pub last: Option<String>,
    pub previous_covered: bool,
    pub current_covered: bool,
}

/// У сохранённых снимков строка состояния принадлежит самому снимку.
pub type HistoryEntry = HabitGoal<String>;

impl<S> HabitGoal<S> {
    fn achieved_target(&self, scope: &Scope) -> Option<i64> {
        let same = match (&self.scope, scope) {
            (Scope::Payee(_), Scope::Payee(_)) => {
                self.scope.key().to_lowercase() == scope.key().to_lowercase()
            }
            _ => self.scope == *scope,
        };
        self.target.filter(|_| same && self.met == Some(true))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub days: i64,
    pub prev_to: String,
    pub through: String,
    pub previous: Spending,
    pub current: Spending,
    pub covered: bool,
    pub missing_rates: Vec<String>,
    pub frequency_effect: Option<i64>,
    pub average_effect: Option<i64>,
    pub expense_change: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pause {
    pub paused_on: String,
    pub resumed_on: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "key", rename_all = "camelCase")]
pub enum Scope {
    Category(String),
    Tag(String),
    Payee(String),
}

impl Scope {
    pub(super) fn key(&self) -> &str {
        match self {
            Self::Category(id) | Self::Tag(id) => id,
            Self::Payee(name) => name.trim(),
        }
    }

    fn name(&self, conn: &Connection) -> Result<Option<String>> {
        let sql = match self {
            Self::Category(_) => {
                "SELECT name FROM categories WHERE id=?1 AND kind='expense'
                AND parent_id IS NULL AND archived_at IS NULL"
            }
            Self::Tag(_) => "SELECT name FROM tags WHERE id=?1",
            Self::Payee(_) => return Ok((!self.key().is_empty()).then(|| self.key().to_owned())),
        };
        Ok(conn.query_row(sql, [self.key()], |r| r.get(0)).optional()?)
    }

    pub(super) fn condition(&self, conn: &Connection) -> Result<String> {
        Ok(match self {
            Self::Category(_) => "COALESCE(c.parent_id, c.id) = ?3".to_owned(),
            Self::Tag(_) => crate::tags::has_tag_sql("?3"),
            Self::Payee(_) => {
                crate::transactions::register_lower(conn)?;
                "kz_lower(trim(COALESCE((SELECT p.payee FROM transactions p
                    WHERE p.id = tx.refund_of), t.payee))) = kz_lower(?3)"
                    .to_owned()
            }
        })
    }
}

pub(super) struct Filter<'a> {
    pub scope: &'a Scope,
    pub dates: &'a [String],
    pub include_ids: bool,
}

struct Plan {
    id: Option<String>,
    scope: Scope,
    name: String,
    from: String,
    target: Option<i64>,
    stopped: Option<String>,
    pauses: Vec<Pause>,
    repeat_accounts: Vec<String>,
}

impl Plan {
    fn new(scope: &Scope, today: &str) -> Self {
        Self {
            id: None,
            scope: scope.clone(),
            name: String::new(),
            from: today.to_owned(),
            target: None,
            stopped: None,
            pauses: vec![],
            repeat_accounts: vec![],
        }
    }

    /// Не перебираем календарные дни длинной паузы. У открытой паузы
    /// условная дата выхода — завтра, фактического срока пока нет.
    fn dates(&self, today: &str) -> Result<Vec<String>> {
        let now = time::parse_date(today)?;
        let mut day = time::parse_date(&self.from)?;
        let mut dates = Vec::with_capacity(DAYS as usize);
        let mut pauses = self.pauses.iter().peekable();
        while dates.len() < DAYS as usize {
            while let Some(p) = pauses.next_if(|p| p.paused_on == day.to_string()) {
                day = match &p.resumed_on {
                    Some(date) => time::parse_date(date)?,
                    None => now.max(day) + Duration::days(1),
                };
            }
            dates.push(day.to_string());
            day += Duration::days(1);
        }
        time::check_date(&dates[DAYS as usize - 1])?;
        Ok(dates)
    }

    fn state(&self, today: &str, end: &str) -> &'static str {
        if self.id.is_none() {
            "preview"
        } else if self.stopped.is_some() {
            "stopped"
        } else if self.pauses.last().is_some_and(|p| p.resumed_on.is_none()) {
            "paused"
        } else if today > end {
            "finished"
        } else {
            "active"
        }
    }

    fn can_archive(&self, replace_id: Option<&str>, today: &str) -> Result<()> {
        let dates = self.dates(today)?;
        if self.id.as_deref() != replace_id
            || !matches!(
                self.state(today, &dates[DAYS as usize - 1]),
                "finished" | "stopped"
            )
        {
            return invalid("В бюджете уже есть цель. Обновите отчёт.");
        }
        Ok(())
    }
}
