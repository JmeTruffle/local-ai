import { AlertCircle, AlertTriangle, FolderOpen, Info } from "lucide-react";
import { useState, type ReactNode } from "react";

import type { InstallSummary, ModelProfile, RuntimeSettings, RuntimeSnapshot } from "@/shared/ipc/runtime";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { CollapsibleSection } from "@/shared/ui/collapsible";
import { Facts, Mono, PageHeader, Section } from "@/shared/ui/layout";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/shared/ui/select";

import {
  FAILURE_TITLES,
  advancedParameters,
  formatContext,
  formatGib,
  modelName,
  stateLine,
  stateTone,
} from "@/features/runtime/format";
import { isActive } from "@/features/runtime/format";
import { StatusDot } from "@/features/runtime/StatusDot";
import type { UseRuntime } from "@/features/runtime/useRuntime";

import { LogPanel } from "./LogPanel";

type Ready = Extract<UseRuntime["view"], { status: "ready" }>;

function activeProfile(settings: RuntimeSettings): ModelProfile | undefined {
  return settings.profiles.find((profile) => profile.id === settings.activeProfileId);
}

/** The one main action of the model row, by state (design.md, "Состояния модели"). */
function MainAction({ view, rt }: { view: Ready; rt: UseRuntime }) {
  const { state } = view.runtime;
  switch (state.state) {
    case "stopped":
      return (
        <Button
          disabled={view.pending}
          onClick={() => {
            rt.start(false);
          }}
        >
          Запустить
        </Button>
      );
    case "starting":
      // Never disabled: loading must always be cancellable.
      return (
        <Button variant="outline" onClick={rt.stop}>
          Отменить
        </Button>
      );
    case "ready":
      return (
        <Button variant="outline" onClick={rt.stop}>
          Остановить
        </Button>
      );
    case "stopping":
      return (
        <Button variant="outline" disabled title="Приложение ждёт завершения процесса сервера">
          Остановка…
        </Button>
      );
    case "failed":
      return state.processAlive ? (
        <Button variant="outline" onClick={rt.stop}>
          Остановить
        </Button>
      ) : (
        <Button
          disabled={view.pending}
          onClick={() => {
            rt.start(false);
          }}
        >
          Запустить снова
        </Button>
      );
    case "external":
      return (
        <Button variant="outline" onClick={rt.disconnect}>
          Отключиться
        </Button>
      );
  }
}

function ModelRow({
  summary,
  profile,
  view,
  elapsed,
  rt,
  onShowLog,
}: {
  summary: InstallSummary;
  profile: ModelProfile | undefined;
  view: Ready;
  elapsed: number | null;
  rt: UseRuntime;
  onShowLog: () => void;
}) {
  const { state } = view.runtime;
  const specs = [
    formatGib(summary.modelBytes),
    profile && `контекст ${formatContext(profile.ctxSize)}`,
    "vision",
    summary.release,
  ].filter(Boolean);
  return (
    <li className="@container rounded-lg border bg-background">
      <div className="flex min-h-12 flex-wrap items-center gap-x-3 gap-y-2 px-3 py-2">
        <StatusDot tone={stateTone(state)} />
        <div className="min-w-0 flex-1 basis-48">
          <p className="truncate font-semibold" title={summary.modelFile}>
            {modelName(summary.modelFile)}
          </p>
          <p className="truncate text-caption text-muted-foreground tabular-nums">{specs.join(" · ")}</p>
        </div>
        <div className="grid min-w-0 justify-items-start gap-0.5 @lg:justify-items-end">
          <span role="status" className="text-caption tabular-nums">
            {stateLine(state, elapsed)}
          </span>
          {profile && <span className="text-meta text-muted-foreground">Профиль {profile.name}</span>}
        </div>
        {/* Right edge of the row: compact live metrics of this model arrive in stage 4. */}
        <div className="flex items-center gap-2">
          {state.state === "failed" && (
            <Button variant="ghost" size="sm" onClick={onShowLog}>
              Подробнее
            </Button>
          )}
          <MainAction view={view} rt={rt} />
        </div>
      </div>
    </li>
  );
}

function StatusAlerts({ view, rt }: { view: Ready; rt: UseRuntime }) {
  const { state, preflight } = view.runtime;
  const externalPort = state.state === "failed" ? preflight?.externalServerPort : undefined;
  const issues = preflight ? [...preflight.blockers, ...preflight.warnings] : [];
  return (
    <>
      {view.actionError && (
        <Alert variant="destructive">
          <AlertCircle aria-hidden />
          <AlertTitle>Действие не выполнено</AlertTitle>
          <AlertDescription>{view.actionError.message}</AlertDescription>
        </Alert>
      )}
      {state.state === "failed" && (
        <Alert variant={state.code === "PREFLIGHT_WARNINGS" ? "warning" : "destructive"}>
          {state.code === "PREFLIGHT_WARNINGS" ? <AlertTriangle aria-hidden /> : <AlertCircle aria-hidden />}
          <AlertTitle>{FAILURE_TITLES[state.code]}</AlertTitle>
          <AlertDescription>
            <p className="whitespace-pre-wrap break-all select-text">{state.message}</p>
            {issues.length > 0 && (
              <ul className="list-disc pl-4">
                {issues.map((issue) => (
                  <li key={`${issue.code}-${issue.message}`}>{issue.message}</li>
                ))}
              </ul>
            )}
            {state.processAlive && (
              <p>Процесс ещё не завершён: новый запуск невозможен. Нажмите «Остановить» ещё раз.</p>
            )}
            <div className="flex flex-wrap gap-2">
              {state.code === "PREFLIGHT_WARNINGS" && !state.processAlive && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={view.pending}
                  onClick={() => {
                    rt.start(true);
                  }}
                >
                  Запустить всё равно
                </Button>
              )}
              {externalPort != null && (
                <Button size="sm" variant="outline" onClick={rt.connect}>
                  Подключиться к серверу на порту {externalPort}
                </Button>
              )}
            </div>
          </AlertDescription>
        </Alert>
      )}
      {state.state === "ready" && !state.checks.corsRestricted && (
        <Alert variant="warning">
          <AlertTriangle aria-hidden />
          <AlertTitle>CORS не ограничен</AlertTitle>
          <AlertDescription>
            Сервер отвечает сайтам с чужим Origin. Запросы без ключа отклоняются.
          </AlertDescription>
        </Alert>
      )}
      {state.state === "external" && (
        <Alert variant="info">
          <Info aria-hidden />
          <AlertTitle>
            Внешний сервер{" "}
            {state.healthy === null ? "проверяется" : state.healthy ? "отвечает" : "не отвечает"}
          </AlertTitle>
          <AlertDescription>
            Этот сервер запущен не приложением: оно его не остановит и не передаёт ему ключ. Сервер,
            запущенный штатным скриптом, может работать без API-ключа и с CORS для любых сайтов.
          </AlertDescription>
        </Alert>
      )}
    </>
  );
}

function Checks({ snapshot }: { snapshot: RuntimeSnapshot }) {
  const { state, preflight, build } = snapshot;
  const items: [string, ReactNode][] = [];
  if (state.state === "ready") {
    items.push(
      ["API-ключ", state.checks.authEnforced ? "обязателен (проверено)" : "не требуется"],
      ["CORS", state.checks.corsRestricted ? "чужие сайты не допущены (проверено)" : "чужой Origin допущен"],
      [
        "Файл модели",
        state.checks.modelPathMatches === null
          ? "сервер не сообщает путь"
          : state.checks.modelPathMatches
            ? "совпадает с профилем"
            : "не совпадает",
      ],
      ["Контекст сервера", state.checks.ctxSize === null ? "не сообщается" : String(state.checks.ctxSize)],
    );
    if (build) items.push(["Сборка сервера", <Mono key="build">{build.version}</Mono>]);
  }
  if (preflight) {
    const { memory } = preflight;
    items.push(
      [
        "RAM до запуска",
        memory.ramAvailableBytes !== null && memory.ramTotalBytes !== null
          ? `доступно ${formatGib(memory.ramAvailableBytes)} из ${formatGib(memory.ramTotalBytes)}`
          : "нет данных",
      ],
      [
        "VRAM до запуска",
        memory.vramFreeBytes !== null && memory.vramTotalBytes !== null
          ? `свободно ${formatGib(memory.vramFreeBytes)} из ${formatGib(memory.vramTotalBytes)} (вся система)`
          : `нет данных${memory.vramUnavailableReason ? `: ${memory.vramUnavailableReason}` : ""}`,
      ],
    );
  }
  if (items.length === 0) return null;
  return (
    <Section title="Проверки">
      <Facts items={items} />
    </Section>
  );
}

function Details({
  view,
  summary,
  profile,
  rt,
  logOpen,
  onLogOpenChange,
}: {
  view: Ready;
  summary: InstallSummary;
  profile: ModelProfile | undefined;
  rt: UseRuntime;
  logOpen: boolean;
  onLogOpenChange: (open: boolean) => void;
}) {
  const running = isActive(view.runtime);
  const { settings } = view;
  return (
    <div className="grid max-w-form gap-6">
      <StatusAlerts view={view} rt={rt} />
      <Section title="Основная конфигурация">
        <Facts
          items={[
            [
              "Профиль",
              <div key="profile" className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <Select
                  value={settings.activeProfileId}
                  onValueChange={rt.setProfile}
                  disabled={view.pending}
                >
                  <SelectTrigger aria-label="Профиль модели">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {settings.profiles.map((p) => (
                      <SelectItem key={p.id} value={p.id}>
                        {p.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                {running && (
                  <span className="text-caption text-muted-foreground">Применится при следующем запуске</span>
                )}
              </div>,
            ],
            [
              "Контекст",
              profile
                ? `${formatContext(profile.ctxSize)} (${profile.ctxSize.toLocaleString("ru-RU")} токенов)`
                : "—",
            ],
            ["Файл модели", <Mono key="model">{summary.modelFile}</Mono>],
            ["Vision-проектор", <Mono key="mmproj">{summary.mmprojFile}</Mono>],
            ["Сборка", <Mono key="release">{summary.release ?? "нет .llama_release"}</Mono>],
          ]}
        />
      </Section>
      <Checks snapshot={view.runtime} />
      <div className="grid gap-2">
        {profile && (
          <CollapsibleSection
            title="Расширенная конфигурация"
            hint="задаётся профилем, применяется при запуске"
          >
            <Facts
              items={advancedParameters(profile).map(([label, value]) => [
                label,
                <Mono key={label}>{value}</Mono>,
              ])}
            />
          </CollapsibleSection>
        )}
        <CollapsibleSection title="Журнал сервера" open={logOpen} onOpenChange={onLogOpenChange}>
          <LogPanel revision={view.runtime.seq} />
        </CollapsibleSection>
      </div>
    </div>
  );
}

function NoInstall({ view, rt }: { view: Ready; rt: UseRuntime }) {
  const install = view.settings.install;
  return (
    <div className="grid max-w-form gap-3">
      {install?.error ? (
        <Alert variant="destructive">
          <AlertCircle aria-hidden />
          <AlertTitle>Установка не прошла проверку</AlertTitle>
          <AlertDescription>
            <Mono>{install.root}</Mono>
            <p>{install.error}</p>
          </AlertDescription>
        </Alert>
      ) : (
        <div className="grid gap-1 rounded-lg border px-4 py-4">
          <p className="font-semibold">Установка Bonsai не выбрана</p>
          <p className="text-caption text-muted-foreground">
            Укажите папку установленной Bonsai. Приложение только читает её файлы и запускает её llama-server.
          </p>
        </div>
      )}
      <div>
        <Button
          variant="outline"
          disabled={view.pending || isActive(view.runtime)}
          onClick={rt.selectInstall}
        >
          <FolderOpen strokeWidth={1.75} aria-hidden />
          {install === null ? "Выбрать папку…" : "Изменить папку…"}
        </Button>
      </div>
    </div>
  );
}

export function ModelsPage({ rt, elapsed }: { rt: UseRuntime; elapsed: number | null }) {
  const { view } = rt;
  const [logOpen, setLogOpen] = useState(false);
  return (
    <div className="grid gap-6">
      <PageHeader
        title="Модели"
        description="Установленные модели и локальный сервер llama-server на 127.0.0.1."
      />
      {view.status === "loading" && <p className="text-caption text-muted-foreground">Загрузка…</p>}
      {view.status === "error" && (
        <Alert variant="destructive" className="max-w-form">
          <AlertCircle aria-hidden />
          <AlertTitle>Управление моделью недоступно</AlertTitle>
          <AlertDescription>
            <p>{view.error.message}</p>
            {view.error.code !== "STORAGE_UNAVAILABLE" && (
              <Button variant="outline" size="sm" onClick={rt.reload}>
                Повторить
              </Button>
            )}
          </AlertDescription>
        </Alert>
      )}
      {view.status === "ready" &&
        (view.settings.install?.summary ? (
          <>
            <ul aria-label="Установленные модели" className="grid gap-2">
              <ModelRow
                summary={view.settings.install.summary}
                profile={activeProfile(view.settings)}
                view={view}
                elapsed={elapsed}
                rt={rt}
                onShowLog={() => {
                  setLogOpen(true);
                }}
              />
            </ul>
            <Details
              view={view}
              summary={view.settings.install.summary}
              profile={activeProfile(view.settings)}
              rt={rt}
              logOpen={logOpen}
              onLogOpenChange={setLogOpen}
            />
          </>
        ) : (
          <NoInstall view={view} rt={rt} />
        ))}
    </div>
  );
}
