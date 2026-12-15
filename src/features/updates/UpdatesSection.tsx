import { AlertCircle } from "lucide-react";
import { type SyntheticEvent, useId, useRef } from "react";

import type { PostponeReason, UpdateStatus } from "@/shared/ipc/updater";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/shared/ui/card";
import { Label } from "@/shared/ui/label";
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
      return null;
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
      return (
        <Alert variant="destructive">
          <AlertCircle aria-hidden />
          <AlertTitle>Обновление не выполнено</AlertTitle>
          <AlertDescription>{state.message}</AlertDescription>
        </Alert>
      );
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
    <div className="grid gap-2">
      <p className="text-sm">
        {update.tokenSaved
          ? "Токен GitHub сохранён в диспетчере учётных данных Windows."
          : "Для проверки приватных релизов нужен fine-grained токен GitHub с правом Contents: Read только на этот репозиторий."}
        {update.tokenExpiresAt !== null && ` Действует до ${update.tokenExpiresAt} (по данным GitHub).`}
      </p>
      <form className="flex flex-wrap items-end gap-2" onSubmit={submit}>
        <div className="grid min-w-64 flex-1 gap-1">
          <Label htmlFor={id}>{update.tokenSaved ? "Заменить токен" : "Токен"}</Label>
          <input
            id={id}
            ref={input}
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder="github_pat_…"
            className="h-8 rounded-md border border-input bg-background px-2 font-mono text-xs"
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
  return (
    <Card>
      <CardHeader>
        <CardTitle>Обновления</CardTitle>
        <CardDescription>
          {view.status === "ready" ? `Текущая версия ${view.update.currentVersion}. ` : ""}
          Только подписанные релизы этого приложения.
        </CardDescription>
      </CardHeader>
      <CardContent className="grid gap-4 text-sm">
        {view.status === "loading" && <p className="text-muted-foreground">Загрузка…</p>}
        {view.status === "error" && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden />
            <AlertTitle>Обновления недоступны</AlertTitle>
            <AlertDescription>{view.error.message}</AlertDescription>
          </Alert>
        )}
        {view.status === "ready" && (
          <>
            <StateLine update={view.update} />
            {view.update.update?.notes && (
              <div>
                <p className="font-medium">Что нового в {view.update.update.version}</p>
                <p className="whitespace-pre-wrap text-muted-foreground select-text">
                  {view.update.update.notes}
                </p>
              </div>
            )}
            {view.update.downloaded && !view.update.restartRequired && (
              <p className="text-muted-foreground">
                При установке запущенная модель будет остановлена, внешний сервер — только отключён.
              </p>
            )}
            <Actions updater={updater} update={view.update} />
            {view.actionError && (
              <Alert variant="destructive">
                <AlertCircle aria-hidden />
                <AlertDescription>{view.actionError.message}</AlertDescription>
              </Alert>
            )}
            <div className="flex items-center justify-between gap-4">
              <Label htmlFor="update-auto-check">Проверять обновления автоматически (раз в сутки)</Label>
              <Switch
                id="update-auto-check"
                checked={view.update.autoCheck}
                disabled={view.pending}
                onCheckedChange={updater.setAutoCheck}
              />
            </div>
            <div className="flex items-center justify-between gap-4">
              <Label htmlFor="update-auto-install">
                Устанавливать автоматически, когда модель не запущена
              </Label>
              <Switch
                id="update-auto-install"
                checked={view.update.autoInstall}
                disabled={view.pending}
                onCheckedChange={updater.setAutoInstall}
              />
            </div>
            <TokenForm updater={updater} update={view.update} />
          </>
        )}
      </CardContent>
    </Card>
  );
}
