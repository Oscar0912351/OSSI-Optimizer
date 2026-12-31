import { expect, test } from "@playwright/test";

test("Extreme: Hard takes Mild's place, asks first and names the risk", async ({ page }) => {
  await page.goto("/tests/ui/harness.html?scenario=four-offered");
  await page.getByRole("button", { name: /scan/i }).first().click();
  await page.getByRole("radio", { name: "Extreme" }).click();

  const mild = page.getByRole("switch", { name: "Mild GPU overclock" });
  const hard = page.getByRole("switch", { name: "Hard GPU overclock" });
  await expect(mild).toBeChecked();
  await expect(hard).not.toBeChecked();
  // What is off by default was never unchecked by the user.
  await expect(page.getByText(/remembered for next time/)).toHaveCount(0);

  await hard.click();
  await expect(hard).toBeChecked();
  await expect(mild).not.toBeChecked();
  await expect(mild).toBeDisabled();
  await expect(page.getByText("Off because Hard GPU overclock is on.")).toBeVisible();

  await page.getByRole("button", { name: "Review Extreme" }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog.getByText(/at your own risk/)).toBeVisible();
  await expect(dialog.getByText(/turns it off and leaves it off/)).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Apply Extreme" })).toBeEnabled();
});
