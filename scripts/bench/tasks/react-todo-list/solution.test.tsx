import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { TodoList } from "./solution";

function add(text: string) {
  fireEvent.change(screen.getByLabelText("Новая задача"), { target: { value: text } });
  fireEvent.click(screen.getByRole("button", { name: "Добавить" }));
}

describe("TodoList", () => {
  it("starts empty", () => {
    render(<TodoList />);
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
    expect(screen.getByText("Осталось: 0")).toBeTruthy();
  });

  it("adds trimmed items and clears the input", () => {
    render(<TodoList />);
    add("  Купить хлеб  ");
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
    expect(screen.getByRole("checkbox", { name: "Купить хлеб" })).toBeTruthy();
    expect((screen.getByLabelText("Новая задача") as HTMLInputElement).value).toBe("");
    expect(screen.getByText("Осталось: 1")).toBeTruthy();
  });

  it("ignores blank input", () => {
    render(<TodoList />);
    add("   ");
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
  });

  it("adds on Enter through the form", () => {
    render(<TodoList />);
    const input = screen.getByLabelText("Новая задача");
    fireEvent.change(input, { target: { value: "Позвонить" } });
    fireEvent.submit(input);
    expect(screen.getByRole("checkbox", { name: "Позвонить" })).toBeTruthy();
  });

  it("toggles items and counts the remaining ones", () => {
    render(<TodoList />);
    add("Первая");
    add("Вторая");
    const first = screen.getByRole("checkbox", { name: "Первая" }) as HTMLInputElement;
    fireEvent.click(first);
    expect(first.checked).toBe(true);
    expect(screen.getByText("Осталось: 1")).toBeTruthy();
    fireEvent.click(first);
    expect(screen.getByText("Осталось: 2")).toBeTruthy();
  });

  it("keeps duplicates as separate items", () => {
    render(<TodoList />);
    add("Одно и то же");
    add("Одно и то же");
    const boxes = screen.getAllByRole("checkbox", { name: "Одно и то же" });
    expect(boxes).toHaveLength(2);
    fireEvent.click(boxes[0] as HTMLElement);
    expect((boxes[1] as HTMLInputElement).checked).toBe(false);
  });
});
