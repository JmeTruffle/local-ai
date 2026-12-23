import { AlertCircle, FolderOpen } from "lucide-react";
import { useState } from "react";

import { openFolder } from "@/shared/ipc/commands";
import type { IpcError } from "@/shared/ipc/dto";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { Mono, Section, SettingRow } from "@/shared/ui/layout";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/shared/ui/select";
import { Switch } from "@/shared/ui/switch";

import { REASONING_MODE_INFO } from "@/features/chat/reasoningModes";
import { REASONING_MODES } from "@/shared/ipc/dto";

import { formatGib, isActive, modelName } from "@/features/runtime/format";
import type { UseRuntime } from "@/features/runtime/useRuntime";

import type { UseSettings } from "./useSettings";

function DefaultModeRow({ settings }: { settings: UseSettings }) {
  if (settings.state.status !== "ready") return null;
  const { defaultReasoningMode } = settings.state.settings;
  return (
    <SettingRow
      label="Режим рассуждений по умолчанию"
      description="Для новых чатов. В чате режим меняется кнопкой в поле ввода и запоминается для этого чата."
    >
      <Select
        value={defaultReasoningMode}
        onValueChange={(value) => {
          const mode = REASONING_MODES.find((m) => m === value);
          if (mode) settings.setDefaultReasoningMode(mode);
        }}
      >
        <SelectTrigger aria-label="Режим рассуждений по умолчанию" className="min-w-36">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {REASONING_MODES.map((mode) => (
            <SelectItem key={mode} value={mode}>
              {REASONING_MODE_INFO[mode].label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </SettingRow>
  );
}

export function ModelSettingsSection({
  rt,
  settings: appSettings,
}: {
  rt: UseRuntime;
  settings: UseSettings;
}) {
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
      <Section title="Чат">
        <div>
          <DefaultModeRow settings={appSettings} />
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
