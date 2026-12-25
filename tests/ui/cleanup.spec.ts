import { expect, test, type Page } from "@playwright/test";

async function openCleanup(page: Page, query = "") {
  await page.goto(`/tests/ui/harness.html${query ? `?${query}` : ""}`);
  await page.getByRole("button", { name: "Cleanup", exact: true }).click();
  await page.getByRole("button", { name: /Find clutter/ }).click();
  await expect(page.getByRole("heading", { name: "Cleanup", exact: true })).toBeVisible();
}

const calls = (page: Page, cmd: string) => page.evaluate((c) => window.__OSSI_TEST__!.calls.filter((call) => call.cmd === c).map((call) => call.args), cmd);

const row = (page: Page, name: string) => page.locator(".sheet .row").filter({ has: page.getByRole("button", { name, exact: true }) });

test("opening the tab measures nothing until the dial is pressed, then shows each find live", async ({ page }) => {
  await page.goto("/tests/ui/harness.html?cleanupScanMs=150");
  await page.getByRole("button", { name: "Cleanup", exact: true }).click();
  await expect(page.getByText(/Nothing is deleted until you choose/)).toBeVisible();
  expect(await calls(page, "cleanup_scan")).toEqual([]);
  await page.getByRole("button", { name: /Find clutter/ }).click();
  await expect(page.getByRole("heading", { name: "Looking for files to clean up" })).toBeVisible();
  await expect(page.locator(".sheet .row.found").first()).toContainText("Temporary files");
  await expect(page.locator(".facts")).toContainText(/\d+ of \d+ checked/);
  await expect(page.locator(".dial")).toContainText("found so far");
  await expect(page.getByRole("heading", { name: /Safe to remove/ })).toBeVisible();
  expect((await calls(page, "cleanup_scan")).length).toBe(1);
});

test("the tab groups what is safe, what has a cost and what is already clean", async ({ page }) => {
  await openCleanup(page);
  await expect(page.getByRole("heading", { name: /Safe to remove/ })).toContainText("3");
  await expect(page.getByRole("heading", { name: /Has a cost/ })).toContainText("3");
  await expect(page.getByRole("heading", { name: /Already clean/ })).toContainText("Show 1");
  await expect(row(page, "Temporary files").getByRole("switch")).toHaveAttribute("aria-checked", "true");
  await expect(row(page, "Shader caches").getByRole("switch")).toHaveAttribute("aria-checked", "false");
  await expect(row(page, "Shader caches")).toContainText("stutter");
  await expect(row(page, "Make updates permanent")).toContainText("Not reported");
  // The three safe ones: 3.2 GB + 368 MB + 27 MB, as Windows estimates them.
  await expect(page.locator(".dial")).toContainText("3.6 GB");
  await expect(page.getByRole("button", { name: "Clean up · 3.6 GB" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Optimize drive (retrim)" })).toBeVisible();
  await expect(page.locator(".facts")).toContainText("free of 2.0 TB on C:");
});

test("a safe selection cleans at once and shows what was freed", async ({ page }) => {
  await openCleanup(page);
  await page.getByRole("button", { name: "Clean up · 3.6 GB" }).click();
  await expect(page.getByRole("heading", { name: "Cleanup finished" })).toBeVisible();
  expect(await calls(page, "cleanup_run")).toEqual([{ ids: ["temp.user", "cache.internet", "cache.thumbnails"] }]);
  await expect(page.locator(".facts")).toContainText("3.6 GB freed");
  await page.getByRole("button", { name: "Done" }).click();
  await expect(page.getByRole("heading", { name: /Safe to remove/ })).toBeVisible();
  await page.getByRole("button", { name: "History" }).click();
  await expect(page.getByText("Cleanups and drive optimizations")).toBeVisible();
  await expect(page.locator(".sheet")).toContainText("3 categories · 3.6 GB freed");
});

test("a selection with a cost asks first, and Cancel keeps everything", async ({ page }) => {
  await openCleanup(page);
  await row(page, "Shader caches").getByRole("switch").click();
  await page.getByRole("button", { name: /^Clean up/ }).click();
  const dialog = page.getByRole("alertdialog", { name: "Clean up with these costs?" });
  await expect(dialog).toContainText("Shader caches");
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "cleanup_run")).toEqual([]);
  await page.getByRole("button", { name: /^Clean up/ }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Clean up" }).click();
  await expect(page.getByRole("heading", { name: "Cleanup finished" })).toBeVisible();
  expect(await calls(page, "cleanup_run")).toEqual([{ ids: ["temp.user", "cache.internet", "cache.thumbnails", "cache.shaders"] }]);
});

test("the choice is remembered on this PC", async ({ page }) => {
  await openCleanup(page);
  await row(page, "Thumbnails").getByRole("switch").click();
  await page.reload();
  await page.getByRole("button", { name: "Cleanup", exact: true }).click();
  await page.getByRole("button", { name: /Find clutter/ }).click();
  await expect(row(page, "Thumbnails").getByRole("switch")).toHaveAttribute("aria-checked", "false");
});

test("while it runs the tabs wait, and Stop leaves the rest", async ({ page }) => {
  await openCleanup(page, "cleanupStepMs=600");
  await page.getByRole("button", { name: /^Clean up/ }).click();
  await expect(page.getByRole("heading", { name: "Cleaning up" })).toBeVisible();
  await expect(page.getByRole("button", { name: "History" })).toBeDisabled();
  await page.getByRole("button", { name: "Stop" }).click();
  await expect(page.getByRole("heading", { name: "Cleanup stopped" })).toBeVisible();
  expect((await calls(page, "cancel_cleanup")).length).toBe(1);
});

test("a problem is shown per category", async ({ page }) => {
  await openCleanup(page, "cleanup=partly");
  await row(page, "Shader caches").getByRole("switch").click();
  await page.getByRole("button", { name: /^Clean up/ }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Clean up" }).click();
  await expect(page.getByRole("heading", { name: "Cleanup finished with problems" })).toBeVisible();
  await expect(page.locator(".sheet")).toContainText("in use");
});

test("Optimize drive runs Windows' own tool and says when it is done", async ({ page }) => {
  await openCleanup(page);
  await page.getByRole("button", { name: "Optimize drive (retrim)" }).click();
  await expect(page.locator(".dial")).toContainText("Drive optimized");
  await expect(page.locator(".dial")).toContainText("Retrim on C: · SSD");
  await expect(page.locator(".facts")).toContainText("Took 1m 0s");
  await page.getByRole("button", { name: "Done" }).click();
  expect((await calls(page, "cleanup_optimize")).length).toBe(1);
});

test("errors, a busy data folder and an empty drive", async ({ page }) => {
  await openCleanup(page, "cleanup=error");
  await expect(page.getByText(/cannot clean that user's files/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Retry" })).toBeVisible();

  await openCleanup(page, "cleanup=busy");
  await page.getByRole("button", { name: /^Clean up/ }).click();
  await expect(page.getByText("Cleanup could not run.")).toBeVisible();

  await page.goto("/tests/ui/harness.html?cleanup=empty");
  await page.getByRole("button", { name: "Cleanup", exact: true }).click();
  await page.getByRole("button", { name: /Find clutter/ }).click();
  await expect(page.locator(".dial")).toContainText("Nothing to clean up");
});

test("Cleanup, Restore and Startup fit the smallest window", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  const sheetFits = async () => {
    const sheet = await page.locator(".sheet").boundingBox();
    expect(sheet && sheet.x + sheet.width <= 900 && sheet.y + sheet.height <= 600).toBe(true);
  };

  await openCleanup(page);
  await sheetFits();

  await page.getByRole("button", { name: "Restore", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Restore points" })).toBeVisible();
  await sheetFits();

  await page.getByRole("button", { name: "Startup", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Startup apps" })).toBeVisible();
  await sheetFits();
});
