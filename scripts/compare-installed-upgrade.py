"""Read-only acceptance check for the installed Kazna upgrade."""

import argparse
import json
from contextlib import closing
from pathlib import Path
import sqlite3


def quoted(name):
    return '"' + name.replace('"', '""') + '"'


def verify(db, source, target, app_backup=False):
    if (source, target) not in ((31, 32), (43, 44), (44, 44), (44, 45), (44, 46), (45, 45), (45, 46), (46, 46),
                                 (44, 47), (45, 47), (46, 47), (44, 48), (45, 48), (46, 48), (48, 48)):
        raise ValueError("Нет проверенного перехода между указанными схемами")
    add_review = source < 45 <= target
    add_salary = source < 46 <= target
    versions = {"original": source, "candidate": target}
    if source != target:
        versions["saved"] = source
    if app_backup:
        versions["preinstall"] = source
    for schema, version in versions.items():
        if db.execute(f"PRAGMA {schema}.user_version").fetchone() != (version,):
            raise ValueError(f"{schema}: ожидалась версия схемы {version}")
        if db.execute(f"PRAGMA {schema}.integrity_check").fetchall() != [("ok",)]:
            raise ValueError(f"{schema}: нарушена целостность SQLite")
        if db.execute(f"PRAGMA {schema}.foreign_key_check").fetchone() is not None:
            raise ValueError(f"{schema}: нарушены внешние ключи")

    def tables(schema):
        return {name for name, in db.execute(
            "SELECT name FROM pragma_table_list WHERE schema=? AND type='table' "
            "AND substr(name,1,7) <> 'sqlite_'", (schema,)
        )}

    def columns(schema, table):
        return [row[1] for row in db.execute(f"PRAGMA {schema}.table_info({quoted(table)})")]

    names = tables("original")
    if not {"accounts", "settings", "transactions", "invest_month_plans"} <= names:
        raise ValueError("Отсутствуют таблицы учебного бюджета")
    tables_45 = {"habit_goal_pause", "habit_goal_history", "subscription_status", "statement_skip"}
    if source >= 45 and not tables_45 <= names:
        raise ValueError("В исходной базе отсутствуют таблицы схемы 45")
    if not db.execute("SELECT 1 FROM original.transactions LIMIT 1").fetchone():
        raise ValueError("В исходной базе нет учебной операции")
    if db.execute("SELECT value FROM original.settings WHERE key='invest_plan_mode'").fetchone() != ("amount",):
        raise ValueError("В исходной базе нужен общий инвестплан фиксированной суммой")
    if not db.execute("SELECT 1 FROM original.invest_month_plans WHERE mode='amount' LIMIT 1").fetchone():
        raise ValueError("В исходной базе нужен отдельный фиксированный план месяца")

    for schema in versions.keys() - {"original"}:
        added = set()
        extra_columns = {}
        if schema == "candidate":
            if target == 32:
                extra_columns = {"invest_month_plans": ["currency_code"]}
            elif source == 43:
                added = {"habit_goal"}
            elif add_review:
                added = tables_45
                extra_columns = {
                    "habit_goal": ["cycle_id", "repeat_accounts", "scope_kind", "tag_id"],
                    "month_reviews": ["closing_snapshot"],
                }
            if source < 47 <= target:
                added = added | {"home_free_view"}
        if tables(schema) != names | added:
            raise ValueError(f"{schema}: изменился состав таблиц с данными")
        for table in sorted(added):
            if table == "home_free_view":
                # После автоперезапуска Главная уже могла показать сумму.
                if columns(schema, table) != ["singleton", "snapshot"] or db.execute(
                    "SELECT 1 FROM candidate.home_free_view WHERE singleton IS NOT 1 "
                    "OR NOT json_valid(snapshot) OR json_type(snapshot,'$.at.free') IS NOT 'integer' "
                    "OR json_type(snapshot,'$.accounts') IS NOT 'object' LIMIT 1"
                ).fetchone():
                    raise ValueError("Повреждён снимок свободных денег")
                continue
            if db.execute(f"SELECT 1 FROM {schema}.{quoted(table)} LIMIT 1").fetchone():
                raise ValueError(f"{schema}.{table}: миграция создала лишние строки")
        for table in sorted(names):
            old_columns = columns("original", table)
            expected = old_columns + extra_columns.get(table, [])
            if columns(schema, table) != expected:
                raise ValueError(f"{schema}.{table}: неожиданный состав полей")
            if source == target == 48 and schema == "candidate" and table == "home_free_view":
                # После просмотра разрешена только новая граница истории у старого снимка.
                before = db.execute("SELECT singleton,snapshot FROM original.home_free_view").fetchall()
                after = db.execute("SELECT singleton,snapshot FROM candidate.home_free_view").fetchall()
                if before != after:
                    if len(before) != 1 or len(after) != 1 or before[0][0] != after[0][0]:
                        raise ValueError("Изменился состав снимков Главной")
                    old, new = json.loads(before[0][1]), json.loads(after[0][1])
                    history, = db.execute("SELECT coalesce(max(id),0) FROM candidate.txn_history").fetchone()
                    tail = db.execute("SELECT rowid,id FROM candidate.transactions ORDER BY rowid DESC LIMIT 1").fetchone()
                    cursor = {"history": history, "tail": list(tail) if tail else None}
                    if not isinstance(new, dict) or new.pop("checkpoint", None) != cursor or new != old:
                        raise ValueError("Изменились данные прошлого просмотра или неверна граница истории")
                continue
            # GROUP BY со счётчиком обнаруживает и потерю дублирующейся строки.
            fields = ", ".join(f"{quoted(c)} COLLATE BINARY" for c in old_columns)
            def grouped(side):
                where = ""
                if add_salary and side == "candidate" and table == "settings":
                    where = " WHERE key <> 'salary_categories'"
                return f"SELECT {fields}, count(*) FROM {side}.{quoted(table)}{where} GROUP BY {fields}"
            for left, right in (("original", schema), (schema, "original")):
                if db.execute(f"{grouped(left)} EXCEPT {grouped(right)} LIMIT 1").fetchone():
                    raise ValueError(f"{schema}.{table}: различаются исходные строки")
    if add_review:
        if db.execute("SELECT 1 FROM candidate.habit_goal WHERE cycle_id IS NOT NULL OR "
                      "repeat_accounts IS NOT NULL OR scope_kind IS NOT 'category' OR tag_id IS NOT NULL LIMIT 1").fetchone():
            raise ValueError("Миграция изменила область цели")
        if db.execute("SELECT 1 FROM candidate.month_reviews WHERE closing_snapshot IS NOT NULL LIMIT 1").fetchone():
            raise ValueError("Миграция приписала старому месяцу новый снимок")
    if add_salary and db.execute(
        "SELECT value FROM candidate.settings WHERE key='salary_categories'"
    ).fetchall() != [("[]",)]:
        raise ValueError("Нарушена настройка зарплатных категорий при миграции")
    if target == 32 and db.execute("SELECT 1 FROM candidate.invest_month_plans WHERE currency_code IS NOT NULL LIMIT 1").fetchone():
        raise ValueError("Миграция назначила валюту месячному плану до подтверждения")
    before = db.execute("SELECT COUNT(*) FROM original.settings").fetchone()[0]
    after = db.execute("SELECT COUNT(*) FROM candidate.settings").fetchone()[0]
    if after != before + int(add_salary):
        raise ValueError("После обновления неожиданно изменилось число настроек")
    print(f"Совпали данные {len(names)} таблиц. Схема до обновления {source}, после {target}. "
          f"Настроек до обновления {before}, после {after}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after"):
        parser.add_argument(name, type=Path)
    parser.add_argument("backup", type=Path, nargs="?")
    parser.add_argument("--preinstall", type=Path)
    parser.add_argument("--schemas", type=int, nargs=2, default=(31, 32))
    args = parser.parse_args()
    if (args.schemas[0] != args.schemas[1]) != bool(args.backup):
        parser.error("Предмиграционная копия нужна только при смене схемы")
    paths = dict(original=args.before, candidate=args.after, saved=args.backup, preinstall=args.preinstall)
    paths = {name: path.resolve(strict=True) for name, path in paths.items() if path}
    files = list(paths.values())
    if any(file.samefile(previous) for i, file in enumerate(files) for previous in files[:i]):
        raise ValueError("Укажите разные файлы")
    with closing(sqlite3.connect("file::memory:?mode=memory", uri=True)) as db:
        for name, path in paths.items():
            db.execute(f"ATTACH DATABASE ? AS {name}", (path.as_uri() + "?mode=ro",))
        db.execute("PRAGMA query_only=ON")
        db.execute("BEGIN")
        verify(db, *args.schemas, app_backup=bool(args.preinstall))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, sqlite3.Error) as error:
        raise SystemExit(str(error))
