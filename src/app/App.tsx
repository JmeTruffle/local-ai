import { useState } from "react";

import { TooltipProvider } from "@/shared/ui/tooltip";

import { ModelsPage } from "@/features/models/ModelsPage";
import { useElapsed } from "@/features/runtime/useElapsed";
import { useRuntime } from "@/features/runtime/useRuntime";
import { SettingsPage } from "@/features/settings/SettingsPage";
import { useAppliedTheme } from "@/features/settings/useAppliedTheme";
import { useSettings } from "@/features/settings/useSettings";
import { useUpdater } from "@/features/updates/useUpdater";

import { type Page, Sidebar } from "./Sidebar";
import { useSidebar } from "./useSidebar";

export function App() {
  const [page, setPage] = useState<Page>("models");
  const settings = useSettings();
  const rt = useRuntime();
  const updater = useUpdater();
  const ready = settings.state.status === "ready" ? settings.state.settings : null;
  useAppliedTheme(ready?.theme ?? null);
  const sidebar = useSidebar(ready?.sidebarCollapsed ?? null, settings.setSidebarCollapsed);

  const runtime = rt.view.status === "ready" ? rt.view.runtime : null;
  const elapsed = useElapsed(runtime?.state.state === "starting", runtime?.generation ?? 0);
  const updateAvailable = updater.view.status === "ready" && updater.view.update.update !== null;

  return (
    <TooltipProvider delayDuration={400}>
      <div className="flex h-full min-w-0">
        <Sidebar
          page={page}
          onNavigate={setPage}
          collapsed={sidebar.collapsed}
          onToggle={sidebar.toggle}
          rt={rt}
          elapsed={elapsed}
          updateAvailable={updateAvailable}
        />
        <main className="min-w-0 flex-1 overflow-y-auto">
          <div className="p-4 wide:p-6">
            {page === "models" ? (
              <ModelsPage rt={rt} elapsed={elapsed} />
            ) : (
              <SettingsPage settings={settings} rt={rt} updater={updater} updateAvailable={updateAvailable} />
            )}
          </div>
        </main>
      </div>
    </TooltipProvider>
  );
}
