import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import contract from "@/shared/ipc/contract.fixture.json";
import type { RuntimeSnapshot } from "@/shared/ipc/runtime";
import type { UpdateStatus } from "@/shared/ipc/updater";
import { installMatchMedia } from "@/test/matchMedia";

import { App } from "./App";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  // Stands in for the per-request event channel: tests call `onmessage`.
  Channel: class {
    onmessage: (message: unknown) => void = () => undefined;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const listenMock = vi.mocked(listen);

type Handler = (args: unknown) => Promise<unknown>;
type EventHandler = (event: { payload: unknown }) => void;
let eventHandlers: Record<string, EventHandler[]> = {};

function emit(event: string, payload: unknown) {
  for (const handler of eventHandlers[event] ?? []) handler({ payload });
}

/** Tauri rejects with the serialized IpcError object, not an Error instance. */
function rejectWith(code: string, message: string): Promise<never> {
  // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
  return Promise.reject({ code, message });
}

function runtime(state: RuntimeSnapshot["state"], seq = 10): RuntimeSnapshot {
  return { seq, generation: 3, state, preflight: null, build: null };
}

const idleUpdate: UpdateStatus = {
  ...(contract.updateStatus as UpdateStatus),
  state: { state: "idle" },
  update: null,
};

const STARTING: RuntimeSnapshot["state"] = {
  state: "starting",
  phase: "loading",
  profileId: "bonsai-8k",
  port: 8080,
  pid: null,
};

function overview(state: RuntimeSnapshot["state"]) {
  return { settings: contract.runtimeOverview.settings, runtime: runtime(state, 1) };
}

/** Commands the shell calls on start, with a stopped model and no update. */
function route(overrides: Partial<Record<string, Handler>> = {}) {
  const handlers: Record<string, Handler> = {
    get_settings: () =>
      Promise.resolve({ sidebarCollapsed: false, lastConversationId: null, defaultReasoningMode: "normal" }),
    runtime_overview: () => Promise.resolve(overview({ state: "stopped" })),
    updater_status: () => Promise.resolve(idleUpdate),
    get_app_info: () => Promise.resolve(contract.appInfoReady),
    storage_usage: () => Promise.resolve(contract.storageUsage),
    set_sidebar_collapsed: (args) =>
      Promise.resolve({
        sidebarCollapsed: (args as { collapsed: boolean }).collapsed,
        lastConversationId: null,
        defaultReasoningMode: "normal",
      }),
    open_folder: () => Promise.resolve(null),
    runtime_log_tail: () => Promise.resolve(["llama-server: listening on 127.0.0.1:8080"]),
    chat_list: () => Promise.resolve({ items: [], nextCursor: null }),
    chat_active: () => Promise.resolve(null),
    chat_context: () => Promise.resolve({ limit: 8192, prompt: 0, reasoning: { modes: [], budget: true } }),
    set_last_conversation: (args) =>
      Promise.resolve({
        sidebarCollapsed: false,
        lastConversationId: (args as { conversationId: number | null }).conversationId,
        defaultReasoningMode: "normal",
      }),
    ...overrides,
  };
  invokeMock.mockImplementation((command: string, args?: unknown) => {
    const handler = handlers[command];
    return handler ? handler(args) : Promise.reject(new Error(`unexpected command ${command}`));
  });
}

function renderApp() {
  return render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

const calls = (command: string) => invokeMock.mock.calls.filter(([name]) => name === command);

describe("App", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockReset();
    eventHandlers = {};
    listenMock.mockImplementation((event, handler) => {
      (eventHandlers[event] ??= []).push(handler as EventHandler);
      return Promise.resolve(() => {
        eventHandlers[event] = (eventHandlers[event] ?? []).filter((h) => h !== handler);
      });
    });
  });

  describe("chat", () => {
    beforeEach(() => {
      installMatchMedia(false);
    });

    const ready = { ...contract.runtimeOverview.runtime, seq: 2 };
    const readyOverview = () =>
      Promise.resolve({ settings: contract.runtimeOverview.settings, runtime: ready });
    type ChannelArgs = { onEvent: { onmessage: (message: unknown) => void } };

    it("opens on an empty new chat and asks to start the model first", async () => {
      route();
      renderApp();
      expect(await screen.findByText("Чем могу помочь?")).toBeTruthy();
      expect(screen.getByText("Модель не запущена. Запустите её на странице «Модели».")).toBeTruthy();
      expect(screen.getByRole("button", { name: "Отправить" })).toHaveProperty("disabled", true);
    });

    it("streams a reply sent from a new chat and stores it as the open chat", async () => {
      let channel: ChannelArgs["onEvent"] | null = null;
      const { type: _started, ...startedResult } = contract.chatStarted;
      route({
        runtime_overview: readyOverview,
        chat_send: (args) => {
          channel = (args as ChannelArgs).onEvent;
          // Events may come before the command's own result.
          channel.onmessage(contract.chatStarted);
          return Promise.resolve(startedResult);
        },
        chat_open: () =>
          Promise.resolve({
            ...contract.chatOpened,
            messages: [contract.chatStarted.userMessage, contract.chatStarted.assistantMessage],
            focusMessageId: null,
          }),
      });
      const user = userEvent.setup();
      renderApp();
      await user.type(await screen.findByRole("textbox", { name: "Сообщение" }), "Как устроен поиск?{Enter}");
      expect(calls("chat_send")[0]?.[1]).toMatchObject({ conversationId: null, text: "Как устроен поиск?" });
      expect(await screen.findByRole("button", { name: "Остановить генерацию" })).toBeTruthy();
      await waitFor(() => {
        expect(calls("set_last_conversation").at(-1)?.[1]).toEqual({ conversationId: 3 });
      });
      act(() => {
        channel?.onmessage(contract.chatDelta);
      });
      expect(await screen.findByText(/Через/)).toBeTruthy();
      act(() => {
        channel?.onmessage(contract.chatFinished);
      });
      expect(await screen.findByRole("button", { name: "Отправить" })).toBeTruthy();
    });

    it("asks before reasoning without a working limit and resends only on consent", async () => {
      const { type: _started, ...startedResult } = contract.chatStarted;
      let attempt = 0;
      let channel: ChannelArgs["onEvent"] | null = null;
      route({
        runtime_overview: readyOverview,
        chat_context: () =>
          Promise.resolve({
            limit: 8192,
            prompt: 10,
            reasoning: { modes: ["fast", "normal", "deep"], budget: false },
          }),
        chat_send: (args) => {
          attempt += 1;
          if (attempt === 1) {
            return rejectWith("REASONING_LIMIT_UNSUPPORTED", "Сервер не поддерживает лимит рассуждения");
          }
          channel = (args as ChannelArgs).onEvent;
          return Promise.resolve(startedResult);
        },
        chat_open: () => Promise.resolve({ ...contract.chatOpened, focusMessageId: null }),
      });
      const user = userEvent.setup();
      renderApp();
      const box = await screen.findByRole("textbox", { name: "Сообщение" });
      await user.type(box, "вопрос{Enter}");
      expect(await screen.findByRole("button", { name: "Отправить без лимита" })).toBeTruthy();
      // Refused before anything was stored: the text is back in the field.
      expect((box as HTMLTextAreaElement).value).toBe("вопрос");
      expect(calls("chat_send")[0]?.[1]).toMatchObject({
        reasoningMode: "normal",
        allowUnlimitedReasoning: false,
      });
      await user.click(screen.getByRole("button", { name: "Отправить без лимита" }));
      await waitFor(() => {
        expect(calls("chat_send")).toHaveLength(2);
      });
      expect(calls("chat_send")[1]?.[1]).toMatchObject({
        text: "вопрос",
        reasoningMode: "normal",
        allowUnlimitedReasoning: true,
      });
      expect(screen.queryByRole("button", { name: "Отправить без лимита" })).toBeNull();
      // The generation store is shared: end this request for the next tests.
      act(() => {
        channel?.onmessage(contract.chatStarted);
        channel?.onmessage(contract.chatFinished);
      });
      expect(await screen.findByRole("button", { name: "Отправить" })).toBeTruthy();
    });

    it("drops a consent once the draft or the mode changes, and never sends the old text", async () => {
      route({
        runtime_overview: readyOverview,
        chat_context: () =>
          Promise.resolve({
            limit: 8192,
            prompt: 10,
            reasoning: { modes: ["fast", "normal", "deep"], budget: false },
          }),
        chat_send: () =>
          rejectWith("REASONING_LIMIT_UNSUPPORTED", "Сервер не поддерживает лимит рассуждения"),
      });
      const user = userEvent.setup();
      renderApp();
      const box = await screen.findByRole("textbox", { name: "Сообщение" });
      await user.type(box, "старый текст{Enter}");
      expect(await screen.findByRole("button", { name: "Отправить без лимита" })).toBeTruthy();
      // Editing the draft: the consent was for the old text.
      await user.type(box, " и ещё");
      expect(screen.queryByRole("button", { name: "Отправить без лимита" })).toBeNull();
      await user.type(box, "{Enter}");
      expect(calls("chat_send")).toHaveLength(2);
      expect(calls("chat_send")[1]?.[1]).toMatchObject({
        text: "старый текст и ещё",
        allowUnlimitedReasoning: false,
      });
      // Changing the mode drops it too.
      expect(await screen.findByRole("button", { name: "Отправить без лимита" })).toBeTruthy();
      await user.click(await screen.findByRole("button", { name: /^Режим рассуждений: / }));
      await user.click(await screen.findByRole("menuitem", { name: /Глубокий/ }));
      expect(screen.queryByRole("button", { name: "Отправить без лимита" })).toBeNull();
      expect(calls("chat_send")).toHaveLength(2);
      // Back to the mode it was refused with: the dropped consent stays dropped.
      await user.click(await screen.findByRole("button", { name: /^Режим рассуждений: / }));
      await user.click(await screen.findByRole("menuitem", { name: /Обычный/ }));
      expect(screen.queryByRole("button", { name: "Отправить без лимита" })).toBeNull();
    });

    it("does not bring a dropped consent back when the old text is typed again", async () => {
      route({
        runtime_overview: readyOverview,
        chat_context: () =>
          Promise.resolve({
            limit: 8192,
            prompt: 10,
            reasoning: { modes: ["fast", "normal", "deep"], budget: false },
          }),
        chat_send: () =>
          rejectWith("REASONING_LIMIT_UNSUPPORTED", "Сервер не поддерживает лимит рассуждения"),
      });
      const user = userEvent.setup();
      renderApp();
      const box = await screen.findByRole("textbox", { name: "Сообщение" });
      // Drafts are kept per chat while the app runs (module state).
      await user.clear(box);
      await user.type(box, "текст{Enter}");
      expect(await screen.findByRole("button", { name: "Отправить без лимита" })).toBeTruthy();
      await user.type(box, "!");
      expect(screen.queryByRole("button", { name: "Отправить без лимита" })).toBeNull();
      await user.type(box, "{Backspace}");
      expect((box as HTMLTextAreaElement).value).toBe("текст");
      expect(screen.queryByRole("button", { name: "Отправить без лимита" })).toBeNull();
    });

    it("reverts the mode and explains when it cannot be saved", async () => {
      route({
        runtime_overview: readyOverview,
        get_settings: () =>
          Promise.resolve({ sidebarCollapsed: false, lastConversationId: 3, defaultReasoningMode: "normal" }),
        chat_open: () => Promise.resolve({ ...contract.chatOpened, focusMessageId: null }),
        chat_list: () => Promise.resolve(contract.chatConversationPage),
        chat_context: () =>
          Promise.resolve({
            limit: 8192,
            prompt: 10,
            reasoning: { modes: ["fast", "normal", "deep"], budget: true },
          }),
        chat_set_reasoning_mode: () => rejectWith("STORAGE_FAILURE", "диск недоступен"),
      });
      const user = userEvent.setup();
      renderApp();
      const switcher = await screen.findByRole("button", { name: /^Режим рассуждений: / });
      const before = switcher.getAttribute("aria-label");
      await user.click(switcher);
      await user.click(await screen.findByRole("menuitem", { name: /Глубокий/ }));
      expect(await screen.findByText("Не удалось сохранить режим рассуждения: диск недоступен")).toBeTruthy();
      expect(screen.getByRole("button", { name: /^Режим рассуждений: / }).getAttribute("aria-label")).toBe(
        before,
      );
    });

    it("restores the last open chat with its stored branch after restart", async () => {
      route({
        runtime_overview: readyOverview,
        get_settings: () =>
          Promise.resolve({ sidebarCollapsed: false, lastConversationId: 3, defaultReasoningMode: "normal" }),
        chat_open: () => Promise.resolve({ ...contract.chatOpened, focusMessageId: null }),
        chat_list: () => Promise.resolve(contract.chatConversationPage),
      });
      renderApp();
      expect(await screen.findByRole("heading", { name: "Как устроен поиск" })).toBeTruthy();
      expect(calls("chat_open")[0]?.[1]).toEqual({ conversationId: 3, focusMessageId: null });
      // Markdown arrives with its lazily loaded chunk; until then the raw text is shown.
      expect(await screen.findByText("FTS5")).toBeTruthy();
      expect(screen.getByLabelText("Версия 2 из 2")).toBeTruthy();
    });

    it("opens a search hit at its message", async () => {
      route({
        runtime_overview: readyOverview,
        chat_list: () => Promise.resolve(contract.chatConversationPage),
        chat_search: () => Promise.resolve(contract.chatSearchHits.slice(1)),
        chat_open: (args) =>
          Promise.resolve({
            ...contract.chatOpened,
            focusMessageId: (args as { focusMessageId: number | null }).focusMessageId,
          }),
      });
      const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
      const user = userEvent.setup();
      renderApp();
      await user.type(await screen.findByRole("searchbox", { name: "Поиск чатов" }), "FTS5");
      await user.click(await screen.findByRole("button", { name: /Через \*\*FTS5\*\*/ }));
      expect(calls("chat_search").at(-1)?.[1]).toEqual({ query: "FTS5" });
      await waitFor(() => {
        expect(calls("chat_open").at(-1)?.[1]).toEqual({ conversationId: 3, focusMessageId: 11 });
      });
      await waitFor(() => {
        expect(scroll.mock.contexts).toContainEqual(document.querySelector('[data-message-id="11"]'));
      });
    });
  });

  describe("models page", () => {
    beforeEach(() => {
      installMatchMedia(false);
    });

    /** Chat is the start page; the models page is one click away. */
    async function renderModels() {
      renderApp();
      const nav = screen.getByRole("navigation", { name: "Разделы" });
      await userEvent.setup().click(within(nav).getByRole("button", { name: "Модели" }));
    }

    it("shows the installed model as one row with its state and main action", async () => {
      route({ runtime_start: () => Promise.resolve(runtime(STARTING, 2)) });
      const user = userEvent.setup();
      await renderModels();
      const list = await screen.findByRole("list", { name: "Установленные модели" });
      expect(within(list).getByText("Bonsai-27B-PTQ1_0-mtp")).toBeTruthy();
      expect(within(list).getByRole("status").textContent).toBe("Остановлена");
      await user.click(within(list).getByRole("button", { name: "Запустить" }));
      expect(calls("runtime_start")[0]?.[1]).toEqual({ acknowledgeWarnings: false });
    });

    it("offers cancel while loading and stop once ready, in the row and the sidebar", async () => {
      route({ runtime_stop: () => Promise.resolve(runtime({ state: "stopping", pid: null }, 20)) });
      const user = userEvent.setup();
      await renderModels();
      const list = await screen.findByRole("list", { name: "Установленные модели" });
      act(() => {
        emit("runtime-state", runtime(STARTING, 5));
      });
      expect(await within(list).findByText("Загрузка модели · 0:00")).toBeTruthy();
      expect(within(list).getByRole("button", { name: "Отменить" })).toBeTruthy();
      act(() => {
        emit("runtime-state", { ...contract.runtimeOverview.runtime, seq: 6 });
      });
      expect(await within(list).findByText("Готова · порт 8080")).toBeTruthy();
      const nav = screen.getByRole("navigation", { name: "Разделы" });
      expect(within(nav).getByText("Готова · порт 8080")).toBeTruthy();
      await user.click(within(list).getByRole("button", { name: "Остановить" }));
      expect(calls("runtime_stop")).toHaveLength(1);
    });

    it("opens the server log from a failure's Подробнее; the log is not read before", async () => {
      route({
        runtime_overview: () =>
          Promise.resolve({ settings: contract.runtimeOverview.settings, runtime: contract.runtimeFailed }),
      });
      const user = userEvent.setup();
      await renderModels();
      const list = await screen.findByRole("list", { name: "Установленные модели" });
      expect(calls("runtime_log_tail")).toHaveLength(0);
      await user.click(within(list).getByRole("button", { name: "Подробнее" }));
      expect(await screen.findByText(/listening on 127.0.0.1:8080/)).toBeTruthy();
      expect(screen.getByRole("button", { name: "Открыть папку журналов" })).toBeTruthy();
    });

    it("keeps advanced configuration closed by default", async () => {
      route();
      const user = userEvent.setup();
      await renderModels();
      const toggle = await screen.findByRole("button", { name: /Расширенная конфигурация/ });
      expect(screen.queryByText("Слои на GPU")).toBeNull();
      await user.click(toggle);
      expect(screen.getByText("Слои на GPU")).toBeTruthy();
    });
  });

  describe("sidebar", () => {
    it("collapses with the button and Ctrl+B and stores the choice", async () => {
      installMatchMedia(false);
      route();
      const user = userEvent.setup();
      renderApp();
      await user.click(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" }));
      expect(calls("set_sidebar_collapsed").at(-1)?.[1]).toEqual({ collapsed: true });
      expect(await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      // Collapsed items keep their names for screen readers.
      expect(screen.getByRole("button", { name: "Модели" })).toBeTruthy();
      await user.keyboard("{Control>}b{/Control}");
      expect(calls("set_sidebar_collapsed").at(-1)?.[1]).toEqual({ collapsed: false });
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
    });

    it("restores the stored collapsed state on start", async () => {
      installMatchMedia(false);
      route({
        get_settings: () =>
          Promise.resolve({
            sidebarCollapsed: true,
            lastConversationId: null,
            defaultReasoningMode: "normal",
          }),
      });
      renderApp();
      expect(await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" })).toBeTruthy();
    });

    it("reverts and explains when the choice cannot be stored", async () => {
      installMatchMedia(false);
      route({
        set_sidebar_collapsed: () => rejectWith("STORAGE_FAILURE", "disk full"),
      });
      const user = userEvent.setup();
      renderApp();
      await user.click(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" }));
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      await user.click(screen.getByRole("button", { name: /^Настройки/ }));
      expect(await screen.findByText("disk full")).toBeTruthy();
    });

    it("collapses in a narrow window without changing the stored choice", async () => {
      const media = installMatchMedia(true);
      route();
      const user = userEvent.setup();
      renderApp();
      const expand = await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" });
      await user.click(expand);
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      expect(calls("set_sidebar_collapsed")).toHaveLength(0);
      act(() => {
        media.setNarrow(false);
      });
      expect(await screen.findByRole("button", { name: "Свернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      act(() => {
        media.setNarrow(true);
      });
      expect(await screen.findByRole("button", { name: "Развернуть боковую панель (Ctrl+B)" })).toBeTruthy();
      expect(calls("set_sidebar_collapsed")).toHaveLength(0);
    });

    it("marks Settings when an update is available", async () => {
      installMatchMedia(false);
      route({
        updater_status: () =>
          Promise.resolve({
            ...idleUpdate,
            state: { state: "available" },
            update: contract.updateStatus.update,
          }),
      });
      renderApp();
      expect(await screen.findByRole("button", { name: "Настройки, доступно обновление" })).toBeTruthy();
    });
  });

  describe("settings", () => {
    beforeEach(() => {
      installMatchMedia(false);
    });

    async function openSettings(user: ReturnType<typeof userEvent.setup>) {
      await user.click(await screen.findByRole("button", { name: /^Настройки/ }));
    }

    it("offers no theme choice: the app is dark only", async () => {
      route();
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      expect(await screen.findByRole("region", { name: "Хранение данных" })).toBeTruthy();
      expect(screen.queryByRole("radiogroup")).toBeNull();
      expect(screen.queryByText("Оформление")).toBeNull();
      expect(screen.queryByText(/Тема/)).toBeNull();
      expect(invokeMock.mock.calls.some(([name]) => name === "set_theme")).toBe(false);
    });

    it("shows the real data folder, its size and the migration source, and opens the folder", async () => {
      route();
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      expect(await screen.findByText(contract.storageUsage.dataDir)).toBeTruthy();
      expect(screen.getByText(/50,0 МиБ · 120 файлов/)).toBeTruthy();
      expect(screen.getByText(contract.storageUsage.migratedFrom)).toBeTruthy();
      await user.click(screen.getByRole("button", { name: "Открыть папку" }));
      expect(calls("open_folder").at(-1)?.[1]).toEqual({ folder: "data" });
      await user.click(screen.getByRole("button", { name: "Пересчитать" }));
      await waitFor(() => {
        expect(calls("storage_usage").length).toBeGreaterThanOrEqual(2);
      });
    });

    it("explains an unavailable database instead of offering a useless retry", async () => {
      route({
        get_settings: () => rejectWith("STORAGE_UNAVAILABLE", "Хранилище настроек недоступно"),
        get_app_info: () => Promise.resolve(contract.appInfoUnavailable),
      });
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      expect(await screen.findByText("Хранилище настроек недоступно")).toBeTruthy();
      expect(screen.getByText(/Файл базы данных не изменён/)).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Повторить" })).toBeNull();
      await user.click(screen.getByRole("button", { name: "О приложении" }));
      expect(await screen.findByText(/недоступна: cannot resolve application data directory/)).toBeTruthy();
    });

    it("keeps model options in the Модель subsection", async () => {
      route({ runtime_set_autostart: () => Promise.resolve(overview({ state: "stopped" })) });
      const user = userEvent.setup();
      renderApp();
      await openSettings(user);
      await user.click(screen.getByRole("button", { name: "Модель" }));
      await user.click(await screen.findByRole("switch", { name: "Запускать модель при старте приложения" }));
      expect(calls("runtime_set_autostart").at(-1)?.[1]).toEqual({ enabled: true });
      await user.click(screen.getByRole("button", { name: "Открыть" }));
      expect(calls("open_folder").at(-1)?.[1]).toEqual({ folder: "logs" });
    });
  });
});
