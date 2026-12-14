import { expect, test, type Page } from "@playwright/test";

async function openRestore(page: Page, query = "") {
  await page.goto(`/tests/ui/harness.html${query ? `?${query}` : ""}`);
  await page.getByRole("button", { name: "Restore", exact: true }).click();
}

const calls = (page: Page, cmd: string) => page.evaluate((c) => window.__OSSI_TEST__!.calls.filter((call) => call.cmd === c).map((call) => call.args), cmd);

const row = (page: Page, name: string) => page.locator(".sheet .row").filter({ has: page.getByRole("button", { name, exact: true }) });

test("the tab lists Windows' restore points, newest first, with protection and space", async ({ page }) => {
  await openRestore(page);
  await expect(page.getByRole("heading", { name: "Restore points" })).toBeVisible();
  const names = await page.locator(".sheet .row > button.t").allTextContents();
  expect(names).toEqual(["OSSI Optimizer · All in", "Windows Update", "Scheduled Checkpoint"]);
  await expect(row(page, "OSSI Optimizer · All in")).toContainText("OSSI Optimizer");
  await expect(row(page, "Windows Update")).toContainText("Windows Update");
  await expect(page.locator(".facts")).toContainText("Protection on for C:");
  await expect(page.locator(".facts")).toContainText("3.0 GB of 20.0 GB used");
  await expect(page.locator(".dial")).toContainText("restore points");
});

test("Create asks for a name and shows the point once Windows has it", async ({ page }) => {
  await openRestore(page);
  await page.getByRole("button", { name: "Create restore point" }).click();
  const dialog = page.getByRole("dialog", { name: "Create restore point" });
  await expect(dialog.getByLabel("Name")).toHaveValue("OSSI Optimizer · Manual");
  await dialog.getByLabel("Name").fill("Before new drivers");
  await dialog.getByRole("button", { name: "Create", exact: true }).click();
  await expect(page.getByText("Restore point created", { exact: true })).toBeVisible();
  expect(await calls(page, "restore_point_create")).toEqual([{ name: "Before new drivers" }]);
  await expect(page.locator(".sheet .row > button.t").first()).toHaveText("Before new drivers");
});

test("an empty name cannot be created", async ({ page }) => {
  await openRestore(page);
  await page.getByRole("button", { name: "Create restore point" }).click();
  const dialog = page.getByRole("dialog", { name: "Create restore point" });
  await dialog.getByLabel("Name").fill("   ");
  await expect(dialog.getByRole("button", { name: "Create", exact: true })).toBeDisabled();
  await expect(dialog).toContainText("Use 1 to 64 characters.");
});

test("within Windows' 24 hours the tab says which point covers now and offers System Protection", async ({ page }) => {
  await openRestore(page, "restoreCreate=reused");
  await page.getByRole("button", { name: "Create restore point" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Create", exact: true }).click();
  const flag = page.locator(".sheet .flag.info");
  await expect(flag).toContainText("Windows already has a restore point from");
  await flag.getByRole("button", { name: "Open System Protection" }).click();
  expect(await calls(page, "open_external")).toEqual([{ target: { target: "system_protection" } }]);
});

test("any point can be deleted after confirming, Windows' own too", async ({ page }) => {
  await openRestore(page);
  await row(page, "Windows Update").getByRole("button", { name: "Windows Update" }).click();
  await row(page, "Windows Update").getByRole("button", { name: "Delete…" }).click();
  const dialog = page.getByRole("alertdialog", { name: "Delete restore point?" });
  await expect(dialog).toContainText("This cannot be undone.");
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(page.getByText("Windows Update deleted")).toBeVisible();
  expect(await calls(page, "restore_point_delete")).toEqual([{ sequence: 41 }]);
  await expect(row(page, "Windows Update")).toHaveCount(0);
});

test("an OSSI point opens its run in History", async ({ page }) => {
  await openRestore(page);
  await row(page, "OSSI Optimizer · All in").getByRole("button", { name: "OSSI Optimizer · All in" }).click();
  await row(page, "OSSI Optimizer · All in").getByRole("button", { name: "Open in History" }).click();
  await expect(page.getByRole("button", { name: "History", exact: true })).toHaveAttribute("aria-current", "page");
});

test("protection off says so, offers System Protection and cannot create", async ({ page }) => {
  await openRestore(page, "restore=off");
  await expect(page.locator(".sheet .flag.info")).toContainText("System Protection is off for C:");
  await expect(page.getByRole("button", { name: "Create restore point" })).toBeDisabled();
  await page.getByRole("button", { name: "Open System Restore" }).click();
  expect(await calls(page, "open_external")).toEqual([{ target: { target: "system_restore" } }]);
});

test("no points and a failed read are calm states", async ({ page }) => {
  await openRestore(page, "restore=empty");
  await expect(page.locator(".dial")).toContainText("No restore points");
  await expect(page.getByRole("button", { name: "Create restore point" })).toBeEnabled();

  await openRestore(page, "restore=error");
  await expect(page.getByRole("button", { name: "Retry" })).toBeVisible();
});

test("the tab fits the smallest window and the tabs do not touch the account", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await openRestore(page);
  const nav = await page.locator(".nav").boundingBox();
  const account = await page.locator(".acct-box").boundingBox();
  const sheet = await page.locator(".sheet").boundingBox();
  expect(nav && account && nav.x + nav.width <= account.x + 1).toBe(true);
  expect(sheet && sheet.x + sheet.width <= 900 && sheet.y + sheet.height <= 600).toBe(true);
});
