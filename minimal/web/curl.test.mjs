import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const require = createRequire(import.meta.url);
const curl = require("./curl.js");

// Fixed, inert samples: shell metacharacters would only echo or fail to match,
// never touch files or run anything destructive.
const TRICKY_HEADER = "single ' double \" $(echo PWNED) `echo PWNED` \\ back\nsecond line";
const TRICKY_URL = "https://example.invalid/a'b\"c$(echo PWNED)`echo PWNED`\\d\nline2?filter[foo]=1&filter[bar]=2&literal={a,b}";
const TRICKY_BODY = "{\"q\":\"it's \\\"quoted\\\" $(echo PWNED) `echo PWNED` \\\\\nline2\"}";
const SAMPLE = {
  method: "POST",
  scheme: "https",
  host: "example.invalid",
  path: "/a'b\"c$(echo PWNED)`echo PWNED`\\d\nline2?filter[foo]=1&filter[bar]=2&literal={a,b}",
  req_headers: [
    ["Host", "ignored.invalid"],
    ["Content-Length", "999"],
    ["X-Tricky", TRICKY_HEADER],
  ],
  req_body: {
    encoding: "utf8",
    text: TRICKY_BODY,
    size: Buffer.byteLength(TRICKY_BODY, "utf8"),
    truncated: false,
  },
  req_body_state: "complete",
};
const EXPECTED_ARGV = [
  "curl",
  "--globoff",
  "--request",
  "POST",
  "--url",
  TRICKY_URL,
  "--header",
  `X-Tricky: ${TRICKY_HEADER}`,
  "--data-raw",
  TRICKY_BODY,
];

function shellAvailable(name) {
  const result = spawnSync(name, ["-c", ":"], { stdio: "ignore" });
  return result.status === 0;
}

function argvThroughShell(shell, command) {
  const dir = mkdtempSync(join(tmpdir(), "proxybot-curl-"));
  try {
    const shim = join(dir, "curl");
    writeFileSync(
      shim,
      "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$PROXYBOT_ARGV_OUT\"\n",
      { mode: 0o755 },
    );
    chmodSync(shim, 0o755);
    const out = join(dir, "argv.bin");
    const result = spawnSync(shell, ["-c", command], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${dir}:${process.env.PATH || ""}`,
        PROXYBOT_ARGV_OUT: out,
      },
      timeout: 10000,
    });
    assert.equal(result.error, undefined, `${shell}: ${result.error}`);
    assert.equal(result.status, 0, `${shell} failed: ${result.stderr}`);
    const raw = readFileSync(out, "utf8");
    const args = raw.split("\0");
    args.pop(); // trailing NUL from printf
    return args;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("fixed sample serializes to the expected argv for sh and zsh", () => {
  for (const shell of ["sh", "zsh"]) {
    const built = curl.buildCurlCommand(SAMPLE, shell);
    assert.equal(built.ok, true, built.error);
    assert.equal(built.shell, shell);
    assert.match(built.command, /^'curl' /);
    const argv = curl.buildCurlArgv(SAMPLE);
    assert.equal(argv.ok, true, argv.error);
    assert.deepEqual(argv.argv, EXPECTED_ARGV);
  }
});

test("real shells pass quotes, newlines, substitutions, backticks and backslashes literally", () => {
  const shells = process.platform === "win32" ? [] : ["sh", "zsh"].filter(shellAvailable);
  if (process.platform !== "win32") {
    assert.ok(shells.includes("sh"), "POSIX sh must be available for the argv test");
  }
  if (process.platform === "darwin") {
    assert.ok(shells.includes("zsh"), "zsh must be available on macOS for the argv test");
  }
  for (const shell of shells) {
    const built = curl.buildCurlCommand(SAMPLE, shell);
    assert.equal(built.ok, true, built.error);
    // The shim is invoked through PATH; "$@" is every argument after argv[0].
    assert.deepEqual(argvThroughShell(shell, built.command), EXPECTED_ARGV.slice(1), shell);
  }
});

test("empty arguments and repeated single quotes round-trip", () => {
  const detail = {
    method: "GET",
    scheme: "http",
    host: "example.invalid",
    path: "/''/",
    req_headers: [["X-Empty", ""]],
    req_body: { encoding: "utf8", text: "", size: 0, truncated: false },
    req_body_state: "complete",
  };
  const expected = [
    "curl",
    "--globoff",
    "--request",
    "GET",
    "--url",
    "http://example.invalid/''/",
    "--header",
    "X-Empty;",
    "--data-raw",
    "",
  ];
  const built = curl.buildCurlCommand(detail, "sh");
  assert.equal(built.ok, true, built.error);
  if (shellAvailable("sh")) {
    assert.deepEqual(argvThroughShell("sh", built.command), expected.slice(1));
  }
  const argv = curl.buildCurlArgv(detail);
  assert.equal(argv.ok, true, argv.error);
  assert.deepEqual(argv.argv, expected);
});

test("unrepresentable or incomplete requests never produce a partial command", () => {
  const cases = [
    {
      name: "NUL in header",
      detail: { ...SAMPLE, req_headers: [["X-Bad", "a\u0000b"]] },
      error: /NUL|Unicode/,
    },
    {
      name: "lone surrogate in URL",
      detail: { ...SAMPLE, path: "/bad\uD800" },
      error: /NUL|Unicode/,
    },
    {
      name: "truncated body",
      detail: { ...SAMPLE, req_body: { ...SAMPLE.req_body, truncated: true } },
      error: /truncated/,
    },
    {
      name: "truncated body state",
      detail: { ...SAMPLE, req_body_state: "truncated" },
      error: /not captured completely/,
    },
    {
      name: "unavailable body",
      detail: { ...SAMPLE, req_body: null, req_body_state: "unavailable" },
      error: /not captured completely/,
    },
    {
      name: "missing body state",
      detail: { ...SAMPLE, req_body_state: undefined },
      error: /state is unknown/,
    },
    {
      name: "complete state without body",
      detail: { ...SAMPLE, req_body: null, req_body_state: "complete" },
      error: /missing/,
    },
    {
      name: "none state with body",
      detail: { ...SAMPLE, req_body_state: "none" },
      error: /inconsistent/,
    },
    {
      name: "decoded request body",
      detail: {
        ...SAMPLE,
        req_headers: [["X-Proxybot-Decoded-From", "gzip"], ["Content-Encoding", "gzip"]],
      },
      error: /decoded/,
    },
    {
      name: "base64 body",
      detail: {
        ...SAMPLE,
        req_body: { encoding: "base64", text: "AA==", size: 1, truncated: false },
      },
      error: /UTF-8/,
    },
    {
      name: "header starting with @",
      detail: { ...SAMPLE, req_headers: [["@file", "value"]] },
      error: /@/,
    },
    {
      name: "missing method",
      detail: { ...SAMPLE, method: "" },
      error: /method/,
    },
    {
      name: "missing path",
      detail: { ...SAMPLE, path: undefined },
      error: /URL/,
    },
  ];
  for (const item of cases) {
    const built = curl.buildCurlCommand(item.detail, "sh");
    assert.equal(built.ok, false, item.name);
    assert.match(built.error, item.error, item.name);
    assert.equal("command" in built, false, `${item.name} must not return a command`);
  }
  for (const shell of ["powershell", "cmd", "", null, undefined]) {
    const built = curl.buildCurlCommand(SAMPLE, shell);
    assert.equal(built.ok, false, `shell=${String(shell)}`);
    assert.equal("command" in built, false);
  }
  assert.equal(curl.shellQuote("a\u0000b"), null);
  assert.equal(curl.shellQuote("bad\uDC00"), null);
});

test("body state none produces a command without data and keeps literal URL globs", () => {
  const detail = {
    method: "GET",
    scheme: "https",
    host: "example.invalid",
    path: "/items?filter[foo]=1&literal={a,b}",
    req_headers: [],
    req_body: null,
    req_body_state: "none",
  };
  const argv = curl.buildCurlArgv(detail);
  assert.equal(argv.ok, true, argv.error);
  assert.deepEqual(argv.argv, [
    "curl",
    "--globoff",
    "--request",
    "GET",
    "--url",
    "https://example.invalid/items?filter[foo]=1&literal={a,b}",
  ]);
  const built = curl.buildCurlCommand(detail, "zsh");
  assert.equal(built.ok, true, built.error);
  if (shellAvailable("zsh")) {
    assert.deepEqual(argvThroughShell("zsh", built.command), argv.argv.slice(1));
  }
});

test("copy shells are exposed only for platforms with verified formats", () => {
  assert.deepEqual(curl.copyShellsForPlatform("macos"), ["sh", "zsh"]);
  assert.deepEqual(curl.copyShellsForPlatform("windows"), []);
  assert.deepEqual(curl.copyShellsForPlatform(undefined), []);
  assert.deepEqual(curl.copyShellsForPlatform("linux"), []);
});

test("dashboard loads the serializer instead of JSON-quoting cURL arguments", () => {
  const html = readFileSync(new URL("./index.html", import.meta.url), "utf8");
  assert.match(html, /<script src="\/curl\.js"><\/script>/);
  assert.match(html, /copyShellsForPlatform/);
  assert.doesNotMatch(html, /JSON\.stringify\(name/);
  assert.doesNotMatch(html, /curl -X/);
});
