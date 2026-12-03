-- Известна одна сторона перевода между своими счетами. Знак операции
-- сохраняет фактическое движение по указанному в выписке счёту.
ALTER TABLE transactions ADD COLUMN unpaired_own_transfer INTEGER NOT NULL DEFAULT 0
    CHECK (unpaired_own_transfer IN (0, 1) AND (unpaired_own_transfer = 0 OR
           (type IN ('income','expense') AND debt_id IS NULL AND refund = 0
            AND split_id IS NULL AND spread_months IS NULL)));

DROP VIEW counted_transactions;
CREATE VIEW counted_transactions AS
SELECT t.* FROM transactions t WHERE t.unpaired_own_transfer = 0
    AND t.id NOT IN (SELECT id FROM analytics_excluded_transactions);
