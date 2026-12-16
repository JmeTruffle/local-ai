import { AlertCircle, FolderOpen } from "lucide-react";
import { useState } from "react";

import { openFolder } from "@/shared/ipc/commands";
import type { IpcError } from "@/shared/ipc/dto";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { Mono, Section, SettingRow } from "@/shared/ui/layout";
import { Switch } from "@/shared/ui/switch";

import { formatGib, isActive, modelName } from "@/features/runtime/format";
import type { UseRuntime } from "@/features/runtime/useRuntime";

export function ModelSettingsSection({ rt }: { rt: UseRuntime }) {
  const [openError, setOpenError] = useState<IpcError | null>(null);
  const { view } = rt;
  if (view.status === "loading") return <p className="text-caption text-muted-foreground">Загрузка…</p>;
  if (view.status === "error") {
    return (
      <Alert variant="destructive">
        <AlertCircle aria-hidden />
        <AlertTitle>Управление моделью недоступно</AlertTitle>
        <AlertDescription>{view.error.message}</AlertDescription>
      </Alert>
    );
  }
  const { settings } = view;
  const install = settings.install;
  const locked = view.pending || isActive(view.runtime);
  const openLogs = () => {
    setOpenError(null);
    void openFolder("logs").then((result) => {
      if (!result.ok) setOpenError(result.error);
    });
  };
  return (
    <div className="grid gap-6">
      {view.actionError && (
        <Alert variant="destructive">
          <AlertCircle aria-hidden />
          <AlertTitle>Действие не выполнено</AlertTitle>
          <AlertDescription>{view.actionError.message}</AlertDescription>
        </Alert>
      )}
      <Section title="Установка Bonsai">
        <div>
          <SettingRow
            label="Папка установки"
            description={
              <>
                {install ? <Mono>{install.root}</Mono> : "Не выбрана."}
                <span className="block">
                  Приложение только читает файлы установки и запускает её llama-server.
                </span>
              </>
            }
          >
            <Button
              variant="outline"
              disabled={locked}
              title={locked ? "Сначала остановите модель" : undefined}
              onClick={rt.selectInstall}
            >
              {install === null ? "Выбрать папку…" : "Изменить папку…"}
            </Button>
          </SettingRow>
          {install?.summary && (
            <SettingRow
              label="Найдено"
              description={
                <span className="tabular-nums">
                  {modelName(install.summary.modelFile)} · {formatGib(install.summary.modelBytes)}
                  {install.summary.release && ` · ${install.summary.release}`}
                </span>
              }
            />
          )}
          {install?.error && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden />
              <AlertTitle>Установка не прошла проверку</AlertTitle>
              <AlertDescription>{install.error}</AlertDescription>
            </Alert>
          )}
        </div>
      </Section>
      <Section title="Запуск">
        <div>
          <SettingRow label="Запускать модель при старте приложения" htmlFor="autostart">
            <Switch id="autostart" checked={settings.autostart} onCheckedChange={rt.setAutostart} />
          </SettingRow>
        </div>
      </Section>
      <Section title="Журналы">
        <div>
          <SettingRow
            label="Папка журналов"
            description={
              <>
                <Mono>
                  {settings.logsDir ?? "не определена"}
                  {settings.logsDirIsDefault && " (по умолчанию)"}
                </Mono>
                <span className="block">
                  Журнал сервера — не больше 15 МБ (3 файла по 5 МБ). Новая папка применяется при следующем
                  запуске.
                </span>
              </>
            }
          >
            <Button variant="ghost" onClick={openLogs}>
              <FolderOpen strokeWidth={1.75} aria-hidden />
              Открыть
            </Button>
            <Button variant="outline" onClick={rt.selectLogsDir}>
              Изменить…
            </Button>
            {!settings.logsDirIsDefault && (
              <Button variant="ghost" onClick={rt.resetLogsDir}>
                По умолчанию
              </Button>
            )}
          </SettingRow>
          {openError && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden />
              <AlertDescription>{openError.message}</AlertDescription>
            </Alert>
          )}
        </div>
      </Section>
    </div>
  );
}
