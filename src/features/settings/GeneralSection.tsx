import { AlertCircle, FolderOpen, RefreshCw } from "lucide-react";
import { useState } from "react";

import { openFolder } from "@/shared/ipc/commands";
import type { IpcError } from "@/shared/ipc/dto";
import { formatBytes, formatDateTime } from "@/shared/lib/format";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { Mono, Section, SettingRow } from "@/shared/ui/layout";

import { useStorageUsage } from "./useStorageUsage";
import type { UseSettings } from "./useSettings";

function StorageRows() {
  const usage = useStorageUsage();
  const [openError, setOpenError] = useState<IpcError | null>(null);
  const open = () => {
    setOpenError(null);
    void openFolder("data").then((result) => {
      if (!result.ok) setOpenError(result.error);
    });
  };
  const size = usage.usage;
  return (
    <>
      <SettingRow
        label="Папка данных"
        description={
          size ? (
            <Mono>{size.dataDir}</Mono>
          ) : (
            "База данных, настройки, журналы и профиль WebView2 хранятся здесь."
          )
        }
      >
        <Button variant="outline" onClick={open}>
          <FolderOpen strokeWidth={1.75} aria-hidden />
          Открыть папку
        </Button>
      </SettingRow>
      <SettingRow
        label="Занято"
        description={
          size ? (
            <span className="tabular-nums">
              {size.incomplete ? "не меньше " : ""}
              {formatBytes(size.bytes)} · {size.files.toLocaleString("ru-RU")} файлов · подсчитано{" "}
              {formatDateTime(size.computedAtMs)}
            </span>
          ) : usage.measuring ? (
            "Подсчёт…"
          ) : (
            "Нет данных"
          )
        }
      >
        <Button variant="ghost" disabled={usage.measuring} onClick={usage.refresh}>
          <RefreshCw strokeWidth={1.75} aria-hidden />
          Пересчитать
        </Button>
      </SettingRow>
      {size?.migratedFrom && (
        <SettingRow
          label="Перенесено из"
          description={
            <>
              <Mono>{size.migratedFrom}</Mono>
              <span className="block">
                Старая папка не удалялась; удалите её вручную, когда убедитесь в переносе.
              </span>
            </>
          }
        />
      )}
      {(usage.error ?? openError) && (
        <Alert variant="destructive" className="mt-2">
          <AlertCircle aria-hidden />
          <AlertDescription>{(openError ?? usage.error)?.message}</AlertDescription>
        </Alert>
      )}
    </>
  );
}

/** Settings that could not be loaded or saved; the sidebar choice is the only one saved from the UI. */
function SettingsProblems({ settings }: { settings: UseSettings }) {
  const { state, reload } = settings;
  if (state.status === "error") {
    return (
      <Alert variant="destructive">
        <AlertCircle aria-hidden />
        <AlertTitle>Настройки недоступны</AlertTitle>
        <AlertDescription>
          <p>{state.error.message}</p>
          {state.error.code === "STORAGE_UNAVAILABLE" ? (
            // The database is opened once at startup, so retrying here cannot help.
            <p>
              Файл базы данных не изменён. Причина и путь указаны в разделе «О приложении»; после исправления
              перезапустите приложение.
            </p>
          ) : (
            <Button variant="outline" size="sm" onClick={reload}>
              Повторить
            </Button>
          )}
        </AlertDescription>
      </Alert>
    );
  }
  if (state.status === "ready" && state.saveError) {
    return (
      <Alert variant="destructive">
        <AlertCircle aria-hidden />
        <AlertTitle>Настройка не сохранена</AlertTitle>
        <AlertDescription>{state.saveError.message}</AlertDescription>
      </Alert>
    );
  }
  return null;
}

export function GeneralSection({ settings }: { settings: UseSettings }) {
  return (
    <div className="grid gap-6">
      <SettingsProblems settings={settings} />
      <Section title="Хранение данных">
        <div>
          <StorageRows />
        </div>
      </Section>
    </div>
  );
}
