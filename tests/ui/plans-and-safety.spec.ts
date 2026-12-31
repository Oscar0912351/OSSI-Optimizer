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
  await expect(page.locator("main.sheet")).toContainText("Do it yourself");
  await expect(page.locator("main.sheet")).toContainText("Primary Display runs at 120 Hz but supports 144 Hz");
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

test("E3: scan shows plan immediately without calling measure, even when measure is on", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&measure=1");

  const measureCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "measure" || c.cmd === "measure_after"),
  );
  expect(measureCalls).toHaveLength(0);
  await expect(page.getByRole("switch", { name: "Compare idle before & after (30 s)" })).toHaveAttribute("aria-checked", "true");
});

test("E3: zero selected changes or measure off never calls any sampler", async ({ page }) => {
  await openAndScan(page, "scenario=mixed-8-plus-1&measure=1");
  await expect(page.getByRole("switch", { name: "Compare idle before & after (30 s)" })).toHaveCount(0);
  await expect(page.locator("button.cta")).toBeDisabled();
  let samplerCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "measure" || c.cmd === "measure_after"),
  );
  expect(samplerCalls).toHaveLength(0);

  await openAndScan(page, "scenario=four-offered&measure=0");
  await page.locator("button.cta").click();
  await expect(page.locator("main.sheet")).toContainText("Not measured.");

  samplerCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "measure" || c.cmd === "measure_after"),
  );
  expect(samplerCalls).toHaveLength(0);

  const applyArgs = await page.evaluate(
    () => (window.__OSSI_TEST__?.calls ?? []).find((c) => c.cmd === "apply")?.args as { withMeasurement: boolean } | undefined,
  );
  expect(applyArgs?.withMeasurement).toBe(false);
});

test("E3: applying with measure enabled binds before and after to the same revision and run", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&measure=1");
  await page.locator("button.cta").click();

  await expect(page.locator("main.sheet")).toContainText("Measured impact");
  await expect(page.locator("main.sheet")).toContainText("Idle CPU");

  const trace = await page.evaluate(() => ({
    measure: (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "measure"),
    apply: (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply"),
    after: (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "measure_after"),
    run: window.__OSSI_TEST__?.getLastRun(),
  }));

  expect(trace.measure).toHaveLength(1);
  expect(trace.apply).toHaveLength(1);
  expect(trace.after).toHaveLength(1);
  const measureRev = (trace.measure[0]?.args as { revision: string }).revision;
  const applyArgs = trace.apply[0]?.args as { revision: string; withMeasurement: boolean };
  expect(measureRev).toBe(applyArgs.revision);
  expect(applyArgs.withMeasurement).toBe(true);
  expect((trace.after[0]?.args as { run: string }).run).toBe(trace.run?.id);
  expect(trace.run?.measurements.before?.status).toBe("ok");
  expect(trace.run?.measurements.after?.status).toBe("ok");
});

test("E3: cancelled before-measurement never auto-applies and lets user go back or apply without measurement", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&measure=1&measureMode=cancelled");
  await page.locator("button.cta").click();

  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "Measurement stopped");
  await expect(page.locator(".under")).toContainText("No settings were changed yet.");
  let applyCount = await page.evaluate(() => (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply").length);
  expect(applyCount).toBe(0);

  await page.getByRole("button", { name: "Back to plan" }).click();
  await expect(page.getByRole("radiogroup", { name: "Plan" })).toBeVisible();
  applyCount = await page.evaluate(() => (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply").length);
  expect(applyCount).toBe(0);

  await page.locator("button.cta").click();
  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "Measurement stopped");
  await page.getByRole("button", { name: "Apply without measurement" }).click();
  await expect(page.locator("main.sheet")).toContainText("Not measured.");

  const applyArgs = await page.evaluate(
    () => (window.__OSSI_TEST__?.calls ?? []).find((c) => c.cmd === "apply")?.args as { withMeasurement: boolean } | undefined,
  );
  expect(applyArgs?.withMeasurement).toBe(false);
});

test("E3: disturbed baseline explains sample counts, does not auto-apply, and supports retry or selection change", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&measure=1&measureMode=disturbed");
  await page.locator("button.cta").click();

  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "Baseline was disturbed");
  await expect(page.locator(".under")).toContainText("22 of 30 samples");
  const applyCount = await page.evaluate(() => (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply").length);
  expect(applyCount).toBe(0);

  // Return to plan, change a selection so revision updates, then measure cleanly and apply.
  await page.getByRole("button", { name: "Back to plan" }).click();
  await page.locator("main.sheet button[role='switch']").first().click();
  await expect(page.locator("main.sheet")).toContainText("1 unchecked, remembered for next time");

  await page.evaluate(() => {
    if (window.__OSSI_TEST__) window.__OSSI_TEST__.faults.measureMode = "ok";
  });
  await page.locator("button.cta").click();
  await expect(page.locator("main.sheet")).toContainText("Measured impact");

  const measureCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "measure"),
  );
  const applyCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply"),
  );
  expect(measureCalls).toHaveLength(2);
  expect(applyCalls).toHaveLength(1);
  const firstRev = (measureCalls[0]?.args as { revision: string }).revision;
  const secondRev = (measureCalls[1]?.args as { revision: string }).revision;
  expect(firstRev).not.toBe(secondRev);
  expect((applyCalls[0]?.args as { revision: string }).revision).toBe(secondRev);
});

test("E3: failed before-measurement never auto-applies and allows continuing without measurement", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&measure=1&measureMode=fail");
  await page.locator("button.cta").click();

  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "Measurement could not finish");
  await expect(page.locator(".under")).toContainText("simulated sampler failure");
  const applyBefore = await page.evaluate(() => (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply").length);
  expect(applyBefore).toBe(0);

  await page.getByRole("button", { name: "Apply without measurement" }).click();
  await expect(page.locator("main.sheet")).toContainText("Not measured.");
});

test("E3: error during after-measurement keeps applied run and opens report without a second Apply", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&measure=1&failAfterOnce=1");
  await page.locator("button.cta").click();

  await expect(page.locator(".dial")).toHaveAttribute("aria-label", "After measurement could not finish");
  await expect(page.locator(".under")).toContainText("Your changes have already been applied and saved.");
  await expect(page.locator(".under")).not.toContainText("Nothing was changed");

  await page.getByRole("button", { name: "View report" }).click();
  await expect(page.locator("main.sheet h1")).toContainText("Optimized");

  const applyCalls = await page.evaluate(() =>
    (window.__OSSI_TEST__?.calls ?? []).filter((c) => c.cmd === "apply"),
  );
  expect(applyCalls).toHaveLength(1);
});

test("E3: plan screen with measurement toggle fits 900x600 without outer overflow", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await openAndScan(page, "scenario=four-offered&measure=1");

  const overflow = await page.evaluate(() => {
    const win = document.querySelector(".win");
    const cta = document.querySelector(".under button.cta");
    if (!win || !cta) return { ok: false, reason: "missing elements" };
    const winRect = win.getBoundingClientRect();
    const ctaRect = cta.getBoundingClientRect();
    return {
      ok: win.scrollWidth <= win.clientWidth && win.scrollHeight <= win.clientHeight && ctaRect.bottom <= winRect.bottom,
      ctaBottom: ctaRect.bottom,
      winBottom: winRect.bottom,
    };
  });
  expect(overflow.ok).toBe(true);
});

test("privacy has its own group and the new change types read in plain words", async ({ page }) => {
  await openAndScan(page, "scenario=catalog-review");

  const sheet = page.locator("main.sheet");
  await expect(sheet).toContainText("Privacy & noise");
  await expect(sheet).toContainText("not counted as performance gains");
  await expect(page.locator(".row", { hasText: "Advertising ID off" })).toBeVisible();

  await page.getByRole("button", { name: /Highest refresh rate/ }).click();
  const display = page.locator("dl.more");
  await expect(display).toContainText("Below the highest refresh rate");
  await expect(display).toContainText("Display · Test Monitor");
  await page.getByRole("button", { name: /Highest refresh rate/ }).click();

  await page.getByRole("button", { name: /Advertising ID off/ }).click();
  await expect(page.locator("dl.more")).toContainText("Not a performance change");
  await page.getByRole("button", { name: /Advertising ID off/ }).click();

  await page.getByRole("radio", { name: /All in/ }).click();
  await page.getByRole("button", { name: /Search indexing off/ }).click();
  const service = page.locator("dl.more");
  await expect(service).toContainText("Starts with Windows");
  await expect(service).toContainText("Turned off");
  await expect(service).toContainText("Windows service · WSearch");
});

test("a busy engine leaves the screen as it was and says so", async ({ page }) => {
  const busy = (cmd: "scan" | "measure" | "apply") => page.evaluate((c) => (window.__OSSI_TEST__!.faults.busyOnce = c), cmd);
  const notice = page.getByText("Another task is still running. Wait for it to finish.");
  const failed = page.getByText("Something went wrong");

  await page.goto("/tests/ui/harness.html?scenario=four-offered");
  const scanButton = page.getByRole("button", { name: "Scan this PC" });
  await expect(scanButton).toBeVisible();
  await busy("scan");
  await scanButton.click();
  await expect(notice).toBeVisible();
  await expect(scanButton).toBeVisible();
  await expect(failed).toHaveCount(0);

  await scanButton.click();
  const plan = page.getByRole("radiogroup", { name: "Plan" });
  await expect(plan).toBeVisible();
  for (const cmd of ["scan", "apply"] as const) {
    await busy(cmd);
    await page.getByRole("button", { name: cmd === "scan" ? "Scan again" : "Apply Optimized" }).click();
    await expect(notice.last()).toBeVisible();
    await expect(plan).toBeVisible();
    await expect(page.locator("button.cta")).toBeEnabled();
    await expect(failed).toHaveCount(0);
  }
});

test("a busy engine at the before measurement goes back to the plan", async ({ page }) => {
  await openAndScan(page, "scenario=four-offered&measure=1");
  await page.evaluate(() => (window.__OSSI_TEST__!.faults.busyOnce = "measure"));
  await page.getByRole("button", { name: "Apply Optimized" }).click();
  await expect(page.getByText("Another task is still running. Wait for it to finish.")).toBeVisible();
  await expect(page.getByRole("radiogroup", { name: "Plan" })).toBeVisible();
});
