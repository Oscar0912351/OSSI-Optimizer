import { expect, test, type Page } from "@playwright/test";

async function openAndScan(page: Page, query: string) {
  await page.goto(`/tests/ui/harness.html?${query}`);
  const scanButton = page.getByRole("button", { name: "Scan this PC" });
  await expect(scanButton).toBeVisible();
  await scanButton.click();
  await expect(page.getByRole("radiogroup", { name: "Plan" })).toBeVisible();
}

test("mixed 8+1 plan reports exact reasons without contradictory copy", async ({ page }) => {
  await openAndScan(page, "scenario=mixed-8-plus-1");

  const cta = page.locator("button.cta");
  await expect(cta).toBeDisabled();
  await expect(cta).toHaveText("No recommended changes");

  await expect(page.locator("main.sheet")).toContainText("8 already right · 1 not on this PC");
  await expect(page.locator("main.sheet")).toContainText("1 manual check");
  await expect(page.locator("main.sheet")).not.toContainText("Nothing in this plan applies to this PC");
  await expect(page.locator(".under .facts")).toContainText("8 already right");
  await expect(page.locator(".under .facts")).toContainText("1 not on this PC");
  await expect(page.locator(".under .facts")).toContainText("1 manual check");
  await expect(page.locator(".stage")).toHaveAttribute("data-tone", "dark");
  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "Optimized No recommended changes");
});

test("only-matched plan shows No recommended changes with disabled CTA", async ({ page }) => {
  await openAndScan(page, "scenario=only-matched");

  const cta = page.locator("button.cta");
  await expect(cta).toBeDisabled();
  await expect(cta).toHaveText("No recommended changes");
  await expect(page.locator("main.sheet")).toContainText("8 already right");
  await expect(page.locator("main.sheet")).not.toContainText("not on this PC");
});

test("only-not-applicable plan shows No applicable changes", async ({ page }) => {
  await openAndScan(page, "scenario=only-not-applicable");

  const cta = page.locator("button.cta");
  await expect(cta).toBeDisabled();
  await expect(cta).toHaveText("No applicable changes");
  await expect(page.locator("main.sheet .sh p")).toHaveText("Nothing in this plan applies to this PC.");
  await expect(page.locator("main.sheet")).toContainText("3 not on this PC");
});

test("four deselected changes show No changes selected and re-select in one batch", async ({ page }) => {
  await openAndScan(page, "scenario=four-deselected");

  const cta = page.locator("button.cta");
  await expect(cta).toBeDisabled();
  await expect(cta).toHaveText("No changes selected");
  await expect(page.locator(".stage")).toHaveAttribute("data-tone", "dark");
  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "Optimized No changes selected");
  await expect(page.locator("main.sheet")).toContainText("4 unchecked, remembered for next time");

  await page.getByRole("button", { name: "Select all again" }).click();

  await expect(cta).toBeEnabled();
  await expect(cta).toHaveText("Apply Optimized");

  const setExcludedCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "set_excluded"),
  );
  expect(setExcludedCalls).toHaveLength(1);
  expect((setExcludedCalls[0]?.args as { ids: string[]; excluded: boolean }).ids).toHaveLength(4);
  expect((setExcludedCalls[0]?.args as { ids: string[]; excluded: boolean }).excluded).toBe(false);
});

test("unknown settings never show green and always surface unreadable count", async ({ page }) => {
  await openAndScan(page, "scenario=unknown-settings");

  const cta = page.locator("button.cta");
  await expect(cta).toBeDisabled();
  await expect(cta).toHaveText("Some settings couldn't be checked");
  await expect(page.locator(".stage")).toHaveAttribute("data-tone", "dark");
  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "Optimized Some settings couldn't be checked");
  await expect(page.locator("main.sheet")).toContainText("2 settings in this plan could not be read");
  await expect(page.locator("main.sheet")).toContainText("1 already right · 2 couldn't be checked");
});

test("save error preserves previous exclusions and blocks Apply until refreshed", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&failSave=1");

  const firstSwitch = page.locator("main.sheet button[role='switch']").first();
  await firstSwitch.click();

  await expect(page.locator("[role='alert']")).toBeVisible();
  await expect(page.locator("button.cta")).toBeDisabled();
  const excludedAfterFail = await page.evaluate(() => window.__OSSI_TEST__?.getExcluded() ?? []);
  expect(excludedAfterFail).toEqual([]);

  await page.getByRole("button", { name: "Refresh plan" }).click();
  await expect(page.locator("[role='alert']")).toHaveCount(0);
  await expect(page.locator("button.cta")).toBeEnabled();
});

test("lost IPC reply after commit requires plan refresh before Apply", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&lostSaveReply=1");

  const firstSwitch = page.locator("main.sheet button[role='switch']").first();
  await firstSwitch.click();

  await expect(page.locator("[role='alert']")).toBeVisible();
  await expect(page.locator("button.cta")).toBeDisabled();

  // Engine committed the exclusion even though IPC dropped the reply.
  const excludedInEngine = await page.evaluate(() => window.__OSSI_TEST__?.getExcluded() ?? []);
  expect(excludedInEngine).toHaveLength(1);

  await page.getByRole("button", { name: "Refresh plan" }).click();
  await expect(page.locator("button.cta")).toBeEnabled();
  await expect(page.locator("main.sheet")).toContainText("1 unchecked, remembered for next time");
});

test("Settings Include all saves in one batch and blocks stale plan on refresh failure", async ({ page }) => {
  await openAndScan(page, "scenario=four-deselected");

  await page.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByRole("button", { name: "Include all" })).toBeVisible();

  await page.evaluate(() => {
    if (window.__OSSI_TEST__) window.__OSSI_TEST__.faults.failRefreshOnce = true;
  });
  await page.getByRole("button", { name: "Include all" }).click();
  await expect(page.locator("[role='alert']")).toBeVisible();

  const setExcludedCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "set_excluded"),
  );
  expect(setExcludedCalls).toHaveLength(1);

  // Returning to Optimize must keep Apply blocked until the stale plan is refreshed.
  await page.getByRole("button", { name: "Optimize" }).click();
  await expect(page.locator("button.cta")).toBeDisabled();
  await page.getByRole("button", { name: "Refresh plan" }).click();
  await expect(page.locator("button.cta")).toBeEnabled();
  await expect(page.locator("button.cta")).toHaveText("Apply Optimized");
});

test("plan revision mismatch refuses Apply, refreshes plan, and requires a new click", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered");

  // Mutate engine preferences out-of-band between preview and Apply.
  await page.evaluate(() => {
    window.__OSSI_TEST__?.mutateEngineExcluded(["power.plan.performance"], true);
  });

  await page.locator("button.cta").click();

  // Stays on plan_ready, shows plain-English message, refreshes to 3 changes, does not write.
  await expect(page.locator("[role='alert']")).toContainText(
    "The plan changed before it could be applied. Review the updated plan and try again.",
  );
  await expect(page.locator("main.sheet")).toContainText("1 unchecked, remembered for next time");
  await expect(page.locator("button.cta")).toBeEnabled();

  // Explicit second confirmation applies the refreshed revision and reaches Report.
  await page.locator("button.cta").click();
  await expect(page.locator("main.sheet h1")).toContainText("Optimized");

  const applyCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply"),
  );
  expect(applyCalls).toHaveLength(2);
  const firstRev = (applyCalls[0]?.args as { revision: string }).revision;
  const secondRev = (applyCalls[1]?.args as { revision: string }).revision;
  expect(firstRev).not.toEqual(secondRev);
});

test("double-clicking Apply only sends one apply command", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&delayApplyMs=150");

  const cta = page.locator("button.cta");
  await cta.dblclick();

  await expect(page.locator("main.sheet h1")).toContainText("Optimized");
  const applyCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply"),
  );
  expect(applyCalls).toHaveLength(1);
});
