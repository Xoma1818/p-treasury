use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use serde::Deserialize;

use crate::bank_import::own::{external, External};
use crate::{settings, Error, Result};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransferSettings {
    to_own_bank: bool,
    to_marketplace: bool,
    to_people: bool,
    from_own_bank: bool,
    from_people: bool,
}

impl TransferSettings {
    pub(super) fn load(conn: &Connection) -> Result<Self> {
        let value = settings::get(conn, "bank_transfer_settings")?
            .ok_or_else(|| Error::UnknownSetting("bank_transfer_settings".into()))?;
        serde_json::from_str(&value)
            .map_err(|_| Error::Validation("Проверьте настройки переводов в «Операциях»".into()))
    }

    pub(super) fn excludes_as(&self, amount: i64, payee: &str, own: Option<bool>) -> bool {
        match (own, amount < 0) {
            (None, _) => self.excludes(amount, payee),
            (Some(true), true) => !self.to_own_bank,
            (Some(true), false) => !self.from_own_bank,
            (Some(false), true) => !self.to_people,
            (Some(false), false) => !self.from_people,
        }
    }

    /// Используем исходное описание стороны выписки. Имя в журнале могло быть
    /// изменено правилом, а на разных сторонах перевода банк пишет разный текст.
    pub(super) fn excludes(&self, amount: i64, payee: &str) -> bool {
        let outgoing = amount < 0;
        let normalized = payee.trim().to_lowercase().replace('ё', "е");
        if let Some(group) = external(&normalized, !outgoing) {
            return match group {
                External::Bank if outgoing => !self.to_own_bank,
                External::Bank => !self.from_own_bank,
                External::Marketplace => !self.to_marketplace,
            };
        }
        let label = normalized.strip_prefix("перевод ").unwrap_or(&normalized);
        match label {
            "другому человеку" | "физическому лицу" if outgoing => {
                !self.to_people
            }
            "от другого человека" | "от физического лица" if !outgoing => {
                !self.from_people
            }
            _ if PERSON.is_match(label) => {
                if outgoing {
                    !self.to_people
                } else {
                    !self.from_people
                }
            }
            // СБП, пополнение через банк и перевод юрлицу не указывают на человека.
            _ => false,
        }
    }
}

// Именные переводы в выписке Т-Банка подписаны именем и инициалом с точкой.
static PERSON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:от )?[\p{L}][\p{L}-]+ \p{L}\.$").unwrap());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_business_and_marketplaces_follow_distinct_outgoing_switches() {
        let mut settings = TransferSettings {
            to_own_bank: false,
            to_marketplace: true,
            to_people: true,
            from_own_bank: true,
            from_people: true,
        };
        assert!(settings.excludes(-100, "Себе на ИП"));
        assert!(!settings.excludes(100, "Себе на ИП"));
        assert!(!settings.excludes(-100, "Перевод ИП"));
        assert!(!settings.excludes(-100, "Себе в Озон"));
        settings.to_own_bank = true;
        settings.to_marketplace = false;
        assert!(!settings.excludes(-100, "Перевод себе на ИП"));
        for label in ["Себе в Озон", "Себе на Вайлдберриз", "Себе в Яндекс Пэй"]
        {
            assert!(settings.excludes(-100, label));
            assert!(!settings.excludes(100, label));
        }
        assert!(!settings.excludes(-100, "Яндекс Пэй"));
    }
}
