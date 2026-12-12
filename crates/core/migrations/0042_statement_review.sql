-- Счета строки выписки. Для старых загрузок источник создания неизвестен.
CREATE TABLE statement_accounts (
    import_id TEXT NOT NULL REFERENCES import_batches(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    last_date TEXT NOT NULL,
    opening_revision TEXT,
    PRIMARY KEY (import_id, account_id)
);

-- Сам ответ хранится в transactions.unpaired_own_transfer. Наличие записи
-- отличает подтверждённое «Другой человек» от отсутствия ответа.
CREATE TABLE transfer_decisions (
    transaction_id TEXT PRIMARY KEY NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE
);

CREATE TRIGGER invalidate_transfer_decision
AFTER UPDATE OF account_id, type, refund, split_id, debt_id, spread_months ON transactions
WHEN NEW.account_id <> OLD.account_id OR NEW.type <> OLD.type
    OR NEW.refund OR NEW.split_id IS NOT NULL OR NEW.debt_id IS NOT NULL OR NEW.spread_months IS NOT NULL
BEGIN
    DELETE FROM transfer_decisions WHERE transaction_id = NEW.id;
END;
