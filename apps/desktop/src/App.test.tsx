import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "./App";
import type { PlanRequest } from "./lib/bindings/PlanRequest";
import { bytes, duration } from "./lib/format";
import { calls } from "./lib/mock";

const user = userEvent.setup();
const open = async (name: string) => user.click(within(screen.getByRole("navigation", { name: "Main" })).getByRole("button", { name }));
const sent = (command: string) => calls.filter((c) => c.command === command);

beforeEach(() => {
  calls.length = 0;
});

describe("cleanup flow", () => {
  it("changes nothing until the plan is approved, then sends the sealed plan", async () => {
    render(<App />);
    await open("Smart Clean");
    await user.click(await screen.findByRole("button", { name: "Start scan" }));
    await user.click(await screen.findByRole("button", { name: "Review plan" }));
    expect(await screen.findByText(/This cannot be undone/)).toBeTruthy();
    expect(sent("execute_plan")).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Delete permanently" }));
    expect(await screen.findByText("Done")).toBeTruthy();
    expect(sent("execute_plan")[0]!.args).toEqual({ planId: "p1", digest: "sealed" });
    expect(screen.getByText("In use by another program")).toBeTruthy();
  });

  it("cancelling the review runs nothing", async () => {
    render(<App />);
    await open("Smart Clean");
    await user.click(await screen.findByRole("button", { name: "Start scan" }));
    await user.click(await screen.findByRole("button", { name: "Review plan" }));
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(sent("execute_plan")).toHaveLength(0);
  });

  it("preselects safe groups only and locks blocked ones", async () => {
    render(<App />);
    await open("Deep Clean");
    await user.click(await screen.findByRole("button", { name: "Start scan" }));
    const box = async (n: string) => (await screen.findByRole("checkbox", { name: `Select ${n}` })) as HTMLButtonElement;
    expect((await box("Old temporary files")).ariaChecked ?? (await box("Old temporary files")).getAttribute("aria-checked")).toBe("true");
    expect((await box("npm download cache")).getAttribute("aria-checked")).toBe("false");
    expect((await box("Google Chrome cache")).disabled).toBe(true);
  });

  it("never preselects leftovers and only offers quarantine", async () => {
    render(<App />);
    await open("App Leftovers");
    await user.click(await screen.findByRole("button", { name: "Start scan" }));
    const first = await screen.findByRole("checkbox", { name: "Select Audacity" });
    expect(screen.getAllByRole("checkbox").every((c) => c.getAttribute("aria-checked") === "false")).toBe(true);
    await user.click(first);
    await user.click(screen.getByRole("button", { name: "Review plan" }));
    await screen.findByRole("button", { name: "Move to quarantine" });
    expect((sent("create_plan")[0]!.args.request as PlanRequest).action).toBe("quarantine");
  });
});

describe("personal files", () => {
  it("duplicates always leave one copy per set and use the Recycle Bin", async () => {
    render(<App />);
    await open("Duplicates");
    await user.click((await screen.findAllByRole("button", { name: "Scan drive" }))[0]!);
    const set = (await screen.findAllByRole("region", { name: /Duplicate set/ }))[0]!;
    const boxes = within(set).getAllByRole("checkbox") as HTMLButtonElement[];
    await user.click(boxes[1]!);
    await user.click(boxes[2]!);
    expect(boxes[0]!.disabled).toBe(true);
    await user.click(screen.getByRole("button", { name: "Move to Recycle Bin" }));
    await screen.findByText("Move these to the Recycle Bin?");
    expect(sent("create_plan")[0]!.args.request).toMatchObject({ action: "recycleBin", selections: [{ groupId: "d0", only: [1, 2] }] });
  });

  it("protected large files cannot be selected", async () => {
    render(<App />);
    await open("Large Files");
    await user.click((await screen.findAllByRole("button", { name: "Scan drive" }))[0]!);
    expect(((await screen.findByRole("checkbox", { name: "Select hiberfil.sys" })) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("other pages", () => {
  it.each([
    ["Disk Health", "Windows tools"],
    ["Quarantine", "Leftover from OBS Studio"],
    ["Activity", "Moved to quarantine"],
    ["Settings", "Folders Cleanzo never cleans"],
  ])("%s renders", async (page, text) => {
    render(<App />);
    await open(page);
    expect(await screen.findByText(text)).toBeTruthy();
  });

  it("emptying the Recycle Bin asks first", async () => {
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Empty" }));
    await screen.findByText(/This cannot be undone/);
    expect(sent("empty_bin")).toHaveLength(0);
  });
});

it("formats sizes like File Explorer", () => {
  expect([bytes(0), bytes(1), bytes(1536), bytes(1024 ** 3 * 2.5), bytes(-2048)]).toEqual(["0 bytes", "1 byte", "1.50 KB", "2.50 GB", "−2.00 KB"]);
  expect([duration(400), duration(4000), duration(65_000)]).toEqual(["under a second", "4 s", "1 min 5 s"]);
});
