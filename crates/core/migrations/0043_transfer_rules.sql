-- Только явно сохранённые решения. Ключ относится к одной стороне выписки
-- и исходному описанию до переименований получателя в журнале.
CREATE TABLE transfer_rules (
    id TEXT PRIMARY KEY NOT NULL,
    revision TEXT NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    currency_code TEXT NOT NULL REFERENCES currencies(code),
    income INTEGER NOT NULL CHECK (income IN (0, 1)),
    category TEXT NOT NULL,
    payee TEXT NOT NULL CHECK (length(trim(payee)) > 0),
    own INTEGER NOT NULL CHECK (own IN (0, 1)),
    UNIQUE (account_id, currency_code, income, category, payee)
);

-- Старые ответы даны вручную. История не зависит от того, изменено ли
-- правило или отменено после загрузки.
ALTER TABLE transfer_decisions ADD COLUMN by_rule INTEGER NOT NULL DEFAULT 0
    CHECK (by_rule IN (0, 1));
