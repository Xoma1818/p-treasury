import { api, type Category, type Txn } from "../lib/api";
import { formatDate } from "../lib/dates";
import { useAction } from "../lib/useAction";
import { ErrorText, Modal } from "./Modal";

export type SpendingTarget = { category: Category } | { txn: Txn };

export function SpendingRuleDialog({ target, categories, onClose }: {
  target: SpendingTarget;
  categories: ReadonlyMap<string, Category>;
  onClose: () => void;
}) {
  const item = "category" in target ? target.category : target.txn;
  const category = "category" in target ? target.category : null;
  const txn = "txn" in target ? target.txn : null;
  const receipt = !!txn?.splitId;
  const inheritedId = category?.parentId ?? txn?.categoryId;
  const direct = inheritedId ? categories.get(inheritedId) : undefined;
  const source = direct?.parentId && !direct.spendingExcluded ? categories.get(direct.parentId) : direct;
  const inherited = !receipt && (!!source?.spendingExcludedEffective || (item.spendingExcludedEffective && !item.spendingExcluded));
  const actionLabel = inherited && item.spendingExcluded ? "Снять отдельное исключение" :
    item.spendingExcluded ? "Вернуть в расходы" : "Не учитывать в расходах";
  const inheritedOnly = inherited && !item.spendingExcluded;
  const save = useAction(
    () => category ? api.setCategorySpendingExcluded(item.id, !item.spendingExcluded) : api.setTransactionSpendingExcluded(item.id, !item.spendingExcluded),
    onClose,
    { singleSubmit: true },
  );
  const subject = txn ? [txn.payee || (receipt ? "Чек" : txn.categoryName || "Трата"), formatDate(txn.date)].join(" · ") : category?.name;
  return (
    <Modal title={category ? "Учёт категории" : receipt ? "Учёт чека" : txn?.refund ? "Учёт возврата" : "Учёт траты"} onClose={onClose} dismissDisabled={save.busy}>
      <div className="form">
        <strong>{subject}</strong>
        {txn?.inclusionOverride != null && <p>В журнале для этой операции вручную {txn.inclusionOverride ? "включён" : "выключен"} учёт. Чтобы снова использовать правила расходов, нажмите рядом с операцией «По умолчанию».</p>}
        {inherited && <p>Действует исключение категории {source ? `«${source.name}»` : "верхнего уровня"}. Его можно изменить в разделе «Категории».</p>}
        {!inheritedOnly && <p>
          {inherited ? "После снятия отдельного исключения продолжит действовать правило категории." :
            receipt ? "Настройка действует на все позиции чека и их возвраты. При возврате чека в расходы к каждой позиции снова применяются правила её категории." :
            category ? "Настройка действует на прошлые и будущие покупки этой категории, её подкатегорий и связанные возвраты. Для трат со своим исключением сохраняется их правило." :
            txn?.refund ? "Настройка определяет, уменьшает ли этот возврат сумму расходов." :
            "Настройка действует на эту покупку и связанные с ней возвраты."}
        </p>}
        <p className="hint">Правило применяется на Главной, в бюджете, отчётах и итогах журнала. Движение денег по счетам сохраняется.</p>
        <ErrorText error={save.error} />
        <div className="actions">
          <span className="spacer" />
          <button type="button" className="btn" disabled={save.busy} onClick={onClose}>{inheritedOnly ? "Закрыть" : "Отмена"}</button>
          {!inheritedOnly && <button type="button" className="btn primary" data-testid="spending-rule-apply" aria-busy={save.busy} disabled={save.busy} onClick={() => save.run()}>
            {actionLabel}
          </button>}
        </div>
      </div>
    </Modal>
  );
}
