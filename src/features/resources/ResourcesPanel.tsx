import type { ReactNode } from "react";

import type { ProcessMetrics, ResourcesSnapshot } from "@/shared/ipc/resources";
import { cn } from "@/shared/lib/cn";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/shared/ui/tooltip";

import { gb, LOW_RAM_BYTES, LOW_VRAM_BYTES, mbPerSec, size, usedOfTotal } from "./format";
import { useFreshResources } from "./useResources";

/** A label whose explanation is in a tooltip instead of a repeated line. */
function Label({ children, hint }: { children: string; hint?: string | undefined }) {
  if (!hint) return <>{children}</>;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          tabIndex={0}
          className="cursor-help underline decoration-dotted underline-offset-2 outline-none"
        >
          {children}
        </span>
      </TooltipTrigger>
      <TooltipContent className="max-w-64">{hint}</TooltipContent>
    </Tooltip>
  );
}

/** One of the main numbers at the top. */
function Main({
  label,
  hint,
  value,
  sub,
  low,
}: {
  label: string;
  hint?: string | undefined;
  value: string | null;
  sub?: string | null;
  low?: boolean;
}) {
  return (
    <div className="grid min-w-0 content-start gap-0.5">
      <dt className="text-meta text-muted-foreground">
        <Label hint={hint}>{label}</Label>
      </dt>
      <dd className={cn("font-semibold tabular-nums", low && "text-warning")}>
        {value ?? <span className="font-normal text-muted-foreground">нет данных</span>}
      </dd>
      {sub && <dd className="truncate text-meta text-muted-foreground tabular-nums">{sub}</dd>}
    </div>
  );
}

function Row({ label, hint, children }: { label: string; hint?: string | undefined; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[8rem_1fr] gap-3 py-1">
      <dt className="text-caption text-muted-foreground">
        <Label hint={hint}>{label}</Label>
      </dt>
      <dd className="min-w-0 text-caption tabular-nums">{children}</dd>
    </div>
  );
}

const processLine = (p: ProcessMetrics) =>
  `${size(p.privateBytes)} · WS ${size(p.workingSetBytes)}` +
  (p.processCount > 1 ? ` · ${p.processCount} проц.` : "");

const PROCESS_HINT =
  "Private Bytes — собственная выделенная память. WS (Working Set) включает общие страницы, поэтому его не складывают с другими процессами. Private Working Set приложение не читает.";

const time = (ms: number) => new Date(ms).toLocaleTimeString("ru-RU");

/**
 * «Ресурсы» (plan, section 3.1): the main numbers first, technical details
 * below, explanations in tooltips. Only real values with units; «нет данных»
 * otherwise. No charts and no history.
 */
export function ResourcesPanel({ snapshot: latest }: { snapshot: ResourcesSnapshot | null }) {
  const snapshot = useFreshResources(latest);
  if (snapshot === null) {
    return <p className="text-caption text-muted-foreground">Данные о ресурсах ещё не получены.</p>;
  }
  const { memory, gpu, app, server } = snapshot;
  const gpuReason = gpu.unavailableReason ?? "Видеокарта NVIDIA не найдена";
  const io = [app, server].filter((p): p is ProcessMetrics => p !== null);
  const vram =
    gpu.vramUsedBytes !== null && gpu.vramTotalBytes !== null
      ? { used: gpu.vramUsedBytes, total: gpu.vramTotalBytes }
      : null;
  const gpuLoad = [
    gpu.utilPercent !== null ? `${gpu.utilPercent} %` : null,
    gpu.temperatureC !== null ? `${gpu.temperatureC} °C` : null,
  ].filter((v) => v !== null);
  return (
    <div className="grid gap-3">
      <div className="flex items-baseline justify-between gap-3">
        <h2 className="font-semibold">Ресурсы</h2>
        <span className="text-meta text-muted-foreground tabular-nums">
          <Label hint="Время последнего замера. Замер раз в 2 с, при свёрнутом окне — раз в 10 с, во время загрузки модели — раз в 1 с.">
            {`Замер ${time(snapshot.takenAtMs)}`}
          </Label>
        </span>
      </div>

      <dl className="grid grid-cols-2 gap-x-4 gap-y-3">
        <Main
          label="Память"
          value={memory ? usedOfTotal(memory.totalBytes - memory.availableBytes, memory.totalBytes) : null}
          sub={memory ? `доступно ${gb(memory.availableBytes)} ГБ` : null}
          low={memory !== null && memory.availableBytes < LOW_RAM_BYTES}
        />
        <Main
          label="Видеопамять"
          hint="Вся видеопамять системы: Windows не сообщает её по процессам."
          value={vram ? usedOfTotal(vram.used, vram.total) : null}
          sub={vram ? null : gpuReason}
          low={vram !== null && vram.total - vram.used < LOW_VRAM_BYTES}
        />
        <Main
          label="Процессор"
          hint="Загрузка всех ядер, среднее между двумя замерами."
          value={snapshot.cpuPercent === null ? null : `${Math.round(snapshot.cpuPercent)} %`}
        />
        <Main
          label="Видеокарта"
          value={gpuLoad.length > 0 ? gpuLoad.join(" · ") : null}
          sub={gpuLoad.length > 0 ? gpu.name : gpuReason}
        />
      </dl>

      <section className="grid gap-1">
        <h3 className="text-caption font-semibold text-muted-foreground">Подробности</h3>
        <dl className="divide-y">
          <Row
            label="Local AI"
            hint={`Приложение и его процессы WebView2, без сервера модели. ${PROCESS_HINT}`}
          >
            {app ? processLine(app) : <span className="text-muted-foreground">процессы не найдены</span>}
          </Row>
          <Row label="Сервер модели" hint={PROCESS_HINT}>
            {server ? (
              processLine(server)
            ) : (
              <span className="text-muted-foreground">не запущен приложением</span>
            )}
          </Row>
          <Row
            label="Сверх RAM"
            hint="Выделенная память (commit), которую может обеспечить только файл подкачки. 0, пока всё помещается в RAM."
          >
            {memory ? usedOfTotal(memory.commitOverRamBytes, memory.commitOverRamLimitBytes) : "нет данных"}
          </Row>
          {snapshot.disks.map((disk) => (
            <Row
              key={disk.mount}
              label={disk.role === "data" ? "Диск данных" : "Диск модели"}
              hint={disk.mount}
            >
              свободно {gb(disk.availableBytes)} из {gb(disk.totalBytes)} ГБ
            </Row>
          ))}
          <Row label="Чтение/запись" hint="Чтение и запись диска приложением и сервером модели вместе.">
            {io.length > 0
              ? `${mbPerSec(io.reduce((s, p) => s + p.diskReadBytesPerSec, 0))} / ${mbPerSec(io.reduce((s, p) => s + p.diskWriteBytesPerSec, 0))}`
              : "нет данных"}
          </Row>
        </dl>
        <p className="text-meta text-muted-foreground">
          <Label hint="Нужны счётчики PDH/WMI, которые приложение не читает; эти значения записывают скрипты замеров.">
            Нет данных: файл подкачки, shared GPU memory
          </Label>
        </p>
      </section>
    </div>
  );
}
