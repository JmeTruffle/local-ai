import { AlertCircle, FolderOpen, RefreshCw } from "lucide-react";
import { useState } from "react";

import { openFolder } from "@/shared/ipc/commands";
import { type IpcError, type Theme } from "@/shared/ipc/dto";
import { formatBytes, formatDateTime } from "@/shared/lib/format";
import { cn } from "@/shared/lib/cn";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";
import { Mono, Section, SettingRow } from "@/shared/ui/layout";

import { useStorageUsage } from "./useStorageUsage";
import type { UseSettings } from "./useSettings";

const THEMES: readonly (readonly [Theme, string])[] = [
  ["system", "Как в системе"],
  ["light", "Светлая"],
  ["dark", "Тёмная"],
];

/** Three-way segmented control; arrow keys are not needed for three buttons in a row. */
function ThemeChoice({
  value,
  disabled,
  onChange,
}: {
  value: Theme;
  disabled: boolean;
  onChange: (theme: Theme) => void;
}) {
  return (
    <div role="radiogroup" aria-label="Тема" className="inline-flex rounded-md border p-0.5">
      {THEMES.map(([theme, label]) => (
        <button
          key={theme}
          type="button"
          role="radio"
          aria-checked={value === theme}
          disabled={disabled}
          onClick={() => {
            onChange(theme);
          }}
          className={cn(
            "h-7 rounded-[5px] px-3 text-foreground/80 outline-none hover:text-foreground disabled:opacity-50",
            value === theme && "bg-muted font-medium text-foreground",
          )}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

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

export function GeneralSection({ settings }: { settings: UseSettings }) {
  const { state, reload, setTheme } = settings;
  return (
    <div className="grid gap-6">
      <Section title="Оформление">
        {state.status === "loading" && (
          <p className="text-caption text-muted-foreground">Загрузка настроек…</p>
        )}
        {state.status === "error" && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden />
            <AlertTitle>Настройки недоступны</AlertTitle>
            <AlertDescription>
              <p>{state.error.message}</p>
              {state.error.code === "STORAGE_UNAVAILABLE" ? (
                // The database is opened once at startup, so retrying here cannot help.
                <p>
                  Файл базы данных не изменён. Причина и путь указаны в разделе «О приложении»; после
                  исправления перезапустите приложение.
                </p>
              ) : (
                <Button variant="outline" size="sm" onClick={reload}>
                  Повторить
                </Button>
              )}
            </AlertDescription>
          </Alert>
        )}
        {state.status === "ready" && (
          <div>
            <SettingRow label="Тема" description="Интерфейс и заголовок окна. Сохраняется сразу.">
              <ThemeChoice value={state.settings.theme} disabled={state.saving} onChange={setTheme} />
            </SettingRow>
            {state.saveError && (
              <Alert variant="destructive">
                <AlertCircle aria-hidden />
                <AlertTitle>Настройка не сохранена</AlertTitle>
                <AlertDescription>{state.saveError.message}</AlertDescription>
              </Alert>
            )}
          </div>
        )}
      </Section>
      <Section title="Хранение данных">
        <div>
          <StorageRows />
        </div>
      </Section>
    </div>
  );
}
