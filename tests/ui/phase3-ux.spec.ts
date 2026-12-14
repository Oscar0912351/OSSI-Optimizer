import { expect, test, type Page } from "@playwright/test";

async function openHarness(page: Page, query = "") {
  await page.goto(`/tests/ui/harness.html${query ? `?${query}` : ""}`);
}

test("the title bar keeps long account names clear of the tabs and window controls", async ({ page }) => {
  await openHarness(page, "handle=long_account_name_for_testing");
  const account = page.locator(".acct");
  await expect(account).toContainText("@long_account_name_for_testing");
  await page.evaluate(() => document.fonts.ready);
  for (const width of [1120, 1000, 900, 1141, 1440]) {
    await page.setViewportSize({ width, height: 600 });
    const bounds = await page.locator(".bar").evaluate((bar) => {
      const rect = (selector: string) => bar.querySelector(selector)!.getBoundingClientRect();
      const nav = rect(".nav");
      return {
        leftGap: nav.left - rect(".brand").right,
        rightGap: rect(".acct").left - nav.right,
        controlsGap: rect(".wcs").left - rect(".acct").right,
        rightEdge: rect(".wcs").right,
        center: nav.left + nav.width / 2,
      };
    });
    expect(bounds.leftGap).toBeGreaterThanOrEqual(20);
    expect(bounds.rightGap).toBeGreaterThanOrEqual(20);
    expect(bounds.controlsGap).toBeGreaterThanOrEqual(8);
    expect(bounds.rightEdge).toBe(width);
    if (width === 1440) expect(bounds.center).toBeCloseTo(width / 2, 0);
  }
  await page.setViewportSize({ width: 900, height: 600 });
  await page.getByRole("navigation").getByRole("button", { name: "Settings" }).click();
  await account.click();
  await expect(page.getByRole("menu")).toContainText("@long_account_name_for_testing");
});

async function scan(page: Page) {
  await page.getByRole("button", { name: /Scan this PC/i }).click();
  await expect(page.getByRole("radiogroup")).toBeVisible();
}

/**
 * Computes WCAG 2.1 contrast ratio for every visible enabled text element on screen,
 * alpha-compositing foreground and background colors over the real ancestor stack
 * (starting from `--bg: #08080a` and including glass/flag/dialog layers).
 */
async function checkCompositedContrast(page: Page) {
  return page.evaluate(() => {
    const parseColor = (str: string): [number, number, number, number] => {
      const m = str.match(/rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,/\s]+([\d.]+))?\s*\)/);
      if (!m) return [0, 0, 0, 0];
      return [Number(m[1]), Number(m[2]), Number(m[3]), m[4] === undefined ? 1 : Number(m[4])];
    };
    const composite = (
      fg: [number, number, number, number],
      bg: [number, number, number],
    ): [number, number, number] => {
      const a = fg[3];
      return [fg[0] * a + bg[0] * (1 - a), fg[1] * a + bg[1] * (1 - a), fg[2] * a + bg[2] * (1 - a)];
    };
    const luminance = ([r, g, b]: [number, number, number]) => {
      const lin = (c: number) => {
        const s = c / 255;
        return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
      };
      return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
    };
    const ratio = (c1: [number, number, number], c2: [number, number, number]) => {
      const l1 = luminance(c1);
      const l2 = luminance(c2);
      return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
    };

    const failures: { text: string; tag: string; ratio: number; required: number }[] = [];
    const elements = [...document.querySelectorAll<HTMLElement>("h1, h2, h3, p, span, b, button, th, td, dt, dd, li, small, em")];

    for (const el of elements) {
      // Skip disabled controls (exempt under WCAG 1.4.3) and hidden/decorative nodes.
      if (el.closest("[aria-hidden='true'], [inert], .sr, .swap .mini:not(:focus-visible)")) continue;
      if (el.closest("button:disabled")) continue;
      const directText = [...el.childNodes]
        .filter((n) => n.nodeType === Node.TEXT_NODE)
        .map((n) => n.textContent?.trim() ?? "")
        .join(" ")
        .trim();
      if (!directText) continue;

      const style = getComputedStyle(el);
      if (style.visibility === "hidden" || style.display === "none" || Number(style.opacity) < 0.9) continue;
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 || rect.height === 0) continue;

      // Walk ancestors from root down to el to composite opaque background layers.
      const chain: HTMLElement[] = [];
      for (let cur: HTMLElement | null = el; cur; cur = cur.parentElement) chain.unshift(cur);
      let bg: [number, number, number] = [8, 8, 10]; // --bg
      for (const node of chain) {
        const ns = getComputedStyle(node);
        const bgc = parseColor(ns.backgroundColor);
        if (bgc[3] > 0) bg = composite(bgc, bg);
        // Approximate top stop of linear-gradient glass/CTA surfaces.
        const img = ns.backgroundImage;
        if (img && img.includes("linear-gradient")) {
          if (node.classList.contains("cta")) {
            bg = [242, 85, 27]; // worst-case bottom stop of ember CTA
          } else if (node.classList.contains("solid")) {
            bg = composite([46, 43, 44, 0.94], bg);
          } else if (node.classList.contains("glass")) {
            bg = composite([255, 255, 255, 0.085], bg);
          }
        }
      }

      const fgRaw = parseColor(style.color);
      const fg = composite(fgRaw, bg);
      const fontSize = parseFloat(style.fontSize);
      const fontWeight = parseFloat(style.fontWeight) || 400;
      const isLarge = fontSize >= 24 || (fontSize >= 18.66 && fontWeight >= 700);
      const required = isLarge ? 3.0 : 4.5;
      const r = ratio(fg, bg);
      if (r < required) {
        failures.push({
          text: directText.slice(0, 50),
          tag: `${el.tagName.toLowerCase()}.${el.className}`,
          ratio: Number(r.toFixed(2)),
          required,
        });
      }
    }

    return failures;
  });
}

test("Task 10: counts 1 setting per tweak across plan, confirm, and report while showing target count separately", async ({ page }) => {
  await openHarness(page, "scenario=four-offered");
  await scan(page);

  // Switch to All in: 4 optimized tweaks + 1 startup tweak (2 startup targets) = 5 settings, 6 targets.
  await page.getByRole("radio", { name: "All in" }).click();
  await expect(page.locator(".dial .n")).toHaveText("5");
  await expect(page.locator(".dial .u")).toHaveText("settings");
  await expect(page.locator(".facts")).toContainText("6 targets");
  await expect(page.locator(".grp", { hasText: "Comfort & cleanup" })).toContainText("1 · 2 targets");

  // ConfirmAllIn shows both 5 settings and (6 targets).
  await page.getByRole("button", { name: "Review All in" }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toContainText("5 settings (6 targets).");

  // Apply All in -> Report keeps the same unit (5 settings) and marks multi-target row.
  await dialog.getByRole("button", { name: "Apply All in" }).click();
  await expect(page.locator(".dial .n")).toHaveText("5");
  await expect(page.locator(".dial .u")).toHaveText("of 5 settings verified");
  await expect(page.locator(".sh p")).toContainText(/5 settings verified on Jan 15, 2026/);
  await expect(page.locator(".row", { hasText: "Startup apps" })).toContainText("2 targets");
});

test("Task 10: waiting screen clearly separates verified settings from waiting settings", async ({ page }) => {
  await openHarness(page, "start=waiting");
  await expect(page.getByRole("heading", { name: "Restart to finish." })).toBeVisible();
  await expect(page.locator(".dial .n")).toHaveText("2");
  await expect(page.locator(".dial .u")).toHaveText("of 3 settings verified");
  await expect(page.locator(".sh p")).toHaveText("2 of 3 settings verified · 1 waiting.");
});

test("Task 11: processes & services deltas render as neutral Observed, never Better or Worse", async ({ page }) => {
  await openHarness(page, "scenario=four-offered&measure=1");
  await scan(page);
  await page.getByRole("button", { name: /Apply Optimized/i }).click();

  await expect(page.locator(".mt")).toBeVisible();
  const procRow = page.locator(".mt tbody tr", { hasText: "Running processes" });
  await expect(procRow).toContainText("Observed");
  await expect(procRow.locator(".good, .bad")).toHaveCount(0);

  const svcRow = page.locator(".mt tbody tr", { hasText: "Running services" });
  await expect(svcRow).toContainText("Observed");
  await expect(svcRow.locator(".good, .bad")).toHaveCount(0);

  // Clean run without issues promotes Done as primary CTA.
  await expect(page.locator(".under .cta")).toHaveText("Done");
});

test("Tasks 11 & 12: historical report separates run date from post-run drift/undo, shows invalid-comparison reason before raw numbers, and prioritizes issues above metrics", async ({ page }) => {
  await openHarness(page, "start=history-issues");

  await page.getByRole("button", { name: "History" }).click();
  await expect(page.locator(".flag.info")).toContainText("1 run needs attention or confirmation.");
  await page.getByRole("button", { name: "Open run" }).click();

  // Headline keeps historical date; post-run drift & undo are separate.
  await expect(page.locator(".sh p")).toContainText(/3 of 4 settings verified on Jan 15, 2026/);
  await expect(page.locator(".sh p")).toContainText("1 changed externally since.");
  await expect(page.locator(".sh p")).toContainText("1 undone since.");
  await expect(page.locator(".sh p")).toContainText("1 still tracked.");
  await expect(page.locator(".dial .n")).toHaveText("1");
  await expect(page.locator(".dial .u")).toHaveText("of 4 still tracked");
  await expect(page.locator(".list")).toContainText(/Recorded log from Jan 15, 2026.*not a live check of Windows\./);

  // Issues, restore point warning and View issues CTA come BEFORE Measured impact.
  await expect(page.locator(".under .cta")).toContainText("View issues");
  const issuesY = await page.locator("#report-issues").evaluate((el) => el.getBoundingClientRect().top);
  const measuredY = await page.locator(".grp", { hasText: "Measured impact" }).evaluate((el) => el.getBoundingClientRect().top);
  expect(issuesY).toBeLessThan(measuredY);

  // Invalid comparison shows reason first and hides raw table behind explicit toggle.
  const invalidBanner = page.locator("[data-comparison-invalid='true']");
  await expect(invalidBanner).toContainText("Idle comparison could not be rated");
  await expect(invalidBanner).toContainText("Input was detected during a measurement, so nothing is rated.");
  await expect(page.locator(".mt")).toHaveCount(0);

  await invalidBanner.getByRole("button", { name: "Show raw measurements" }).click();
  await expect(page.locator(".mt")).toBeVisible();
});

test("Task 12: single-item undo explains future-plan exclusion and offers Keep in plans and Open Settings", async ({ page }) => {
  await openHarness(page, "scenario=four-offered");
  await scan(page);
  await page.getByRole("button", { name: /Apply Optimized/i }).click();

  const undoBtn = page.getByRole("button", { name: "Undo Game Mode (excludes it from future plans)" });
  await undoBtn.focus();
  await undoBtn.click();

  // Toast explains exclusion and offers one-click Keep in plans.
  const toast = page.locator(".toast");
  await expect(toast).toContainText("Game Mode restored and excluded from future plans");
  await expect(toast.getByRole("button", { name: "Keep in plans" })).toBeVisible();

  // Undone group in report explains persistence and links directly to Settings.
  await expect(page.locator(".list")).toContainText("Undone settings stay unchecked in future plans. Manage deselected settings anytime in Settings.");
  await page.getByRole("button", { name: "Open Settings" }).click();
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
});

test("Task 12: This PC shows compact snapshot timestamp, relative age, and unknown field count", async ({ page }) => {
  await openHarness(page, "scenario=four-offered&unknownPc=1");
  await scan(page);
  await page.getByRole("button", { name: "This PC" }).click();

  await expect(page.locator(".under")).toContainText(/Snapshot from Jan 15, 2026.* \(.+\) · read in 1\.4 s · nothing was changed\./);
  await expect(page.locator(".under")).toContainText("3 fields could not be read during the last scan.");
});

for (const size of [
  { width: 900, height: 600 },
  { width: 1120, height: 720 },
]) {
  test(`Task 13: ConfirmAllIn traps Tab/Shift+Tab and returns focus to Review All in on Escape at ${size.width}x${size.height}`, async ({ page }) => {
    await page.setViewportSize(size);
    await openHarness(page, "scenario=four-offered");
    await scan(page);

    await page.getByRole("radio", { name: "All in" }).click();
    const trigger = page.getByRole("button", { name: "Review All in" });
    await trigger.focus();
    await page.keyboard.press("Enter");

    const dialog = page.getByRole("alertdialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();

    // Tab forward & backward stay strictly inside the dialog.
    for (let i = 0; i < 6; i++) {
      await page.keyboard.press("Tab");
      const inside = await dialog.evaluate((el) => el.contains(document.activeElement));
      expect(inside).toBe(true);
    }
    for (let i = 0; i < 4; i++) {
      await page.keyboard.press("Shift+Tab");
      const inside = await dialog.evaluate((el) => el.contains(document.activeElement));
      expect(inside).toBe(true);
    }

    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(trigger).toBeFocused();
  });
}

test("Task 13: composited text contrast passes WCAG AA across Plans, ConfirmAllIn, Report, History, This PC and Startup at 900x600", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });

  // 1. Plans + ConfirmAllIn
  await openHarness(page, "scenario=four-offered");
  await scan(page);
  expect(await checkCompositedContrast(page)).toEqual([]);

  // Check zero outer overflow at 900x600.
  const plansOverflow = await page.evaluate(() => ({
    x: document.documentElement.scrollWidth > window.innerWidth,
    y: document.documentElement.scrollHeight > window.innerHeight,
  }));
  expect(plansOverflow).toEqual({ x: false, y: false });

  await page.getByRole("radio", { name: "All in" }).click();
  await page.getByRole("button", { name: "Review All in" }).click();
  expect(await checkCompositedContrast(page)).toEqual([]);
  await page.keyboard.press("Escape");

  // 2. This PC
  await page.getByRole("button", { name: "This PC" }).click();
  expect(await checkCompositedContrast(page)).toEqual([]);

  // 3. History + Issue Report
  await openHarness(page, "start=history-issues");
  await page.getByRole("button", { name: "History" }).click();
  expect(await checkCompositedContrast(page)).toEqual([]);

  await page.getByRole("button", { name: "Open run" }).click();
  expect(await checkCompositedContrast(page)).toEqual([]);

  // Verify ConfirmUndo focus return as well.
  const undoRun = page.getByRole("button", { name: "Undo this run" });
  await undoRun.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("alertdialog")).toBeVisible();
  expect(await checkCompositedContrast(page)).toEqual([]);
  await page.keyboard.press("Escape");
  await expect(undoRun).toBeFocused();

  const reportOverflow = await page.evaluate(() => ({
    x: document.documentElement.scrollWidth > window.innerWidth,
    y: document.documentElement.scrollHeight > window.innerHeight,
  }));
  expect(reportOverflow).toEqual({ x: false, y: false });

  // 4. Startup, with one app open and one turned off despite All in keeping it
  await openHarness(page);
  await page.getByRole("button", { name: "Startup" }).click();
  await page.getByRole("button", { name: "Chat App", exact: true }).click();
  await page.locator(".sheet .row").filter({ hasText: "Device Tray" }).getByRole("switch").click();
  await expect(page.getByText("Device Tray no longer starts with Windows")).toBeVisible();
  expect(await checkCompositedContrast(page)).toEqual([]);
});
