import { AlertCircle } from "lucide-react";

import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Button } from "@/shared/ui/button";

import { UpdatesSection } from "@/features/updates/UpdatesSection";
import { useUpdater } from "@/features/updates/useUpdater";

import { AboutSection } from "./AboutSection";
import { ThemeSection } from "./ThemeSection";
import { useAppInfo } from "./useAppInfo";
import { useAppliedTheme } from "./useAppliedTheme";
import { useSettings } from "./useSettings";

export function SettingsScreen() {
  const { state, reload, setTheme } = useSettings();
  const appInfo = useAppInfo();
  const updater = useUpdater();
  useAppliedTheme(state.status === "ready" ? state.settings.theme : null);

  return (
    <div className="mx-auto grid w-full max-w-2xl gap-6 px-6 py-8">
      <h1 className="text-xl font-semibold tracking-tight">Настройки</h1>
      {state.status === "loading" && <p className="text-sm text-muted-foreground">Загрузка настроек…</p>}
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
      {state.status === "ready" && <ThemeSection state={state} onThemeChange={setTheme} />}
      <UpdatesSection updater={updater} />
      <AboutSection state={appInfo} />
    </div>
  );
}
