import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Markdown } from "./Markdown";

describe("Markdown (model output)", () => {
  it("shows raw HTML as text and runs nothing", () => {
    const { container } = render(
      <Markdown
        text={'<script>window.pwned = 1</script>\n\n<img src="x" onerror="alert(1)">'}
        onOpenLink={vi.fn()}
      />,
    );
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("<script>");
  });

  it("never loads images", () => {
    const { container } = render(
      <Markdown text="![схема](https://example.com/a.png)" onOpenLink={vi.fn()} />,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByText(/Изображение: схема — не загружается/)).toBeTruthy();
  });

  it("turns links into buttons that ask before opening", async () => {
    const onOpenLink = vi.fn();
    const { container } = render(
      <Markdown text="[docs](https://example.com/docs) и [x](javascript:alert(1))" onOpenLink={onOpenLink} />,
    );
    expect(container.querySelector("a")).toBeNull();
    await userEvent.setup().click(screen.getByRole("button", { name: "docs" }));
    expect(onOpenLink).toHaveBeenCalledWith("https://example.com/docs");
  });

  it("renders GFM tables and highlighted code with a copy button", () => {
    const { container } = render(
      <Markdown
        text={"| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```"}
        onOpenLink={vi.fn()}
      />,
    );
    expect(container.querySelector("table")).toBeTruthy();
    expect(screen.getByText("rust")).toBeTruthy();
    expect(container.querySelector(".hljs-keyword")?.textContent).toBe("fn");
    expect(screen.getByRole("button", { name: "Копировать код" })).toBeTruthy();
  });

  it("shows code in a language without a bundled grammar as plain text", () => {
    const { container } = render(<Markdown text={"```haskell\nmain = print 1\n```"} onOpenLink={vi.fn()} />);
    expect(screen.getByText("haskell")).toBeTruthy();
    expect(container.querySelector("pre")?.textContent).toBe("main = print 1\n");
  });

  it("highlights by alias (ts, ps1, toml)", () => {
    const { container } = render(
      <Markdown text={"```ts\nconst a = 1;\n```\n\n```ps1\nGet-Item .\n```"} onOpenLink={vi.fn()} />,
    );
    expect(container.querySelectorAll(".hljs-keyword, .hljs-built_in").length).toBeGreaterThan(1);
  });
});
