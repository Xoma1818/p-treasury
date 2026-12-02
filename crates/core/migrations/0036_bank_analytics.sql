-- Одно наблюдение на фактическую сторону выписки. Повтор с изменившейся
-- категорией или отметкой оставляет версию, чтобы отмена загрузки вернула прежнюю.
CREATE TABLE bank_leg_versions (
    revision       INTEGER PRIMARY KEY,
    transaction_id TEXT NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    account_id     TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    import_id      TEXT NOT NULL REFERENCES import_batches(id) ON DELETE CASCADE,
    bank_date      TEXT NOT NULL,
    signed_amount  INTEGER NOT NULL,
    category       TEXT NOT NULL,
    in_analytics   INTEGER CHECK (in_analytics IN (0, 1)),
    source_stamp   TEXT
);
CREATE INDEX bank_leg_history ON bank_leg_versions(transaction_id, account_id, revision DESC);
CREATE INDEX bank_leg_import ON bank_leg_versions(import_id);
CREATE VIEW bank_legs AS
SELECT b.* FROM bank_leg_versions b
WHERE b.revision = (SELECT MAX(v.revision) FROM bank_leg_versions v
                    WHERE v.transaction_id = b.transaction_id AND v.account_id = b.account_id);

ALTER TABLE import_deleted ADD COLUMN source_stamp TEXT;
INSERT INTO settings(key, value) VALUES ('home_bank_mode', '0'), ('home_bank_without_transfers', '0');
