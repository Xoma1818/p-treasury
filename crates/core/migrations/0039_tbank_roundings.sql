-- Округление имеет собственную проводку. Ключ строки выписки переживает
-- правку покупки и ручное удаление перевода. Отмена импорта снимает отметку.
CREATE TABLE tbank_roundings (
    source_key TEXT PRIMARY KEY NOT NULL,
    purchase_id TEXT REFERENCES transactions(id) ON DELETE SET NULL,
    transfer_id TEXT UNIQUE REFERENCES transactions(id) ON DELETE SET NULL,
    amount INTEGER NOT NULL CHECK (amount > 0),
    import_id TEXT NOT NULL REFERENCES import_batches(id) ON DELETE CASCADE
);
CREATE INDEX idx_tbank_roundings_purchase ON tbank_roundings(purchase_id);
ALTER TABLE import_files ADD COLUMN rounding_checked INTEGER NOT NULL DEFAULT 0;
