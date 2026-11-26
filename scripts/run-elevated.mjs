// Runs one command as admin (Windows shows its permission prompt once) and prints what it wrote:
//   node scripts/run-elevated.mjs <cmd> [args…]
// The command runs from the repo root, with %USERPROFILE%\.cargo\bin on PATH and CARGO_BUILD_JOBS=2 (an
// elevated process does not inherit this environment). Its output goes to a log that is printed at the end,
// and this script exits with the command's exit code.
//   --no-elevate (first argument): same wrapper without the prompt, to test the wrapper itself.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), "..");

let args = process.argv.slice(2);
const elevate = args[0] !== "--no-elevate";
if (!elevate) args = args.slice(1);
if (args.length === 0) {
  console.error("usage: node scripts/run-elevated.mjs <cmd> [args…]");
  process.exit(2);
}
// The elevated PATH may not have this node: use the very same one.
if (args[0] === "node") args[0] = process.execPath;

/** One argument for a batch file line: CreateProcess quoting, and `%` doubled so cmd does not expand it. */
function quote(a) {
  let s = a;
  if (s === "" || /[\s"&|<>^()]/.test(s)) {
    s = '"' + s.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/, "$1$1") + '"';
  }
  return s.replace(/%/g, "%%");
}

const stamp = `${Date.now()}-${process.pid}`;
const base = join(tmpdir(), `alphadisk-elevated-${stamp}`);
const cmdFile = `${base}.cmd`;
const logFile = `${base}.log`;
const codeFile = `${base}.code`;

// Batch files must use CRLF: with bare LF cmd.exe drops characters at line starts.
const lines = [
  "@echo off",
  "chcp 65001 >nul",
  `cd /d "${REPO}"`,
  'set "PATH=%USERPROFILE%\\.cargo\\bin;%PATH%"',
  'set "CARGO_BUILD_JOBS=2"',
  `${args.map(quote).join(" ")} > "${logFile}" 2>&1`,
  `> "${codeFile}" echo %ERRORLEVEL%`,
];
writeFileSync(cmdFile, lines.join("\r\n") + "\r\n", "utf8");

const psQuote = (s) => s.replace(/'/g, "''");
const ps =
  `Start-Process cmd -ArgumentList '/c','"${psQuote(cmdFile)}"'` +
  (elevate ? " -Verb RunAs" : "") +
  " -Wait -WindowStyle Hidden";
console.log(`> ${args.join(" ")}${elevate ? "  (elevated: accept the Windows prompt)" : ""}`);
let launchError = null;
try {
  execFileSync("powershell", ["-NoProfile", "-Command", ps], { stdio: ["ignore", "inherit", "inherit"] });
} catch (e) {
  launchError = e;
}

if (existsSync(logFile)) process.stdout.write(readFileSync(logFile, "utf8"));
let code = 1;
if (existsSync(codeFile)) {
  code = Number.parseInt(readFileSync(codeFile, "utf8").trim(), 10);
  if (Number.isNaN(code)) code = 1;
} else {
  console.error(launchError ? "the command did not start (prompt cancelled?)" : "the command left no exit code");
}
console.log(`exit code ${code}; log kept at ${logFile}`);
rmSync(cmdFile, { force: true });
rmSync(codeFile, { force: true });
process.exit(code);
