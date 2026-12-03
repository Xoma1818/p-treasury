"""Check the original financial evidence once more after changing appearance."""
import json
import sys
from pathlib import Path

from fixture import inspect, logical_snapshot, check, read_only, INITIAL_LAYOUT

before, after, output = map(Path, sys.argv[1:])
with read_only(before) as db:
    layout, = db.execute("select value from settings where key='home_layout'").fetchone()
financial = inspect(before, 38, initial=layout == INITIAL_LAYOUT)
original, final = map(logical_snapshot, (before, after))
essential = ("accounts", "transactions", "categories", "exchange_rates", "invest_month_plans")
for table in essential:
    check(original[table], final[table], f"all columns and rows of {table}")
result = {k: financial[k] for k in ("schema", "transactionCount", "accounts", "totalBalanceRubMinor",
                                    "incomeRubMinor", "expenseRubMinor")}
result["identicalAfterAppearance"] = essential
output.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
