import { AlertCircle } from "lucide-react";
import { type SyntheticEvent, useId, useRef } from "react";

import type { PostponeReason, UpdateStatus } from "@/shared/ipc/updater";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { Label } from "@/shared/ui/label";
import { Mono, Section, SettingRow } from "@/shared/ui/layout";
import { Switch } from "@/shared/ui/switch";

import type { UseUpdater } from "./useUpdater";

const POSTPONED: Record<PostponeReason, string> = {
  ACTIVE_TASKS: "Установка отложена: модель запускается или выполняется другая задача. Повторите позже.",
  RUNTIME_STOP_UNCONFIRMED:
    "Установка отложена: сервер модели не подтвердил остановку. Приложение работает как прежде.",
};

const MIB = 1024 * 1024;
const mib = (bytes: number) => (bytes / MIB).toFixed(1);

function formatTime(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleString("ru-RU");
}

function StateLine({ update }: { update: UpdateStatus }) {
  const { state } = update;
  switch (state.state) {
    case "idle":
      return <p role="status">Проверка ещё не выполнялась.</p>;
    case "checking":
      return <p role="status">Проверка обновлений…</p>;
    case "upToDate":
      return <p role="status">Установлена последняя версия (проверено {formatTime(state.checkedAt)}).</p>;
    case "available":
      return <p role="status">Доступна версия {update.update?.version}.</p>;
    case "downloading":
      return (
        <p role="status" className="tabular-nums">
          Загрузка: {mib(state.received)}
          {state.total !== null && ` из ${mib(state.total)}`} МиБ
        </p>
      );
    case "ready":
      return <p role="status">Версия {update.update?.version} загружена, подпись проверена.</p>;
    case "installing":
      return <p role="status">Подготовка к установке: остановка модели и закрытие базы данных…</p>;
    case "postponed":
      return <p role="status">{POSTPONED[state.reason]}</p>;
    case "failed":
      return <p role="status">Обновление не выполнено.</p>;
  }
}

function Actions({ updater, update }: { updater: UseUpdater; update: UpdateStatus }) {
  const busy =
    updater.view.status === "ready" && updater.view.pending
      ? true
      : ["checking", "installing"].includes(update.state.state);
  if (update.restartRequired) {
    return <Button onClick={updater.restart}>Перезапустить приложение</Button>;
  }
  if (update.state.state === "downloading") {
    return (
      <Button variant="outline" onClick={updater.cancelDownload}>
        Отменить загрузку
      </Button>
    );
  }
  return (
    <div className="flex flex-wrap gap-2">
      <Button variant="outline" disabled={busy || !update.tokenSaved} onClick={updater.check}>
        Проверить сейчас
      </Button>
      {update.update !== null && !update.downloaded && (
        <Button disabled={busy} onClick={updater.download}>
          Скачать {update.update.version}
        </Button>
      )}
      {update.downloaded && (
        <Button disabled={busy} onClick={updater.install}>
          Установить и перезапустить
        </Button>
      )}
    </div>
  );
}

function TokenForm({ updater, update }: { updater: UseUpdater; update: UpdateStatus }) {
  // The value lives only in the DOM field until it is sent, then the field is cleared.
  const input = useRef<HTMLInputElement>(null);
  const id = useId();
  const submit = (event: SyntheticEvent) => {
    event.preventDefault();
    const field = input.current;
    if (field === null || field.value.trim() === "") return;
    const value = field.value;
    field.value = "";
    void updater.saveToken(value);
  };
  return (
    <div className="grid gap-2 py-3">
      <p className="text-caption text-muted-foreground">
        {update.tokenSaved
          ? "Токен GitHub сохранён в диспетчере учётных данных Windows."
          : "Для проверки приватных релизов нужен fine-grained токен GitHub с правом Contents: Read только на этот репозиторий."}
        {update.tokenExpiresAt !== null && ` Действует до ${update.tokenExpiresAt} (по данным GitHub).`}
      </p>
      <form className="flex flex-wrap items-end gap-2" onSubmit={submit}>
        <div className="grid min-w-56 flex-1 gap-1">
          <Label htmlFor={id}>{update.tokenSaved ? "Заменить токен" : "Токен"}</Label>
          <input
            id={id}
            ref={input}
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder="github_pat_…"
            className="h-8 rounded-md border border-input bg-background px-2 font-mono text-meta"
          />
        </div>
        <Button type="submit" variant="outline">
          Сохранить
        </Button>
        {update.tokenSaved && (
          <Button type="button" variant="ghost" onClick={updater.clearToken}>
            Удалить токен
          </Button>
        )}
      </form>
    </div>
  );
}

export function UpdatesSection({ updater }: { updater: UseUpdater }) {
  const { view } = updater;
  if (view.status === "loading") return <p className="text-caption text-muted-foreground">Загрузка…</p>;
  if (view.status === "error") {
    return (
      <Alert variant="destructive">
        <AlertCircle aria-hidden />
        <AlertTitle>Обновления недоступны</AlertTitle>
        <AlertDescription>{view.error.message}</AlertDescription>
      </Alert>
    );
  }
  const { update } = view;
  return (
    <div className="grid gap-6">
      <Section title="Версия">
        <div className="grid gap-3">
          <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-2">
            <div className="grid min-w-0 gap-0.5">
              <span className="font-medium">
                Установлена <Mono className="text-body">{update.currentVersion}</Mono>
              </span>
              <div className="text-caption text-muted-foreground tabular-nums">
                <StateLine update={update} />
              </div>
            </div>
            <Actions updater={updater} update={update} />
          </div>
          {update.state.state === "failed" && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden />
              <AlertTitle>Обновление не выполнено</AlertTitle>
              <AlertDescription>{update.state.message}</AlertDescription>
            </Alert>
          )}
          {update.update?.notes && (
            <div className="grid gap-1 rounded-lg border px-3 py-2">
              <p className="text-caption font-semibold">Что нового в {update.update.version}</p>
              <p className="whitespace-pre-wrap text-caption text-muted-foreground select-text">
                {update.update.notes}
              </p>
            </div>
          )}
          {update.downloaded && !update.restartRequired && (
            <p className="text-caption text-muted-foreground">
              При установке запущенная модель будет остановлена, внешний сервер — только отключён.
            </p>
          )}
          {view.actionError && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden />
              <AlertDescription>{view.actionError.message}</AlertDescription>
            </Alert>
          )}
        </div>
      </Section>
      <Section title="Параметры">
        <div>
          <SettingRow
            label="Проверять автоматически"
            htmlFor="update-auto-check"
            description="Раз в сутки, только подписанные релизы этого приложения."
          >
            <Switch
              id="update-auto-check"
              checked={update.autoCheck}
              disabled={view.pending}
              onCheckedChange={updater.setAutoCheck}
            />
          </SettingRow>
          <SettingRow
            label="Устанавливать автоматически"
            htmlFor="update-auto-install"
            description="Только когда модель не запущена."
          >
            <Switch
              id="update-auto-install"
              checked={update.autoInstall}
              disabled={view.pending}
              onCheckedChange={updater.setAutoInstall}
            />
          </SettingRow>
        </div>
      </Section>
      <Section title="Доступ к релизам">
        <TokenForm updater={updater} update={update} />
      </Section>
    </div>
  );
}
