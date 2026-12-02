-- Участие в аналитике расходов независимо от движения по счетам.
ALTER TABLE categories ADD COLUMN spending_excluded INTEGER NOT NULL DEFAULT 0
    CHECK (spending_excluded IN (0, 1));
ALTER TABLE transactions ADD COLUMN spending_excluded INTEGER NOT NULL DEFAULT 0
    CHECK (spending_excluded IN (0, 1));

CREATE INDEX idx_spending_excluded_categories ON categories(id) WHERE spending_excluded = 1;
CREATE INDEX idx_spending_excluded_transactions ON transactions(id) WHERE spending_excluded = 1;

-- Дерево категорий имеет два уровня. Сначала выбираем немногочисленные
-- исключения по индексам; стандартные бюджеты дают пустой набор без обхода журнала.
CREATE VIEW spending_excluded_transactions AS
WITH excluded_categories(id) AS (
    SELECT id FROM categories WHERE spending_excluded = 1
    UNION
    SELECT child.id FROM categories child JOIN categories parent ON child.parent_id = parent.id
    WHERE parent.spending_excluded = 1
), excluded_rows(id) AS (
    SELECT id FROM transactions WHERE spending_excluded = 1 AND refund_of IS NULL
    UNION
    SELECT t.id FROM transactions t WHERE t.category_id IN (SELECT id FROM excluded_categories)
        AND (t.type = 'expense' OR t.refund = 1)
)
SELECT id FROM excluded_rows
UNION
SELECT r.id FROM transactions r WHERE r.refund_of IN (SELECT id FROM excluded_rows);

CREATE VIEW counted_transactions AS
SELECT t.* FROM transactions t WHERE t.id NOT IN (SELECT id FROM spending_excluded_transactions);

-- Расход может стать переводом при разборе выписки или доходом при правке.
CREATE TRIGGER clear_spending_exclusion_on_type_change AFTER UPDATE OF type ON transactions
WHEN NEW.spending_excluded = 1 AND NEW.type <> 'expense' AND NEW.refund = 0
BEGIN
    UPDATE transactions SET spending_excluded = 0 WHERE id = NEW.id;
END;

-- При удалении покупки внешний ключ обнуляет refund_of. Возврат заранее
-- хранит запасную отметку: пока связь существует, решает сама покупка.
-- Маркер копируется при создании возврата и при переключении правила покупки.
CREATE TRIGGER initialize_refund_spending_exclusion AFTER INSERT ON transactions
WHEN NEW.refund_of IS NOT NULL AND NEW.spending_excluded = 0 AND
     (SELECT spending_excluded FROM transactions WHERE id = NEW.refund_of) = 1
BEGIN
    UPDATE transactions SET spending_excluded = 1 WHERE id = NEW.id;
END;

-- Распределение по бюджетному месяцу повторяет миграцию 0018. Во всех его
-- ветвях теперь участвуют только факты, включённые пользователем в расходы.
DROP VIEW txn_by_month;
CREATE VIEW txn_by_month AS
SELECT t.id, CASE WHEN t.refund = 1 THEN 'expense' ELSE t.type END AS type,
       CASE WHEN t.refund = 1 THEN coalesce(t.count_date, t.date) ELSE t.date END AS date,
       t.date AS txn_date, t.account_id,
       CASE WHEN t.refund = 1 THEN -t.amount ELSE t.amount END AS amount, t.category_id,
       t.to_account_id, t.to_amount, t.payee, t.note, t.recurring_rule_id, t.debt_id, t.status,
       t.event_id, t.split_id, t.spread_months, 0 AS part
FROM counted_transactions t
WHERE t.spread_months IS NULL
UNION ALL
SELECT g.id, g.type,
       min(date(g.pk, '+' || CAST(julianday(g.date) - julianday(g.p0) AS INTEGER) || ' days'),
           date(g.pk1, '-1 day')),
       g.date, g.account_id,
       CASE WHEN g.k = 0 THEN g.amount - (g.amount / g.spread_months) * (g.spread_months - 1)
            ELSE g.amount / g.spread_months END,
       g.category_id, g.to_account_id, g.to_amount, g.payee, g.note, g.recurring_rule_id,
       g.debt_id, g.status, g.event_id, g.split_id, g.spread_months, g.k
FROM (
    SELECT b.*,
           min(date(b.base, '+' || (b.sd - 1) || ' days'),
               date(b.base, '+1 month', '-1 day')) AS p0,
           min(date(b.base, '+' || b.k || ' months', '+' || (b.sd - 1) || ' days'),
               date(b.base, '+' || (b.k + 1) || ' months', '-1 day')) AS pk,
           min(date(b.base, '+' || (b.k + 1) || ' months', '+' || (b.sd - 1) || ' days'),
               date(b.base, '+' || (b.k + 2) || ' months', '-1 day')) AS pk1
    FROM (
        SELECT a.*,
               CASE WHEN a.date >= min(date(a.date, 'start of month', '+' || (a.sd - 1) || ' days'),
                                       date(a.date, 'start of month', '+1 month', '-1 day'))
                    THEN date(a.date, 'start of month')
                    ELSE date(a.date, 'start of month', '-1 month') END AS base
        FROM (
            SELECT t.*, s.k,
                   max(1, min(31, coalesce((SELECT CAST(value AS INTEGER) FROM settings
                                            WHERE key = 'month_start_day'), 1))) AS sd
            FROM counted_transactions t
            JOIN spread_steps s ON s.k < t.spread_months
            WHERE t.spread_months IS NOT NULL
        ) a
    ) b
) g;

-- Связь покупки и возврата при переносе журнала CSV / Excel в другой бюджет.
ALTER TABLE import_keys ADD COLUMN source_purchase_key TEXT;
CREATE UNIQUE INDEX idx_import_source_purchase_key ON import_keys(source_purchase_key)
    WHERE source_purchase_key IS NOT NULL;
