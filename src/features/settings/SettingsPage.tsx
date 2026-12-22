import { useState } from "react";

import { cn } from "@/shared/lib/cn";
import { PageHeader } from "@/shared/ui/layout";

import type { UseRuntime } from "@/features/runtime/useRuntime";
import { UpdatesSection } from "@/features/updates/UpdatesSection";
import type { UseUpdater } from "@/features/updates/useUpdater";

import { AboutSection } from "./AboutSection";
import { GeneralSection } from "./GeneralSection";
import { ModelSettingsSection } from "./ModelSettingsSection";
import { useAppInfo } from "./useAppInfo";
import type { UseSettings } from "./useSettings";

const SUBSECTIONS = [
  ["general", "Общие"],
  ["model", "Модель"],
  ["updates", "Обновления"],
  ["about", "О приложении"],
] as const;

type Subsection = (typeof SUBSECTIONS)[number][0];

function About() {
  return <AboutSection state={useAppInfo()} />;
}

export function SettingsPage({
  settings,
  rt,
  updater,
  updateAvailable,
}: {
  settings: UseSettings;
  rt: UseRuntime;
  updater: UseUpdater;
  updateAvailable: boolean;
}) {
  const [current, setCurrent] = useState<Subsection>("general");
  const title = SUBSECTIONS.find(([id]) => id === current)?.[1] ?? "";
  return (
    <div className="grid gap-6">
      <PageHeader title="Настройки" />
      <div className="flex flex-col gap-6 wide:flex-row">
        <nav
          aria-label="Подразделы настроек"
          className="flex shrink-0 flex-wrap gap-0.5 wide:w-40 wide:flex-col"
        >
          {SUBSECTIONS.map(([id, label]) => (
            <button
              key={id}
              type="button"
              aria-current={current === id ? "page" : undefined}
              onClick={() => {
                setCurrent(id);
              }}
              className={cn(
                "flex h-8 items-center gap-2 rounded-md px-2.5 text-left text-foreground/85 outline-none hover:bg-muted hover:text-foreground",
                current === id && "bg-muted font-semibold text-foreground",
              )}
            >
              {label}
              {id === "updates" && updateAvailable && (
                <>
                  <span className="size-1.5 rounded-full bg-info" aria-hidden />
                  <span className="sr-only">, доступно обновление</span>
                </>
              )}
            </button>
          ))}
        </nav>
        <section aria-label={title} className="min-w-0 max-w-form flex-1">
          {current === "general" && <GeneralSection settings={settings} />}
          {current === "model" && <ModelSettingsSection rt={rt} settings={settings} />}
          {current === "updates" && <UpdatesSection updater={updater} />}
          {current === "about" && <About />}
        </section>
      </div>
    </div>
  );
}
