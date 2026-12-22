import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import type { ContextInfo } from "@/shared/ipc/chat";
import type { ReasoningMode } from "@/shared/ipc/dto";
import { TooltipProvider } from "@/shared/ui/tooltip";

import { Composer } from "./Composer";

function Harness(props: {
  onSend: () => void;
  onStop: () => void;
  generating?: boolean;
  context?: ContextInfo | null;
  current?: boolean;
  disabledReason?: string | null;
  onModeChange?: (mode: ReasoningMode) => void;
}) {
  const [value, setValue] = useState("");
  return (
    <TooltipProvider>
      <Composer
        value={value}
        onChange={setValue}
        onSend={props.onSend}
        onStop={props.onStop}
        generating={props.generating ?? false}
        disabledReason={props.disabledReason ?? null}
        context={{ info: props.context ?? null, current: props.current ?? true }}
        mode="normal"
        onModeChange={props.onModeChange ?? vi.fn()}
      />
    </TooltipProvider>
  );
}

describe("Composer", () => {
  it("sends on Enter and adds a line on Shift+Enter", async () => {
    const onSend = vi.fn();
    const user = userEvent.setup();
    render(<Harness onSend={onSend} onStop={vi.fn()} />);
    const field = screen.getByRole("textbox", { name: "Сообщение" });
    await user.type(field, "{Enter}");
    expect(onSend).not.toHaveBeenCalled();
    await user.type(field, "строка{Shift>}{Enter}{/Shift}вторая");
    expect((field as HTMLTextAreaElement).value).toBe("строка\nвторая");
    await user.type(field, "{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("stops with Esc and the stop button while generating", async () => {
    const onStop = vi.fn();
    const onSend = vi.fn();
    const user = userEvent.setup();
    render(<Harness onSend={onSend} onStop={onStop} generating />);
    const field = screen.getByRole("textbox", { name: "Сообщение" });
    await user.type(field, "ещё{Enter}{Escape}");
    expect(onSend).not.toHaveBeenCalled();
    expect(onStop).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Остановить генерацию" }));
    expect(onStop).toHaveBeenCalledTimes(2);
  });

  it("shows exact context use and warns near the limit without blocking", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(
      <Harness
        onSend={onSend}
        onStop={vi.fn()}
        context={{ limit: 8192, prompt: 7510, reasoning: { modes: [], budget: true } }}
      />,
    );
    expect(screen.getByRole("status").textContent).toMatch(/почти заполнен/);
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "вопрос{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("does not send what surely exceeds the context", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(
      <Harness
        onSend={onSend}
        onStop={vi.fn()}
        context={{ limit: 8192, prompt: 8195, reasoning: { modes: [], budget: true } }}
      />,
    );
    expect(screen.getByRole("status").textContent).toMatch(/не поместится/);
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "вопрос{Enter}");
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends when the context size is unknown", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(
      <Harness
        onSend={onSend}
        onStop={vi.fn()}
        context={{ limit: null, prompt: null, reasoning: { modes: [], budget: true } }}
      />,
    );
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "вопрос{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("never refuses on a count made for an older text, branch or model", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(
      <Harness
        onSend={onSend}
        onStop={vi.fn()}
        context={{ limit: 8192, prompt: 8195, reasoning: { modes: [], budget: true } }}
        current={false}
      />,
    );
    expect(screen.getByRole("status").textContent).toMatch(/Проверяю/);
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "короче{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("offers only the modes the server accepts and is locked while generating", async () => {
    const user = userEvent.setup();
    const onModeChange = vi.fn();
    const { rerender } = render(
      <Harness
        onSend={vi.fn()}
        onStop={vi.fn()}
        onModeChange={onModeChange}
        context={{ limit: 16384, prompt: 100, reasoning: { modes: [], budget: true } }}
      />,
    );
    expect(screen.queryByRole("button", { name: /Режим рассуждений/ })).toBeNull();

    rerender(
      <Harness
        onSend={vi.fn()}
        onStop={vi.fn()}
        onModeChange={onModeChange}
        context={{
          limit: 16384,
          prompt: 100,
          reasoning: { modes: ["fast", "normal", "deep"], budget: true },
        }}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Режим рассуждений: Обычный" }));
    await user.click(await screen.findByRole("menuitem", { name: /Глубокий/ }));
    expect(onModeChange).toHaveBeenCalledWith("deep");

    rerender(
      <Harness
        onSend={vi.fn()}
        onStop={vi.fn()}
        generating
        onModeChange={onModeChange}
        context={{
          limit: 16384,
          prompt: 100,
          reasoning: { modes: ["fast", "normal", "deep"], budget: true },
        }}
      />,
    );
    expect(
      screen.getByRole<HTMLButtonElement>("button", { name: "Режим рассуждений: Обычный" }).disabled,
    ).toBe(true);
  });

  it("warns when little room is left for the answer but still sends", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(
      <Harness
        onSend={onSend}
        onStop={vi.fn()}
        context={{ limit: 16384, prompt: 15000, reasoning: { modes: [], budget: true } }}
      />,
    );
    expect(screen.getByRole("status").textContent).toMatch(
      /Мало места для ответа: осталось 1\u00a0384|Мало места для ответа: осталось 1.384/,
    );
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "вопрос{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("warns early when the server has no working reasoning limit and room is short", () => {
    const modes = ["fast", "normal", "deep"] as ReasoningMode[];
    const { rerender } = render(
      <Harness
        onSend={vi.fn()}
        onStop={vi.fn()}
        context={{ limit: 16384, prompt: 9000, reasoning: { modes, budget: false } }}
      />,
    );
    expect(screen.getByRole("status").textContent).toMatch(/не поддерживает лимит рассуждения/);
    // Enough room (≥ 2048 + 6144) or a working limit: no warning.
    rerender(
      <Harness
        onSend={vi.fn()}
        onStop={vi.fn()}
        context={{ limit: 16384, prompt: 8000, reasoning: { modes, budget: false } }}
      />,
    );
    expect(screen.queryByRole("status")).toBeNull();
    rerender(
      <Harness
        onSend={vi.fn()}
        onStop={vi.fn()}
        context={{ limit: 16384, prompt: 9000, reasoning: { modes, budget: true } }}
      />,
    );
    expect(screen.queryByRole("status")).toBeNull();
  });
});
