import { RuntimeScreen } from "@/features/runtime/RuntimeScreen";
import { SettingsScreen } from "@/features/settings/SettingsScreen";

export function App() {
  return (
    <div className="flex h-full flex-col">
      <header className="flex h-11 shrink-0 items-center border-b px-4">
        <span className="text-sm font-semibold">Local AI</span>
      </header>
      <main className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto w-full max-w-2xl px-6 pt-8">
          <RuntimeScreen />
        </div>
        <SettingsScreen />
      </main>
    </div>
  );
}
