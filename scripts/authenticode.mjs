// Inspects Windows Authenticode signatures using PowerShell's
// Get-AuthenticodeSignature. Paths are passed via environment variables so
// special characters never reach shell parsing.

import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";

const PS_SCRIPT = [
  "$sig = Get-AuthenticodeSignature -LiteralPath $env:OSSI_SIG_TARGET",
  "$out = [ordered]@{",
  "  status = [string]$sig.Status",
  "  message = [string]$sig.StatusMessage",
  "  subject = if ($sig.SignerCertificate) { [string]$sig.SignerCertificate.Subject } else { $null }",
  "}",
  "$out | ConvertTo-Json -Compress",
].join("\n");

/**
 * Checks the Authenticode signature of a Windows binary.
 * Returns `{ status, valid, subject, message }` without throwing on unsigned files.
 */
export function inspectAuthenticode(filePath) {
  if (!existsSync(filePath)) {
    return { status: "Missing", valid: false, subject: null, message: `${filePath} does not exist` };
  }
  const res = spawnSync(
    "powershell.exe",
    ["-NoProfile", "-NonInteractive", "-Command", PS_SCRIPT],
    {
      encoding: "utf8",
      env: { ...process.env, OSSI_SIG_TARGET: filePath },
      windowsHide: true,
    },
  );
  if (res.error || res.status !== 0) {
    const detail = res.error?.message ?? res.stderr?.trim() ?? `exit ${res.status}`;
    return { status: "CheckFailed", valid: false, subject: null, message: detail };
  }
  try {
    const parsed = JSON.parse(res.stdout.trim());
    const status = String(parsed.status || "Unknown");
    return {
      status,
      valid: status === "Valid",
      subject: parsed.subject || null,
      message: String(parsed.message || ""),
    };
  } catch (err) {
    return { status: "ParseError", valid: false, subject: null, message: err.message };
  }
}
