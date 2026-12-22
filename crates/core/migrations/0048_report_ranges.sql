-- Планы SQLite без статистики начинали с полного просмотра журнала даже
-- при пустых исключениях и напоминаниях. CROSS JOIN задаёт порядок поиска:
-- от небольших списков к конкретным операциям по первичному ключу.
DROP VIEW analytics_excluded_transactions;
CREATE VIEW analytics_excluded_transactions AS
WITH explicit AS MATERIALIZED (SELECT * FROM ordinary_operation_inclusion),
excluded(id) AS (
    SELECT x.id FROM spending_excluded_transactions x CROSS JOIN transactions t ON t.id=x.id
    WHERE NOT EXISTS (SELECT 1 FROM explicit o WHERE o.id=x.id AND o.included=1)
      AND NOT EXISTS (SELECT 1 FROM explicit purchase WHERE purchase.id=t.refund_of AND purchase.included=1)
    UNION
    SELECT o.id FROM explicit o CROSS JOIN transactions t ON t.id=o.id WHERE o.included=0
      AND (t.type<>'transfer' OR EXISTS (
          SELECT 1 FROM operation_inclusion dest WHERE dest.transaction_id=t.id
          AND dest.account_id=t.to_account_id AND dest.included=0))
)
SELECT id FROM excluded
UNION
SELECT r.id FROM transactions r WHERE r.refund_of IN (SELECT id FROM excluded);

DROP VIEW valid_reminder_actual_links;
CREATE VIEW valid_reminder_actual_links AS
SELECT o.id AS occurrence_id, o.transaction_id
FROM reminder_occurrences o
JOIN reminders r ON r.id = o.reminder_id
CROSS JOIN transactions t ON t.id = o.transaction_id
WHERE o.source = 'reminder' AND o.status = 'done' AND o.linked_actual_amount IS NOT NULL
  AND t.status = 'cleared' AND t.account_id = r.account_id
  AND t.type = COALESCE(r.txn_type, 'expense') AND t.debt_id IS NULL AND t.refund = 0
  AND t.split_id IS NULL AND t.amount = o.linked_actual_amount AND t.date = o.linked_actual_date
  AND t.date BETWEEN date(COALESCE(o.moved_to, o.scheduled_at), '-3 days')
                 AND date(COALESCE(o.moved_to, o.scheduled_at), '+3 days');

-- Дата фильтра у обычных операций — дата движения, у возвратов — дата
-- учёта. Разделяем их, чтобы для узкого периода работали индексы дат.
-- В том числе учитываем возвраты, для которых покупка уже удалена.
CREATE INDEX idx_transactions_refund_date ON transactions(coalesce(count_date, date))
    WHERE refund = 1 AND spread_months IS NULL;

DROP VIEW txn_by_month;
CREATE VIEW txn_by_month AS
-- Условия counted_transactions из 0038. Исключения вычисляем один раз
-- на три ветви. Для фактов оставляем поиск по индексу каждой ветви.
WITH omitted AS MATERIALIZED (SELECT id FROM analytics_excluded_transactions),
facts AS NOT MATERIALIZED (
    SELECT * FROM transactions WHERE unpaired_own_transfer = 0
      AND id NOT IN (SELECT id FROM omitted)
)
SELECT t.id, t.type, t.date, t.date AS txn_date, t.account_id, t.amount, t.category_id,
       t.to_account_id, t.to_amount, t.payee, t.note, t.recurring_rule_id, t.debt_id, t.status,
       t.event_id, t.split_id, t.spread_months, 0 AS part
FROM facts t
WHERE t.spread_months IS NULL AND t.refund = 0
UNION ALL
SELECT t.id, 'expense', coalesce(t.count_date, t.date), t.date, t.account_id, -t.amount, t.category_id,
       t.to_account_id, t.to_amount, t.payee, t.note, t.recurring_rule_id, t.debt_id, t.status,
       t.event_id, t.split_id, t.spread_months, 0
FROM facts t
WHERE t.spread_months IS NULL AND t.refund = 1
UNION ALL
-- Распределение как в 0033. Сначала отбираем операции с долями по
-- частичному индексу, затем соединяем со справочником номеров долей.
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
            FROM facts t
            CROSS JOIN spread_steps s ON s.k < t.spread_months
            WHERE t.spread_months IS NOT NULL
        ) a
    ) b
) g;
