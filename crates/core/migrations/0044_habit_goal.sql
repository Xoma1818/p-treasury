-- Одна цель на четыре недели в этом бюджете. Итоги каждый раз считаем
-- по журналу заново, чтобы поздний возврат и исправления попали в отчёт.
CREATE TABLE habit_goal (
    id TEXT NOT NULL PRIMARY KEY,
    slot INTEGER NOT NULL DEFAULT 1 UNIQUE CHECK (slot = 1),
    category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
    category_name TEXT NOT NULL,
    start_date TEXT NOT NULL,
    target INTEGER NOT NULL CHECK (target >= 0),
    stopped_on TEXT CHECK (stopped_on >= start_date)
);
