import type { BankImportDecision, ImportPreview } from "./api";

export function accountsToRestore(
  preview: Pick<ImportPreview, "accountsToRestore" | "roundingTargets"> | null,
  decisions: Record<number, BankImportDecision>,
) {
  return (preview?.accountsToRestore ?? []).filter(account =>
    account.lines.some(line => {
      const action = decisions[line]?.action;
      if (action === "link") return preview?.roundingTargets?.[line] === account.id;
      return !action || action === "add";
    }));
}
