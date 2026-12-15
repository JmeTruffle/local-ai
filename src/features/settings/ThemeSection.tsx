import { AlertCircle } from "lucide-react";

import { type Theme, isTheme } from "@/shared/ipc/dto";
import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/shared/ui/card";
import { Label } from "@/shared/ui/label";
import { RadioGroup, RadioGroupItem } from "@/shared/ui/radio-group";

import type { SettingsState } from "./useSettings";

const THEME_LABELS: Record<Theme, string> = {
  system: "Как в системе",
  light: "Светлая",
  dark: "Тёмная",
};

const THEME_ORDER: readonly Theme[] = ["system", "light", "dark"];

type Props = {
  state: Extract<SettingsState, { status: "ready" }>;
  onThemeChange: (theme: Theme) => void;
};

export function ThemeSection({ state, onThemeChange }: Props) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Оформление</CardTitle>
        <CardDescription>Тема интерфейса и заголовка окна. Сохраняется сразу.</CardDescription>
      </CardHeader>
      <CardContent className="grid gap-4">
        <RadioGroup
          aria-label="Тема"
          value={state.settings.theme}
          disabled={state.saving}
          onValueChange={(value) => {
            if (isTheme(value)) onThemeChange(value);
          }}
        >
          {THEME_ORDER.map((theme) => (
            <div key={theme} className="flex items-center gap-3">
              <RadioGroupItem id={`theme-${theme}`} value={theme} />
              <Label htmlFor={`theme-${theme}`}>{THEME_LABELS[theme]}</Label>
            </div>
          ))}
        </RadioGroup>
        {state.saveError && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden />
            <AlertTitle>Не удалось сохранить тему</AlertTitle>
            <AlertDescription>{state.saveError.message}</AlertDescription>
          </Alert>
        )}
      </CardContent>
    </Card>
  );
}
