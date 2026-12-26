"""Synthetic tests for the installed Windows upgrade with and without a migration."""

from contextlib import closing
from pathlib import Path
import runpy
import sqlite3
import unittest

here = Path(__file__).resolve().parent
verify = runpy.run_path(str(here / "compare-installed-upgrade.py"))["verify"]


class CompareUpgrade(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        migrations = here.parent / "crates/core/migrations"
        with closing(sqlite3.connect(":memory:")) as source:
            for n in range(1, 45):
                sql, = migrations.glob(f"{n:04d}_*.sql")
                source.executescript(sql.read_text(encoding="utf-8"))
            source.executescript("""
                PRAGMA user_version=44;
                UPDATE settings SET value='amount' WHERE key='invest_plan_mode';
                INSERT INTO invest_month_plans VALUES ('2026-01','amount',34567,'RUB');
                INSERT INTO accounts (id,name,type,currency_code,opening_date,created_at,updated_at)
                    VALUES ('a','Card','debit','RUB','2026-01-01','2026-01-01','2026-01-01');
                INSERT INTO transactions (id,type,date,account_id,amount,created_at,updated_at)
                    VALUES ('t','adjustment','2026-01-01','a',700,'2026-01-01','2026-01-01');
                INSERT INTO month_reviews (month,closed_at) VALUES ('2026-01','2026-02-01');
                INSERT INTO habit_goal (id,category_name,start_date,target)
                    VALUES ('g','Coffee','2026-01-01',4);
            """)
            for name in ("original", "saved", "preinstall", "candidate"):
                if name == "candidate":
                    sql, = migrations.glob("0045_*.sql")
                    source.executescript(sql.read_text(encoding="utf-8") + "\nPRAGMA user_version=45;")
                self.db.execute(f"ATTACH DATABASE ':memory:' AS {name}")
                self.db.deserialize(source.serialize(), name=name)

    def test_both_modes(self):
        verify(self.db, 44, 45)
        verify(self.db, 44, 45, app_backup=True)

    def apply_salary_migration(self):
        with closing(sqlite3.connect(":memory:")) as candidate:
            candidate.deserialize(self.db.serialize(name="candidate"))
            sql, = (here.parent / "crates/core/migrations").glob("0046_*.sql")
            candidate.executescript(sql.read_text(encoding="utf-8") + "\nPRAGMA user_version=46;")
            self.db.deserialize(candidate.serialize(), name="candidate")

    def test_report_upgrade(self):
        baseline = self.db.serialize(name="original")
        for source in (44, 45, 46):
            with self.subTest(source=source), closing(sqlite3.connect(":memory:")) as candidate:
                # original, saved and preinstall must represent the same source version.
                candidate.deserialize(baseline)
                for n in range(45, 49):
                    if n == source + 1:
                        for name in ("original", "saved", "preinstall"):
                            self.db.deserialize(candidate.serialize(), name=name)
                    sql, = (here.parent / "crates/core/migrations").glob(f"{n:04d}_*.sql")
                    candidate.executescript(sql.read_text(encoding="utf-8") + f"\nPRAGMA user_version={n};")
                self.db.deserialize(candidate.serialize(), name="candidate")
                verify(self.db, source, 48, app_backup=True)
                self.db.execute("UPDATE candidate.transactions SET amount=701")
                with self.assertRaises(ValueError):
                    verify(self.db, source, 48)
                self.db.rollback()

    def test_same_schema_48_new_history_cursor_only(self):
        with closing(sqlite3.connect(":memory:")) as candidate:
            candidate.deserialize(self.db.serialize(name="candidate"))
            for n in (46, 47, 48):
                sql, = (here.parent / "crates/core/migrations").glob(f"{n:04d}_*.sql")
                candidate.executescript(sql.read_text(encoding="utf-8") + f"\nPRAGMA user_version={n};")
            candidate.execute("INSERT INTO home_free_view VALUES(1,?)", ('{"at":{"free":700},"accounts":{}}',))
            candidate.commit()
            for name in ("original", "preinstall", "candidate"):
                self.db.deserialize(candidate.serialize(), name=name)
        verify(self.db, 48, 48, app_backup=True)
        self.db.execute("""UPDATE candidate.home_free_view SET snapshot=json_set(
            snapshot,'$.checkpoint',json('{"history":0,"tail":[1,"t"]}'))""")
        verify(self.db, 48, 48, app_backup=True)
        for sql in [
            "UPDATE candidate.home_free_view SET snapshot=json_set(snapshot,'$.at.free',0)",
            "UPDATE candidate.home_free_view SET snapshot=json_set(snapshot,'$.checkpoint.history',128)",
            "UPDATE candidate.transactions SET amount=701",
            "UPDATE preinstall.home_free_view SET snapshot='{}'",
        ]:
            self.db.execute("SAVEPOINT edit")
            self.db.execute(sql)
            with self.assertRaises(ValueError, msg=sql):
                verify(self.db, 48, 48, app_backup=True)
            self.db.execute("ROLLBACK TO edit")
            self.db.execute("RELEASE edit")

    def test_free_view_after_restart(self):
        self.apply_salary_migration()
        for name in ("original", "saved", "preinstall"):
            self.db.deserialize(self.db.serialize(name="candidate"), name=name)
        with closing(sqlite3.connect(":memory:")) as candidate:
            candidate.deserialize(self.db.serialize(name="candidate"))
            sql, = (here.parent / "crates/core/migrations").glob("0047_*.sql")
            candidate.executescript(sql.read_text(encoding="utf-8") + "\nPRAGMA user_version=47;")
            self.db.deserialize(candidate.serialize(), name="candidate")
        verify(self.db, 46, 47)
        self.db.execute("INSERT INTO candidate.home_free_view VALUES(1,?)", ('{"at":{"free":700},"accounts":{}}',))
        verify(self.db, 46, 47, app_backup=True)
        self.db.execute("UPDATE candidate.home_free_view SET snapshot='{}'")
        with self.assertRaises(ValueError):
            verify(self.db, 46, 47)
        self.db.execute("DELETE FROM candidate.home_free_view")
        self.db.execute("UPDATE candidate.transactions SET amount=701")
        with self.assertRaises(ValueError):
            verify(self.db, 46, 47)

    def test_salary_categories(self):
        for name in ("original", "saved", "preinstall"):
            self.db.deserialize(self.db.serialize(name="candidate"), name=name)
        self.apply_salary_migration()
        verify(self.db, 45, 46)
        verify(self.db, 45, 46, app_backup=True)
        self.db.execute("UPDATE candidate.settings SET value='wrong' WHERE key='salary_categories'")
        with self.assertRaises(ValueError):
            verify(self.db, 45, 46)

    def test_direct_upgrade_from_44(self):
        self.apply_salary_migration()
        verify(self.db, 44, 46)
        verify(self.db, 44, 46, app_backup=True)
        for sql in [
            "DELETE FROM candidate.settings WHERE key='salary_categories'",
            "UPDATE candidate.settings SET value='0' WHERE key='month_start_day'",
            "UPDATE candidate.habit_goal SET scope_kind='tag'",
            "UPDATE candidate.month_reviews SET closing_snapshot='{}'",
            "INSERT INTO candidate.statement_skip VALUES ('extra')",
            "DELETE FROM saved.habit_goal",
            "UPDATE preinstall.transactions SET amount=701",
        ]:
            with self.subTest(sql=sql):
                self.db.execute(sql)
                with self.assertRaises(ValueError):
                    verify(self.db, 44, 46, app_backup=True)
                self.db.rollback()

    def test_same_schema_45(self):
        self.db.executescript("""
            UPDATE candidate.habit_goal SET scope_kind='payee';
            UPDATE candidate.month_reviews SET closing_snapshot='{}';
            INSERT INTO candidate.statement_skip VALUES ('saved');
        """)
        for name in ("original", "preinstall"):
            self.db.deserialize(self.db.serialize(name="candidate"), name=name)
        verify(self.db, 45, 45)
        verify(self.db, 45, 45, app_backup=True)
        for sql in [
            "DELETE FROM preinstall.statement_skip",
            "UPDATE candidate.transactions SET amount=701",
            "UPDATE candidate.month_reviews SET closing_snapshot=NULL",
        ]:
            with self.subTest(sql=sql):
                self.db.execute(sql)
                with self.assertRaises(ValueError):
                    verify(self.db, 45, 45, app_backup=True)
                self.db.rollback()

    def test_unexpected_changes(self):
        for sql in [
            "UPDATE preinstall.transactions SET amount=701",
            "DELETE FROM saved.habit_goal",
            "UPDATE candidate.settings SET value='0' WHERE key='month_start_day'",
            "UPDATE candidate.habit_goal SET scope_kind='tag'",
            "UPDATE candidate.month_reviews SET closing_snapshot='{}'",
            "INSERT INTO candidate.statement_skip VALUES ('extra')",
        ]:
            with self.subTest(sql=sql):
                self.db.execute(sql)
                with self.assertRaises(ValueError):
                    verify(self.db, 44, 45, app_backup=True)
                self.db.rollback()


if __name__ == "__main__":
    unittest.main()
