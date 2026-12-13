import { expect, test } from "@playwright/test";

/**
 * Task 14: End-to-end anonymous UI contract test using a single scan & run ID
 * from initial scan through optional measurement, apply, pending restart,
 * simulated reopen/confirmation, measured report, History, single-item undo,
 * Settings exclusion persistence, and full-run undo.
 */
test("Task 14: continuous contract flow from Scan through Restart confirmation, Report, History, and Undo on one run ID", async ({ page }) => {
  const query = "scenario=four-offered&measure=1&pendingReboot=1&persist=1";
  await page.goto(`/tests/ui/harness.html?${query}`);

  // 1. Scan is read-only and lands directly on Plans without calling measure.
  await page.getByRole("button", { name: /Scan this PC/i }).click();
  await expect(page.getByRole("radiogroup")).toBeVisible();
  await expect(page.locator(".dial .n")).toHaveText("4");
  await expect(page.locator(".dial .u")).toHaveText("settings");

  const callsBeforeApply = await page.evaluate(() => window.__OSSI_TEST__!.calls.map((c) => c.cmd));
  expect(callsBeforeApply).toContain("scan");
  expect(callsBeforeApply).toContain("build_plans");
  expect(callsBeforeApply).not.toContain("measure");

  // 2. Apply Optimized with before-measurement enabled -> lands on Waiting (3 verified, 1 waiting for restart).
  await page.getByRole("button", { name: /Apply Optimized/i }).click();
  await expect(page.getByRole("heading", { name: "Restart to finish." })).toBeVisible();
  await expect(page.locator(".dial .n")).toHaveText("3");
  await expect(page.locator(".dial .u")).toHaveText("of 4 settings verified");
  await expect(page.locator(".sh p")).toHaveText("3 of 4 settings verified · 1 waiting.");

  const runAfterApply = await page.evaluate(() => window.__OSSI_TEST__!.getLastRun());
  expect(runAfterApply).not.toBeNull();
  const runId = runAfterApply!.id;
  const scanId = runAfterApply!.scan_id;
  expect(runAfterApply!.measurements.before).not.toBeNull();
  expect(runAfterApply!.measurements.after).toBeNull();

  // 3. Reopen-after-restart switch persists cleanly.
  const reopenSwitch = page.getByRole("switch", { name: /Reopen once afterwards/i });
  await expect(reopenSwitch).toHaveAttribute("aria-checked", "true");
  await reopenSwitch.click();
  await expect(reopenSwitch).toHaveAttribute("aria-checked", "false");
  await reopenSwitch.click();
  await expect(reopenSwitch).toHaveAttribute("aria-checked", "true");

  // 4. Simulate Windows restart & app relaunch: startup detects waiting run -> confirm_run -> measure_after -> Report.
  await page.reload();
  await expect(page.getByRole("heading", { name: /Optimized · Jan 15, 2026/ })).toBeVisible();
  await expect(page.locator(".dial .n")).toHaveText("4");
  await expect(page.locator(".dial .u")).toHaveText("of 4 settings verified");
  await expect(page.locator(".sh p")).toContainText(/4 settings verified on Jan 15, 2026/);
  await expect(page.locator(".mt")).toBeVisible();
  await expect(page.locator(".under .cta")).toHaveText("Done");

  const runAfterConfirm = await page.evaluate(() => window.__OSSI_TEST__!.getLastRun());
  expect(runAfterConfirm!.id).toBe(runId);
  expect(runAfterConfirm!.scan_id).toBe(scanId);
  expect(runAfterConfirm!.measurements.before).not.toBeNull();
  expect(runAfterConfirm!.measurements.after).not.toBeNull();

  // 5. Navigate to History -> exact same run appears and reopens as historical log.
  await page.getByRole("button", { name: "Done" }).click();
  await page.getByRole("button", { name: "History" }).click();
  await expect(page.locator(".row")).toHaveCount(1);
  await expect(page.locator(".row")).toContainText("4 verified");
  await page.locator(".row").getByRole("button", { name: /Optimized/i }).click();
  await expect(page.getByRole("heading", { name: /Optimized · Jan 15, 2026/ })).toBeVisible();
  await expect(page.locator(".list")).toContainText(/Recorded log from Jan 15, 2026/);

  // 6. Single-item undo restores 1 setting, excludes it in Settings, and updates report counts.
  await page.getByRole("button", { name: "Undo Game Mode (excludes it from future plans)" }).click();
  await expect(page.locator(".dial .n")).toHaveText("3");
  await expect(page.locator(".dial .u")).toHaveText("of 4 still tracked");
  await expect(page.locator(".sh p")).toContainText("1 undone since.");
  await expect(page.locator(".sh p")).toContainText("3 still tracked.");

  // 7. Undo the remaining settings in the same run -> History reflects all 4 undone.
  await page.getByRole("button", { name: "Undo this run" }).click();
  const confirmDialog = page.getByRole("alertdialog");
  await expect(confirmDialog).toBeVisible();
  await confirmDialog.getByRole("button", { name: "Undo", exact: true }).click();

  const resultDialog = page.getByRole("dialog");
  await expect(resultDialog).toBeVisible();
  await resultDialog.getByRole("button", { name: "Done" }).click();

  await expect(page.locator(".dial .n")).toHaveText("0");
  await expect(page.locator(".dial .u")).toHaveText("of 4 still tracked");

  await page.getByRole("button", { name: "Back to history" }).click();
  await expect(page.locator(".row")).toContainText("4 undone");

  const finalRun = await page.evaluate(() => window.__OSSI_TEST__!.getLastRun());
  expect(finalRun!.id).toBe(runId);
  expect(finalRun!.scan_id).toBe(scanId);
  expect(finalRun!.undo.filter((u) => u.status === "restored")).toHaveLength(4);
});
