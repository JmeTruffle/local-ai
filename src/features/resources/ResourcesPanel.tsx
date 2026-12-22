import type { ReactNode } from "react";

import type { ProcessMetrics, ResourcesSnapshot } from "@/shared/ipc/resources";

import { gb, mbPerSec, size, usedOfTotal } from "./format";

function Row({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return (
    <div className="grid grid-cols-[9rem_1fr] gap-3 py-1" title={hint}>
      <dt className="text-caption text-muted-foreground">{label}</dt>
      <dd className="min-w-0 text-caption tabular-nums">{children}</dd>
    </div>
  );
}

function NoData({ reason }: { reason: string }) {
  return (
    <span className="text-muted-foreground" title={reason}>
      нет данных
    </span>
  );
}

function processLine(p: ProcessMetrics) {
  return (
    <>
      Private Bytes {size(p.privateBytes)} · Working Set {size(p.workingSetBytes)}
      <span className="block text-meta text-muted-foreground">
        Working Set включает общие страницы; Private Working Set — нет данных
        {p.processCount > 1 ? ` · процессов: ${p.processCount}` : ""}
      </span>
    </>
  );
}

const time = (ms: number) => new Date(ms).toLocaleTimeString("ru-RU");

/**
 * «Ресурсы» (plan, section 3.1): only real values with units, «нет данных»
 * with a reason otherwise. No charts and no history.
 */
export function ResourcesPanel({ snapshot }: { snapshot: ResourcesSnapshot | null }) {
  if (snapshot === null) {
    return <p className="text-caption text-muted-foreground">Данные о ресурсах ещё не получены.</p>;
  }
  const { memory, gpu, app, server } = snapshot;
  const gpuReason = gpu.unavailableReason ?? "Видеокарта NVIDIA не найдена";
  const io = [app, server].filter((p): p is ProcessMetrics => p !== null);
  return (
    <div className="grid gap-2">
      <div className="flex items-baseline justify-between gap-3">
        <h2 className="font-semibold">Ресурсы</h2>
        <span className="text-meta text-muted-foreground tabular-nums">
          Обновлено {time(snapshot.takenAtMs)}
        </span>
      </div>
      <dl className="divide-y">
        <Row label="Процессор">
          {snapshot.cpuPercent === null ? (
            <NoData reason="Загрузка считается между двумя замерами" />
          ) : (
            `${Math.round(snapshot.cpuPercent)} %`
          )}
        </Row>
        <Row label="Память">
          {memory ? (
            <>
              {usedOfTotal(memory.totalBytes - memory.availableBytes, memory.totalBytes)}
              <span className="block text-meta text-muted-foreground">
                доступно {gb(memory.availableBytes)} ГБ
              </span>
            </>
          ) : (
            <NoData reason="Система не сообщила объём памяти" />
          )}
        </Row>
        <Row
          label="Сверх RAM"
          hint="Выделенная память (commit), которую может обеспечить только файл подкачки. 0, пока всё помещается в RAM."
        >
          {memory ? (
            usedOfTotal(memory.commitOverRamBytes, memory.commitOverRamLimitBytes)
          ) : (
            <NoData reason="Система не сообщила объём памяти" />
          )}
        </Row>
        <Row label="Файл подкачки">
          <NoData reason="Использование файла подкачки требует счётчиков PDH/WMI; приложение их не читает" />
        </Row>
        <Row label="Видеокарта">
          {gpu.utilPercent === null && gpu.temperatureC === null ? (
            <NoData reason={gpuReason} />
          ) : (
            <>
              {gpu.utilPercent !== null && `${gpu.utilPercent} %`}
              {gpu.utilPercent !== null && gpu.temperatureC !== null && " · "}
              {gpu.temperatureC !== null && `${gpu.temperatureC} °C`}
              {gpu.name && <span className="block truncate text-meta text-muted-foreground">{gpu.name}</span>}
            </>
          )}
        </Row>
        <Row label="Видеопамять" hint="Вся видеопамять системы: Windows не сообщает её по процессам">
          {gpu.vramUsedBytes !== null && gpu.vramTotalBytes !== null ? (
            usedOfTotal(gpu.vramUsedBytes, gpu.vramTotalBytes)
          ) : (
            <NoData reason={gpuReason} />
          )}
        </Row>
        <Row label="Shared GPU memory">
          <NoData reason="Требует счётчиков PDH; значение записывает скрипт замеров" />
        </Row>
        {snapshot.disks.map((disk) => (
          <Row key={disk.mount} label={disk.role === "data" ? "Диск данных" : "Диск модели"}>
            свободно {gb(disk.availableBytes)} из {gb(disk.totalBytes)} ГБ
            <span className="block font-mono text-meta text-muted-foreground">{disk.mount}</span>
          </Row>
        ))}
        <Row label="Активность диска" hint="Чтение и запись приложения и сервера модели">
          {io.length > 0 ? (
            `чтение ${mbPerSec(io.reduce((s, p) => s + p.diskReadBytesPerSec, 0))} · запись ${mbPerSec(io.reduce((s, p) => s + p.diskWriteBytesPerSec, 0))}`
          ) : (
            <NoData reason="Процессы приложения не найдены" />
          )}
        </Row>
        <Row label="Local AI" hint="Приложение и его процессы WebView2, без сервера модели">
          {app ? processLine(app) : <NoData reason="Процессы приложения не найдены" />}
        </Row>
        <Row label="Сервер модели">
          {server ? (
            processLine(server)
          ) : (
            <span className="text-muted-foreground">не запущен приложением</span>
          )}
        </Row>
      </dl>
    </div>
  );
}
