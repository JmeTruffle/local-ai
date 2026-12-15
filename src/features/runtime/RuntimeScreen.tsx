import { AlertCircle, AlertTriangle } from "lucide-react";
import type { ReactNode } from "react";

import type { PreflightReport, RuntimeSettings, RuntimeSnapshot } from "@/shared/ipc/runtime";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/shared/ui/card";
import { Label } from "@/shared/ui/label";
import { RadioGroup, RadioGroupItem } from "@/shared/ui/radio-group";
import { Switch } from "@/shared/ui/switch";

import { FAILURE_TITLES, formatGib, profileDetails, stateLabel } from "./format";
import { LogPanel } from "./LogPanel";
import { type UseRuntime, useRuntime } from "./useRuntime";

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[10rem_1fr] gap-3 py-1">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0 break-all select-text">{children}</dd>
    </div>
  );
}

function isActive(snapshot: RuntimeSnapshot): boolean {
  const { state } = snapshot;
  return (
    state.state === "starting" ||
    state.state === "ready" ||
    state.state === "stopping" ||
    state.state === "external" ||
    (state.state === "failed" && state.processAlive)
  );
}

function InstallSection({
  settings,
  locked,
  rt,
}: {
  settings: RuntimeSettings;
  locked: boolean;
  rt: UseRuntime;
}) {
  const install = settings.install;
  return (
    <section aria-labelledby="install-title" className="grid gap-2">
      <h3 id="install-title" className="text-sm font-medium">
        Установка Bonsai
      </h3>
      {install === null ? (
        <p className="text-sm text-muted-foreground">Папка установки не выбрана.</p>
      ) : (
        <dl className="text-sm">
          <Row label="Папка">{install.root}</Row>
          {install.summary && (
            <>
              <Row label="Сборка">{install.summary.release ?? "нет .llama_release"}</Row>
              <Row label="Модель">
                {install.summary.modelFile} ({formatGib(install.summary.modelBytes)})
              </Row>
              <Row label="Vision-проектор">{install.summary.mmprojFile}</Row>
            </>
          )}
        </dl>
      )}
      {install?.error && (
        <Alert variant="destructive">
          <AlertCircle aria-hidden />
          <AlertTitle>Установка не прошла проверку</AlertTitle>
          <AlertDescription>{install.error}</AlertDescription>
        </Alert>
      )}
      <div>
        <Button variant="outline" size="sm" disabled={locked} onClick={rt.selectInstall}>
          {install === null ? "Выбрать папку…" : "Изменить папку…"}
        </Button>
      </div>
      <p className="text-xs text-muted-foreground">
        Приложение только читает файлы установки и запускает её llama-server; файлы не изменяются.
      </p>
    </section>
  );
}

function ProfileSection({
  settings,
  running,
  rt,
}: {
  settings: RuntimeSettings;
  running: boolean;
  rt: UseRuntime;
}) {
  return (
    <section aria-labelledby="profile-title" className="grid gap-2">
      <h3 id="profile-title" className="text-sm font-medium">
        Профиль
      </h3>
      <RadioGroup aria-label="Профиль модели" value={settings.activeProfileId} onValueChange={rt.setProfile}>
        {settings.profiles.map((profile) => (
          <div key={profile.id} className="grid grid-cols-[auto_1fr] items-start gap-x-3 gap-y-0.5">
            <RadioGroupItem id={`profile-${profile.id}`} value={profile.id} className="mt-0.5" />
            <Label htmlFor={`profile-${profile.id}`}>{profile.name}</Label>
            <span />
            <span className="text-xs text-muted-foreground">{profileDetails(profile)}</span>
          </div>
        ))}
      </RadioGroup>
      {running && (
        <p className="text-xs text-muted-foreground">Смена профиля применится при следующем запуске.</p>
      )}
    </section>
  );
}

function MemoryRows({ report }: { report: PreflightReport }) {
  const { memory } = report;
  return (
    <dl className="text-sm">
      <Row label="RAM до запуска">
        {memory.ramAvailableBytes !== null && memory.ramTotalBytes !== null
          ? `доступно ${formatGib(memory.ramAvailableBytes)} из ${formatGib(memory.ramTotalBytes)}`
          : "нет данных"}
      </Row>
      <Row label="VRAM до запуска">
        {memory.vramFreeBytes !== null && memory.vramTotalBytes !== null
          ? `свободно ${formatGib(memory.vramFreeBytes)} из ${formatGib(memory.vramTotalBytes)} (вся система, не модель)`
          : `нет данных${memory.vramUnavailableReason ? `: ${memory.vramUnavailableReason}` : ""}`}
      </Row>
    </dl>
  );
}

function StatusSection({ snapshot, rt }: { snapshot: RuntimeSnapshot; rt: UseRuntime }) {
  const { state, preflight } = snapshot;
  const canStop =
    state.state === "starting" ||
    state.state === "ready" ||
    state.state === "stopping" ||
    (state.state === "failed" && state.processAlive);
  const canStart = state.state === "stopped" || (state.state === "failed" && !state.processAlive);
  const externalPort = state.state === "failed" ? preflight?.externalServerPort : undefined;

  return (
    <section aria-labelledby="status-title" className="grid gap-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <h3 id="status-title" className="text-sm font-medium">
          Состояние:
        </h3>
        <span role="status" className="text-sm">
          {stateLabel(state)}
          {"pid" in state && state.pid !== null && ` · PID ${String(state.pid)}`}
          {"port" in state && ` · порт ${String(state.port)}`}
        </span>
      </div>

      <div className="flex flex-wrap gap-2">
        {canStart && (
          <Button
            size="sm"
            onClick={() => {
              rt.start(false);
            }}
          >
            Запустить
          </Button>
        )}
        {canStop && (
          // Never disabled: stop must stay available during preflight and loading.
          <Button size="sm" variant="secondary" onClick={rt.stop}>
            Остановить
          </Button>
        )}
        {state.state === "external" && (
          <Button size="sm" variant="secondary" onClick={rt.disconnect}>
            Отключиться
          </Button>
        )}
      </div>

      {state.state === "failed" && (
        <Alert variant="destructive">
          <AlertCircle aria-hidden />
          <AlertTitle>{FAILURE_TITLES[state.code]}</AlertTitle>
          <AlertDescription>
            <p className="whitespace-pre-wrap break-all select-text">{state.message}</p>
            {state.processAlive && (
              <p>Процесс ещё не завершён: новый запуск невозможен. Нажмите «Остановить» ещё раз.</p>
            )}
            {state.code === "PREFLIGHT_WARNINGS" && !state.processAlive && (
              <Button
                size="sm"
                variant="outline"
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
          </AlertDescription>
        </Alert>
      )}

      {state.state === "ready" && (
        <dl className="text-sm">
          <Row label="API-ключ">{state.checks.authEnforced ? "обязателен (проверено)" : "не требуется"}</Row>
          <Row label="CORS">
            {state.checks.corsRestricted ? "чужие сайты не допущены (проверено)" : "чужой Origin допущен"}
          </Row>
          <Row label="Модель">
            {state.checks.modelPathMatches === null
              ? "сервер не сообщает путь"
              : state.checks.modelPathMatches
                ? "совпадает с профилем"
                : "не совпадает"}
          </Row>
          <Row label="Контекст сервера">{state.checks.ctxSize ?? "не сообщается"}</Row>
          {snapshot.build && <Row label="Сборка">{snapshot.build.version}</Row>}
        </dl>
      )}
      {state.state === "ready" && !state.checks.corsRestricted && (
        <Alert>
          <AlertTriangle aria-hidden />
          <AlertTitle>CORS не ограничен</AlertTitle>
          <AlertDescription>
            Сервер отвечает сайтам с чужим Origin. Запросы без ключа отклоняются.
          </AlertDescription>
        </Alert>
      )}

      {state.state === "external" && (
        <Alert>
          <AlertTriangle aria-hidden />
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

      {preflight &&
        (preflight.blockers.length > 0 || preflight.warnings.length > 0) &&
        state.state === "failed" && (
          <ul className="list-disc pl-5 text-sm">
            {[...preflight.blockers, ...preflight.warnings].map((issue) => (
              <li key={`${issue.code}-${issue.message}`}>{issue.message}</li>
            ))}
          </ul>
        )}
      {preflight && <MemoryRows report={preflight} />}
    </section>
  );
}

function OptionsSection({ settings, rt }: { settings: RuntimeSettings; rt: UseRuntime }) {
  return (
    <section aria-labelledby="options-title" className="grid gap-3">
      <h3 id="options-title" className="text-sm font-medium">
        Запуск и журналы
      </h3>
      <div className="flex items-center gap-3">
        <Switch id="autostart" checked={settings.autostart} onCheckedChange={rt.setAutostart} />
        <Label htmlFor="autostart">Запускать модель при старте приложения</Label>
      </div>
      <dl className="text-sm">
        <Row label="Папка журналов">
          {settings.logsDir ?? "не определена"}
          {settings.logsDirIsDefault && " (по умолчанию)"}
        </Row>
      </dl>
      <div className="flex flex-wrap gap-2">
        <Button variant="outline" size="sm" onClick={rt.selectLogsDir}>
          Изменить папку журналов…
        </Button>
        {!settings.logsDirIsDefault && (
          <Button variant="ghost" size="sm" onClick={rt.resetLogsDir}>
            По умолчанию
          </Button>
        )}
      </div>
      <p className="text-xs text-muted-foreground">
        Журнал сервера занимает не больше 15 МБ (3 файла по 5 МБ). Новая папка применяется при следующем
        запуске.
      </p>
    </section>
  );
}

export function RuntimeScreen() {
  const rt = useRuntime();
  const { view } = rt;

  return (
    <Card>
      <CardHeader>
        <CardTitle>Модель</CardTitle>
        <CardDescription>Локальный сервер Bonsai (llama-server) на 127.0.0.1.</CardDescription>
      </CardHeader>
      <CardContent className="grid gap-6">
        {view.status === "loading" && <p className="text-sm text-muted-foreground">Загрузка…</p>}
        {view.status === "error" && (
          <Alert variant="destructive">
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
        {view.status === "ready" && (
          <>
            {view.actionError && (
              <Alert variant="destructive">
                <AlertCircle aria-hidden />
                <AlertTitle>Действие не выполнено</AlertTitle>
                <AlertDescription>{view.actionError.message}</AlertDescription>
              </Alert>
            )}
            <StatusSection snapshot={view.runtime} rt={rt} />
            <InstallSection
              settings={view.settings}
              locked={view.pending || isActive(view.runtime)}
              rt={rt}
            />
            <ProfileSection settings={view.settings} running={isActive(view.runtime)} rt={rt} />
            <LogPanel revision={view.runtime.seq} logsDir={view.settings.logsDir} />
            <OptionsSection settings={view.settings} rt={rt} />
          </>
        )}
      </CardContent>
    </Card>
  );
}
