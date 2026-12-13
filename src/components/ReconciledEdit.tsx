import { createRoot } from "react-dom/client";
import { formatDate } from "../lib/dates";
import type { EditWarning } from "../lib/reconciledEdit";
import { currentBudgetGeneration, watchBudgetGeneration } from "../lib/uiPrefs";
import { Modal } from "./Modal";

let open = false;
export function askBeforeEdit({ count, through }: EditWarning): Promise<boolean> {
  if (open || currentBudgetGeneration() === null) return Promise.resolve(false);
  open = true;
  return new Promise(resolve => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const stop = watchBudgetGeneration(() => close(false));
    const close = (answer: boolean) => {
      stop();
      root.unmount();
      container.remove();
      open = false;
      resolve(answer);
    };
    root.render(
      <Modal title="Изменить данные после сверки?" onClose={() => close(false)} focusClose>
        <p>Записей в сверенном периоде — {count}. Последняя дата сверки для затронутых счетов — {formatDate(through)}.</p>
        <p>Изменения могут повлиять на итоги. Если изменятся движения денег, снова сверьте остатки с банком.</p>
        <div className="actions">
          <button type="button" className="btn" onClick={() => close(false)}>Отменить правку</button>
          <button type="button" className="btn primary" data-testid="confirm-reconciled" onClick={() => close(true)}>Всё равно изменить</button>
        </div>
      </Modal>,
    );
  });
}
