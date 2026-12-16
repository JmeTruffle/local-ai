import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import type { ContextInfo } from "@/shared/ipc/chat";
import { TooltipProvider } from "@/shared/ui/tooltip";

import { Composer } from "./Composer";

function Harness(props: {
  onSend: () => void;
  onStop: () => void;
  generating?: boolean;
  context?: ContextInfo | null;
  current?: boolean;
  disabledReason?: string | null;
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
    render(<Harness onSend={onSend} onStop={vi.fn()} context={{ limit: 8192, prompt: 7510 }} />);
    expect(screen.getByRole("status").textContent).toMatch(/почти заполнен/);
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "вопрос{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("does not send what surely exceeds the context", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(<Harness onSend={onSend} onStop={vi.fn()} context={{ limit: 8192, prompt: 8195 }} />);
    expect(screen.getByRole("status").textContent).toMatch(/не поместится/);
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "вопрос{Enter}");
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends when the context size is unknown", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(<Harness onSend={onSend} onStop={vi.fn()} context={{ limit: null, prompt: null }} />);
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "вопрос{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("never refuses on a count made for an older text, branch or model", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    render(
      <Harness onSend={onSend} onStop={vi.fn()} context={{ limit: 8192, prompt: 8195 }} current={false} />,
    );
    expect(screen.getByRole("status").textContent).toMatch(/Проверяю/);
    await user.type(screen.getByRole("textbox", { name: "Сообщение" }), "короче{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
  });
});
