-- Одна точка сравнения принадлежит бюджету и переезжает с ним.
CREATE TABLE home_free_view (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    snapshot TEXT NOT NULL CHECK (json_valid(snapshot))
);
