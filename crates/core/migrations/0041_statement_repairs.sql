-- Старое зачисление не создаём заново, когда в следующей выписке
-- нашлась покупка. Категория дохода нужна при отмене загрузки покупки.
CREATE TABLE statement_refund_credits (
    credit_id TEXT PRIMARY KEY NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    income_category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
    purchase_id TEXT REFERENCES transactions(id) ON DELETE SET NULL,
    previous_purchase_id TEXT REFERENCES transactions(id) ON DELETE SET NULL,
    decision TEXT NOT NULL DEFAULT 'auto' CHECK (decision IN ('auto','ask','confirmed'))
);
CREATE INDEX statement_refund_purchase ON statement_refund_credits(purchase_id);
CREATE INDEX import_keys_merchant ON import_keys(account_id, bank_payee, kind, bank_date);
