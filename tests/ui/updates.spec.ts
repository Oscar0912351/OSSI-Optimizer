import { expect, test } from "@playwright/test";

const harness = "/tests/ui/harness.html";

for (const width of [900, 1000, 1120]) {
  test(`update does not cover navigation or restart from notes at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 600 });
    await page.goto(`${harness}?update=ready`);
    await expect(page.locator(".update-dot")).toBeVisible();
    const nav = page.locator(".nav");
    expect(await nav.evaluate((el) => el.getBoundingClientRect().right <= document.querySelector(".bar-r")!.getBoundingClientRect().left)).toBe(true);
    await nav.getByText("Settings").click();
    const restart = page.getByRole("button", { name: "Restart to update" });
    await expect(restart).toBeInViewport();
    await page.getByRole("button", { name: "What's new" }).click();
    await expect(page.getByRole("dialog")).toContainText("Example release note.");
    await page.keyboard.press("Control+1");
    await page.keyboard.press("Escape");
    await expect(restart).toBeVisible();
    expect(await page.evaluate(() => window.__OSSI_TEST__?.calls.some((c) => c.cmd === "update_install"))).toBe(false);
    await restart.click();
    await expect(page.getByText(/A run still waits/)).toBeVisible();
    expect(await page.evaluate(() => window.__OSSI_TEST__?.calls.filter((c) => c.cmd === "update_install").map((c) => c.args))).toEqual([{ buildId: 1765010000 }]);
  });
}

test("filtering release notes updates the dial and hides unrelated builds", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto(`${harness}?update=ready`);
  await page.locator(".nav").getByText("Settings").click();
  await page.getByRole("button", { name: "What's new" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("group", { name: "3 changes" })).toBeVisible();
  await expect(dialog.getByRole("listitem")).toHaveCount(3);
  await dialog.getByRole("radio", { name: /New/ }).click();
  await expect(dialog.getByRole("group", { name: "1 change" })).toBeVisible();
  await expect(dialog.getByRole("listitem")).toHaveText(["New feature."]);
  await page.keyboard.press("ArrowRight");
  await expect(dialog.getByRole("listitem")).toHaveText(["Improved experience."]);
  await page.keyboard.press("Shift+Tab");
  await expect(dialog.getByRole("button", { name: "Done" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(dialog.getByRole("radio", { name: /Improved/ })).toBeFocused();
  await dialog.getByRole("radio", { name: /All/ }).click();
  await expect(dialog.getByRole("listitem").first()).toHaveText("Example release note.");
  await expect(dialog.getByRole("button", { name: "Done" })).toBeInViewport();
});

test("no public manifest is neutral and a manual check refreshes it", async ({ page }) => {
  await page.goto(`${harness}?update=no_release`);
  await page.locator(".nav").getByText("Settings").click();
  await expect(page.getByText(/No public update information/)).toBeVisible();
  await page.getByText("Check now").click();
  await expect(page.getByText(/Optimizer is up to date/)).toBeVisible();
});

test("download progress stays in Settings and waiting runs cannot install", async ({ page }) => {
  await page.goto(`${harness}?start=waiting&update=failed`);
  await page.locator(".nav").getByText("Settings").click();
  await expect(page.getByText(/reach GitHub/)).toBeVisible();
  await page.getByText("Retry", { exact: true }).click();
  await expect(page.getByText(/Optimizer is up to date/)).toBeVisible();
  await page.evaluate(() => window.__OSSI_TEST__?.download(52));
  await expect(page.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "52");
  await page.evaluate(() => window.__OSSI_TEST__?.download(100));
  await expect(page.getByRole("button", { name: "Restart to update" })).toBeDisabled();
  await page.getByText("What's new").click();
  await expect(page.getByRole("dialog")).not.toContainText("Restart to update");
});

test("installed notes never cover welcome and are only dismissed after reading", async ({ page }) => {
  await page.goto(`${harness}?notes&welcome`);
  await page.getByRole("button", { name: "Continue as guest" }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.locator(".nav").getByText("Settings").click();
  await page.getByText("What's new").click();
  await expect(page.getByRole("dialog")).toContainText("latest update");
  await page.getByRole("button", { name: "Done" }).click();
  await expect(page.getByText("Update installed")).toHaveCount(0);
  expect(await page.evaluate(() => window.__OSSI_TEST__?.calls.filter((c) => c.cmd === "update_whats_new_dismiss").length)).toBe(1);
});
