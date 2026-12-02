-- Личный выбор хранится отдельно от версий выписки. У перевода разные
-- стороны, у чека одна банковская сумма и один владелец отметки (min(id)).
CREATE TABLE operation_inclusion (
    transaction_id TEXT NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    included INTEGER NOT NULL CHECK (included IN (0,1)),
    PRIMARY KEY(transaction_id, account_id)
);

CREATE VIEW bank_analytics_legs AS
SELECT b.transaction_id, b.account_id, b.bank_date, b.signed_amount, b.category,
       b.in_analytics, b.source_stamp, b.revision, o.included AS inclusion_override, 0 AS is_manual
FROM bank_legs b LEFT JOIN operation_inclusion o USING (transaction_id, account_id)
UNION ALL
SELECT t.id, t.account_id, t.date,
       CASE WHEN t.split_id IS NOT NULL THEN -(SELECT sum(p.amount) FROM transactions p WHERE p.split_id=t.split_id)
            WHEN t.type IN ('expense','transfer') THEN -t.amount ELSE t.amount END,
       CASE WHEN t.type='transfer' THEN 'Переводы' ELSE coalesce(c.name,'') END,
       NULL, NULL, 0, o.included, 1
FROM transactions t LEFT JOIN categories c ON c.id=t.category_id
LEFT JOIN operation_inclusion o ON o.transaction_id=t.id AND o.account_id=t.account_id
WHERE (t.split_id IS NULL OR t.id=(SELECT min(p.id) FROM transactions p WHERE p.split_id=t.split_id))
  AND NOT EXISTS (SELECT 1 FROM bank_leg_versions b WHERE b.transaction_id=t.id
                  AND (t.type<>'transfer' OR b.account_id=t.account_id))
UNION ALL
SELECT t.id, t.to_account_id, t.date, t.to_amount, 'Переводы', NULL, NULL, 0, o.included, 1
FROM transactions t LEFT JOIN operation_inclusion o ON o.transaction_id=t.id AND o.account_id=t.to_account_id
WHERE t.type='transfer' AND NOT EXISTS (SELECT 1 FROM bank_leg_versions b
                                       WHERE b.transaction_id=t.id AND b.account_id=t.to_account_id);

-- Один выбор чека распространяется на все части в обычных отчётах.
-- Строим набор начиная с небольшого списка явных правил, не со всего журнала.
CREATE VIEW ordinary_operation_inclusion AS
SELECT t.id, o.included FROM operation_inclusion o CROSS JOIN transactions t ON t.id=o.transaction_id
WHERE t.split_id IS NULL AND o.account_id=t.account_id
UNION ALL
SELECT p.id, o.included FROM operation_inclusion o CROSS JOIN transactions t ON t.id=o.transaction_id
CROSS JOIN transactions p ON p.split_id=t.split_id
WHERE t.split_id IS NOT NULL AND o.account_id=t.account_id;

CREATE VIEW analytics_excluded_transactions AS
WITH explicit AS MATERIALIZED (SELECT * FROM ordinary_operation_inclusion),
excluded(id) AS (
    SELECT x.id FROM spending_excluded_transactions x JOIN transactions t ON t.id=x.id
    WHERE NOT EXISTS (SELECT 1 FROM explicit o WHERE o.id=x.id AND o.included=1)
      AND NOT EXISTS (SELECT 1 FROM explicit purchase WHERE purchase.id=t.refund_of AND purchase.included=1)
    UNION
    SELECT o.id FROM explicit o JOIN transactions t ON t.id=o.id WHERE o.included=0
      AND (t.type<>'transfer' OR EXISTS (
          SELECT 1 FROM operation_inclusion dest WHERE dest.transaction_id=t.id
          AND dest.account_id=t.to_account_id AND dest.included=0))
)
SELECT id FROM excluded
UNION
SELECT r.id FROM transactions r WHERE r.refund_of IN (SELECT id FROM excluded);

DROP VIEW counted_transactions;
CREATE VIEW counted_transactions AS
SELECT t.* FROM transactions t WHERE t.id NOT IN (SELECT id FROM analytics_excluded_transactions);
