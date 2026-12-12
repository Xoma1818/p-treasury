import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useSyncExternalStore } from "react";
import { api } from "../lib/api";
import { currentBudgetGeneration, watchBudgetGeneration } from "../lib/uiPrefs";
import { PendingStatus } from "./PendingStatus";
import "./StorageFootprint.css";

const units = ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"];
const size = new Intl.NumberFormat("ru-RU", { maximumFractionDigits: 1 });

function Bytes({ value }: { value: number | null }) {
  if (value === null) return <>Недоступен</>;
  let scaled = value;
  let unit = 0;
  while (scaled >= 1000 && unit < units.length - 1) {
    scaled /= 1000;
    unit++;
  }
  return <span title={`${size.format(value)} Б`}>{size.format(scaled)} {units[unit]}</span>;
}

/** Монтируется только на вкладке «Данные и копии». При смене бюджета
 * результат предыдущего обхода не должен появиться даже на один кадр. */
export function StorageFootprint() {
  const generation = useSyncExternalStore(watchBudgetGeneration, currentBudgetGeneration);
  const scan = useQuery({
    queryKey: ["storageFootprint", generation],
    queryFn: api.storageFootprint,
    enabled: generation !== null,
    networkMode: "always",
    refetchOnWindowFocus: false,
    retry: false,
    gcTime: 0,
  });
  const data = scan.isError || generation === null ? null : scan.data;
  return (
    <section className="card storage-footprint" data-testid="storage-footprint" aria-labelledby="storage-heading">
      <header>
        <h2 id="storage-heading">Размер данных</h2>
        <button type="button" className="btn small" disabled={generation === null || scan.isFetching}
          aria-busy={scan.isFetching} onClick={() => void scan.refetch()} data-testid="storage-refresh">
          <RefreshCw size={15} aria-hidden="true" /> Обновить
        </button>
      </header>
      <PendingStatus busy={scan.isFetching}>Считаем размер файлов…</PendingStatus>
      {scan.isError && <p role="alert" className="error">Не удалось узнать размер данных. Повторите подсчёт.</p>}
      {data && (
        <div aria-live="polite" aria-busy={scan.isFetching}>
          <dl>
            <div><dt>Файл бюджета</dt><dd data-testid="storage-budget"><Bytes value={data.budgetBytes} /></dd></div>
            <div><dt>Копии Kazna · {data.backupCount}</dt><dd data-testid="storage-backups"><Bytes value={data.backupBytes} /></dd></div>
            <div><dt>Временные файлы · {data.temporaryCount}</dt><dd data-testid="storage-temporary"><Bytes value={data.temporaryBytes} /></dd></div>
            <div><dt>{data.partial ? "Учтено" : "Всего"}</dt><dd data-testid="storage-total"><Bytes value={data.totalBytes} /></dd></div>
          </dl>
          {data.partial && <p className="warn" data-testid="storage-partial">Неполный подсчёт. {data.issues.join(" ")}</p>}
        </div>
      )}
      <p className="hint">
        Учитываем открытый бюджет и копии всех бюджетов в основной и выбранной папках Kazna, включая историю,
        архив и файлы Excel. Временные файлы включают журналы SQLite, WAL, SHM и незавершённые копии .part.
        Отдельные ручные выгрузки за пределами этих папок не учитываются.
      </p>
    </section>
  );
}
