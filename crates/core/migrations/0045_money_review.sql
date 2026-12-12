-- Старые цели остаются в своём слоте и продолжают отслеживать категорию.
-- При повторе меняется идентификатор цикла, но не первичный ключ слота.
-- Так отмена обновляет единственную строку без конфликта за UNIQUE(slot).
ALTER TABLE habit_goal ADD COLUMN cycle_id TEXT;
ALTER TABLE habit_goal ADD COLUMN repeat_accounts TEXT
    CHECK (repeat_accounts IS NULL OR json_valid(repeat_accounts));
ALTER TABLE habit_goal ADD COLUMN scope_kind TEXT NOT NULL DEFAULT 'category'
    CHECK (scope_kind IN ('category', 'tag', 'payee'));
ALTER TABLE habit_goal ADD COLUMN tag_id TEXT REFERENCES tags(id) ON DELETE SET NULL;

CREATE TABLE habit_goal_pause (
    goal_id TEXT NOT NULL REFERENCES habit_goal(id) ON DELETE CASCADE,
    paused_on TEXT NOT NULL,
    resumed_on TEXT CHECK (resumed_on > paused_on),
    reason TEXT,
    PRIMARY KEY (goal_id, paused_on)
);
CREATE UNIQUE INDEX uq_habit_goal_pause_open ON habit_goal_pause(goal_id)
    WHERE resumed_on IS NULL;

-- Снимок хранит прежние названия, суммы и валюту, даже если изменился журнал.
CREATE TABLE habit_goal_history (
    id TEXT NOT NULL PRIMARY KEY,
    archived_on TEXT NOT NULL,
    snapshot TEXT NOT NULL CHECK (json_valid(snapshot))
);

-- Старые завершённые месяцы сохраняют дату и заметку. Факт на тот день
-- неизвестен, поэтому не подменяем его сегодняшним расчётом.
ALTER TABLE month_reviews ADD COLUMN closing_snapshot TEXT
    CHECK (closing_snapshot IS NULL OR (closed_at IS NOT NULL AND json_valid(closing_snapshot)));

CREATE TABLE subscription_status (
    payee TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    display_name TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('paused','cancelled')),
    marked_on TEXT NOT NULL,
    seen_ids TEXT NOT NULL CHECK(json_valid(seen_ids)),
    PRIMARY KEY (payee, currency_code)
);

-- Хэш файла, строки и операции в журнале. Содержимое выписки не сохраняется.
CREATE TABLE statement_skip (
    fingerprint TEXT NOT NULL PRIMARY KEY
);
