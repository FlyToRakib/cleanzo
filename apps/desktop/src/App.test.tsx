import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { PlanRequest } from "./lib/bindings/PlanRequest";
import { ago, bytes, duration } from "./lib/format";
import { breakDatabase, calls, forgetSaved } from "./lib/mock";
import { useApp } from "./lib/store";

const user = userEvent.setup();
const open = async (name: string) => user.click(within(screen.getByRole("navigation", { name: "Main" })).getByRole("button", { name }));
const sent = (command: string) => calls.filter((c) => c.command === command);

beforeEach(() => {
  calls.length = 0;
  useApp.setState(useApp.getInitialState(), true);
});

// React reports real mistakes, such as repeated keys, only as console errors.
const errors = vi.spyOn(console, "error");
afterEach(() => {
  expect(errors.mock.calls).toEqual([]);
  errors.mockClear();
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
    expect(((await screen.findByRole("checkbox", { name: "Select hiberfil.sys" })) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("saved scans", () => {
  it("opens the last scan without scanning again, then keeps it visible during a rescan", async () => {
    render(<App />);
    await open("Storage Analyzer");
    expect(await screen.findByText(/scanned 2 days ago/)).toBeTruthy();
    expect(sent("start_scan")).toHaveLength(0);
    expect(await screen.findByText("+28.0 GB")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Grew most first" }));
    const first = within(screen.getByRole("region", { name: "Folders" })).getAllByRole("row")[1]!;
    expect(within(first).getByText("Games")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Scan again" }));
    expect(sent("start_scan")[0]!.args).toEqual({ kind: "analysis", roots: ["scan-analysis"] });
    expect(screen.getByRole("region", { name: "Folders" })).toBeTruthy();
  });

  it("lists every drive with its saved scan and marks view-only drives", async () => {
    render(<App />);
    await open("Storage Analyzer");
    await user.click(await screen.findByRole("button", { name: "Other drive or folder" }));
    expect(await screen.findByText(/View only, because this drive uses exFAT/)).toBeTruthy();
    expect(screen.getByText(/not available now/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Back to results" }));
    expect(await screen.findByRole("region", { name: "Folders" })).toBeTruthy();
  });

  it("carries on with the rest after files are recycled, and names them first", async () => {
    render(<App />);
    await open("Large Files");
    await user.click(await screen.findByRole("checkbox", { name: "Select trip-footage.mp4" }));
    await user.click(screen.getByRole("button", { name: "Move to Recycle Bin" }));
    const files = await screen.findByRole("list", { name: "Files" });
    expect(within(files).getByText("trip-footage.mp4")).toBeTruthy();
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Move to Recycle Bin" }));
    await screen.findByText("Why items were left in place");
    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(useApp.getState().scans.analysis).toBe("scan-next");
    expect(await screen.findByRole("checkbox", { name: "Select trip-footage.mp4" })).toBeTruthy();
  });

  it("can be deleted, and then the picker comes first", async () => {
    render(<App />);
    await open("Settings");
    const row = (await screen.findByText("Saved scans")).closest("li")!;
    await user.click(await within(row).findByRole("button", { name: "Delete" }));
    expect(await screen.findByText("Saved scans deleted.")).toBeTruthy();
    forgetSaved();
    await open("Storage Analyzer");
    expect((await screen.findAllByRole("button", { name: "Scan drive" })).length).toBe(3);
  });
});

it("offers a repair when the safety database is damaged", async () => {
  breakDatabase();
  render(<App />);
  await user.click(await screen.findByRole("button", { name: "Repair" }));
  expect(await screen.findByText(/Cleaning is on again/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Repair" })).toBeNull();
});

it("shows a cleanup that was already running", async () => {
  render(<App />);
  await screen.findByText("Your storage");
  useApp.setState({ flow: { stage: "running", plan: null }, closing: true });
  expect(await screen.findByText(/still working/)).toBeTruthy();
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
  const day = 86_400_000;
  expect([0, day / 24, day, 3 * day, 21 * day, 90 * day].map((d) => ago(1e12 - d, 1e12))).toEqual(["just now", "1 hour ago", "yesterday", "3 days ago", "3 weeks ago", "3 months ago"]);
});
