"""Observe startup side effects in a freshly created Kazna QA profile."""
import argparse
from contextlib import closing
from datetime import date
import json
from pathlib import Path
import sqlite3


def scheduler_marker(value):
    if value == "":
        return False
    if isinstance(value, str):
        try:
            monday = date.fromisoformat(value)
            if monday.isoformat() == value and monday.weekday() == 0:
                return True
        except ValueError:
            pass
    return None


def theme_marker(value):
    if not isinstance(value, str):
        return None
    try:
        prefs = json.loads(value)
    except ValueError:
        return None
    if not isinstance(prefs, dict):
        return None
    if "p-treasury-theme" not in prefs:
        return False
    # A fresh WebView profile uses the default dark theme.
    return True if prefs["p-treasury-theme"] == "dark" else None


def probe(database):
    result = {"status": "unavailable", "schedulerMarker": None, "uiThemeMarker": None}
    if not database.is_file():
        return {**result, "reason": "database file missing or inaccessible"}
    try:
        # Read the live WAL as well as the database, with a bounded lock wait.
        with closing(sqlite3.connect(database.resolve().as_uri() + "?mode=ro",
                                     uri=True, timeout=1.0)) as conn:
            rows = dict(conn.execute(
                "SELECT key, value FROM settings WHERE key IN ('weekly_summary_sent', 'ui_prefs')"
            ))
    except (sqlite3.Error, OSError) as exc:
        return {**result, "reason": str(exc)}
    result["schedulerMarker"] = scheduler_marker(rows.get("weekly_summary_sent"))
    result["uiThemeMarker"] = theme_marker(rows.get("ui_prefs"))
    if result["schedulerMarker"] is None or result["uiThemeMarker"] is None:
        return {**result, "status": "incomplete", "reason": "missing or unexpected marker data"}
    result["status"] = "ok"
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("database", type=Path, help="budget.db in this run's fresh test profile")
    print(json.dumps(probe(parser.parse_args().database)))
