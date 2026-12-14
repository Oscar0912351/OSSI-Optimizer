import { expect, test, type Page } from "@playwright/test";

async function openStartup(page: Page, query = "") {
  await page.goto(`/tests/ui/harness.html${query ? `?${query}` : ""}`);
  await page.getByRole("button", { name: "Startup" }).click();
  await expect(page.getByRole("heading", { name: "Startup apps" })).toBeVisible();
}

const calls = (page: Page, cmd: string) => page.evaluate((c) => window.__OSSI_TEST__!.calls.filter((call) => call.cmd === c).map((call) => call.args), cmd);

const row = (page: Page, name: string) => page.locator(".sheet .row").filter({ has: page.getByRole("button", { name, exact: true }) });

test("the tab lists every startup app with its impact, highest first", async ({ page }) => {
  await openStartup(page);
  await expect(page.getByRole("heading", { name: /Starts with Windows/ })).toContainText("4");
  await expect(page.getByRole("heading", { name: /Turned off/ })).toContainText("1");
  const names = await page.locator(".sheet .row > button.t").allTextContents();
  expect(names.slice(0, 2)).toEqual(["Chat App", "Device Tray"]);
  await expect(row(page, "Chat App")).toContainText("High impact");
  await expect(row(page, "Chat App")).toContainText("4.2 s CPU · 90 MB read · 310 MB now");
  await expect(row(page, "Notes")).toContainText("Not measured");
  await expect(page.locator(".dial")).toContainText("of 5 start with Windows");
  await expect(page.locator(".facts")).toContainText("1 with high impact");
});

test("a switch writes, and the row changes only once Windows confirms", async ({ page }) => {
  await openStartup(page);
  const sw = row(page, "Chat App").getByRole("switch");
  await expect(sw).toHaveAttribute("aria-checked", "true");
  await sw.click();
  await expect(page.getByText("Chat App no longer starts with Windows")).toBeVisible();
  expect(await calls(page, "autostart_set")).toEqual([{ id: "run-user:Chat", enabled: false }]);
  await expect(row(page, "Chat App").getByRole("switch")).toHaveAttribute("aria-checked", "false");
  await expect(page.getByRole("heading", { name: /Turned off/ })).toContainText("2");
});

test("a failed switch says so and leaves the app as it was", async ({ page }) => {
  await openStartup(page, "failAutostartSet=1");
  await row(page, "Chat App").getByRole("switch").click();
  await expect(page.getByText("Chat App could not be changed. Nothing was changed.")).toBeVisible();
  await expect(row(page, "Chat App").getByRole("switch")).toHaveAttribute("aria-checked", "true");
});

test("an app All in keeps shows the price once it is turned off, and policy locks the switch", async ({ page }) => {
  await openStartup(page);
  await row(page, "Device Tray").getByRole("button", { name: "Device Tray" }).click();
  await expect(row(page, "Device Tray").locator(".more")).toContainText("Belongs to a device driver");
  await row(page, "Device Tray").getByRole("switch").click();
  await expect(row(page, "Device Tray").locator(".b")).toHaveText(/Belongs to a device driver/);
  await expect(row(page, "Managed Agent")).toContainText("Set by policy");
  await expect(row(page, "Managed Agent").getByRole("switch")).toBeDisabled();
});

test("an old record says why, and Start recording starts the service", async ({ page }) => {
  await openStartup(page);
  const flag = page.locator(".sheet .flag.info");
  await expect(flag).toContainText("Windows last recorded a sign-in on Sep 22, 2026");
  await expect(flag).toContainText("Diagnostic Policy Service");
  await flag.getByRole("button", { name: "Start recording" }).click();
  await expect(page.getByText("Windows records your next sign-in.")).toBeVisible();
  expect(await calls(page, "autostart_start_recording")).toHaveLength(1);
  await expect(flag).toContainText("Numbers are from then");
  await expect(flag.getByRole("button", { name: "Start recording" })).toHaveCount(0);
});

test("a fresh record shows no notice", async ({ page }) => {
  await openStartup(page, "autostart=fresh");
  await expect(page.locator(".sheet .flag")).toHaveCount(0);
});

test("no startup apps and a failed read are calm states", async ({ page }) => {
  await page.goto("/tests/ui/harness.html?autostart=empty");
  await page.keyboard.press("Control+2");
  await expect(page.locator(".dial")).toContainText("No startup apps");
  await expect(page.getByRole("button", { name: "Refresh" })).toBeVisible();

  await page.goto("/tests/ui/harness.html?autostart=error");
  await page.keyboard.press("Control+2");
  await expect(page.getByText(/runs as another administrator/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Retry" })).toBeVisible();
});

test("Ctrl+1 to 7 follow the tab order", async ({ page }) => {
  await page.goto("/tests/ui/harness.html");
  await page.keyboard.press("Control+2");
  await expect(page.getByRole("heading", { name: "Startup apps" })).toBeVisible();
  await page.keyboard.press("Control+3");
  await expect(page.getByRole("button", { name: "Cleanup", exact: true })).toHaveAttribute("aria-current", "page");
  await page.keyboard.press("Control+4");
  await expect(page.getByRole("heading", { name: "Restore points" })).toBeVisible();
  await page.keyboard.press("Control+5");
  await expect(page.getByRole("button", { name: "History" })).toHaveAttribute("aria-current", "page");
  await page.keyboard.press("Control+7");
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
});

test("the tab fits the smallest window and the tabs do not touch the account", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await openStartup(page);
  const nav = await page.locator(".nav").boundingBox();
  const account = await page.locator(".acct-box").boundingBox();
  const sheet = await page.locator(".sheet").boundingBox();
  expect(nav && account && nav.x + nav.width <= account.x + 1).toBe(true);
  expect(sheet && sheet.x + sheet.width <= 900 && sheet.y + sheet.height <= 600).toBe(true);
});
