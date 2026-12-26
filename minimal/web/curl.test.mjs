import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawn, spawnSync } from "node:child_process";
import http from "node:http";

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
    ["Host", "example.invalid"],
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
  "Host: example.invalid",
  "--header",
  `X-Tricky: ${TRICKY_HEADER}`,
  "--data-raw",
  TRICKY_BODY,
];

function shellAvailable(name) {
  const result = spawnSync(name, ["-c", ":"], { stdio: "ignore" });
  return result.status === 0;
}

function posixRealShellsFor(platform, probe) {
  if (platform === "win32") return [];
  return ["sh", "zsh"].filter(probe);
}

const realShells = posixRealShellsFor(process.platform, shellAvailable);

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

function runShellAsync(shell, command, env) {
  return new Promise((resolve) => {
    const child = spawn(shell, ["-c", command], {
      env,
      stdio: ["ignore", "pipe", "pipe"],
    });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => { stdout += chunk; });
    child.stderr.on("data", (chunk) => { stderr += chunk; });
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      resolve({ status: null, stdout, stderr: `${stderr}\nspawn timeout` });
    }, 15000);
    child.on("close", (status) => {
      clearTimeout(timer);
      resolve({ status, stdout, stderr });
    });
  });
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
  const shells = realShells;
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
  if (realShells.includes("sh")) {
    assert.deepEqual(argvThroughShell("sh", built.command), expected.slice(1));
  }
  const argv = curl.buildCurlArgv(detail);
  assert.equal(argv.ok, true, argv.error);
  assert.deepEqual(argv.argv, expected);
});

test("non-default ports and matching Host headers are preserved", () => {
  const detail = {
    method: "GET",
    scheme: "https",
    host: "example.invalid",
    path: "/api?x=1",
    req_headers: [["Host", "EXAMPLE.INVALID:8443"]],
    req_body: null,
    req_body_state: "none",
  };
  const argv = curl.buildCurlArgv(detail);
  assert.equal(argv.ok, true, argv.error);
  const expected = [
    "curl",
    "--globoff",
    "--request",
    "GET",
    "--url",
    "https://example.invalid:8443/api?x=1",
    "--header",
    "Host: EXAMPLE.INVALID:8443",
  ];
  assert.deepEqual(argv.argv, expected);
  if (realShells.includes("sh")) {
    const built = curl.buildCurlCommand(detail, "sh");
    assert.equal(built.ok, true, built.error);
    assert.deepEqual(argvThroughShell("sh", built.command), expected.slice(1));
  }
});

test("ambiguous or mismatched Host headers fail closed", () => {
  const base = {
    method: "GET",
    scheme: "http",
    host: "example.invalid",
    path: "/",
    req_body: null,
    req_body_state: "none",
  };
  const cases = [
    {
      name: "custom Host differs from destination",
      headers: [["Host", "virtual.invalid"]],
      error: /differs from destination host/,
    },
    {
      name: "custom Host with port differs from destination",
      headers: [["Host", "virtual.invalid:8080"]],
      error: /differs from destination host/,
    },
    {
      name: "invalid Host port",
      headers: [["Host", "example.invalid:99999"]],
      error: /Host header cannot be parsed/,
    },
    {
      name: "Host with path",
      headers: [["Host", "example.invalid/path"]],
      error: /Host header cannot be parsed/,
    },
    {
      name: "empty Host",
      headers: [["Host", ""]],
      error: /Host header is empty/,
    },
    {
      name: "multiple Host headers",
      headers: [["Host", "example.invalid"], ["host", "example.invalid"]],
      error: /multiple Host headers/,
    },
    {
      name: "Host with surrounding whitespace",
      headers: [["Host", " example.invalid"]],
      error: /Host header cannot be parsed/,
    },
  ];
  for (const item of cases) {
    const built = curl.buildCurlCommand({ ...base, req_headers: item.headers }, "sh");
    assert.equal(built.ok, false, item.name);
    assert.match(built.error, item.error, item.name);
    assert.equal("command" in built, false, item.name);
  }
});

test("bare IPv6 destinations are bracketed in the URL authority", () => {
  const base = {
    method: "GET",
    scheme: "http",
    path: "/v6",
    req_body: null,
    req_body_state: "none",
  };
  const cases = [
    {
      name: "bare IPv6 without Host header",
      detail: { ...base, host: "::1", req_headers: [] },
      url: "http://[::1]/v6",
      hostHeader: null,
    },
    {
      name: "bare IPv6 with matching bracketed Host and port",
      detail: { ...base, host: "::1", req_headers: [["Host", "[::1]:8080"]] },
      url: "http://[::1]:8080/v6",
      hostHeader: "Host: [::1]:8080",
    },
    {
      name: "bare IPv6 with matching bracketed Host without port",
      detail: { ...base, host: "::1", req_headers: [["Host", "[::1]"]] },
      url: "http://[::1]/v6",
      hostHeader: "Host: [::1]",
    },
    {
      name: "already bracketed IPv6 is not double bracketed",
      detail: { ...base, host: "[::1]", req_headers: [] },
      url: "http://[::1]/v6",
      hostHeader: null,
    },
  ];
  for (const item of cases) {
    const built = curl.buildCurlArgv(item.detail);
    assert.equal(built.ok, true, `${item.name}: ${built.error}`);
    const urlIndex = built.argv.indexOf("--url");
    assert.equal(built.argv[urlIndex + 1], item.url, item.name);
    if (item.hostHeader !== null) {
      assert.ok(built.argv.includes(item.hostHeader), item.name);
    }
  }
  const mismatch = curl.buildCurlArgv({
    ...base,
    host: "::1",
    req_headers: [["Host", "[::2]:8080"]],
  });
  assert.equal(mismatch.ok, false);
  assert.match(mismatch.error, /differs from destination host/);
  assert.equal("command" in mismatch, false);
});

const curlAvailable = process.platform !== "win32"
  && spawnSync("curl", ["--version"], { stdio: "ignore" }).status === 0;

test("win32 never enters POSIX real-shell argv paths", () => {
  let probed = false;
  const probe = () => {
    probed = true;
    return true;
  };
  assert.deepEqual(posixRealShellsFor("win32", probe), []);
  assert.equal(probed, false, "win32 must not probe POSIX shells");
  assert.deepEqual(posixRealShellsFor("darwin", () => true), ["sh", "zsh"]);
  assert.deepEqual(posixRealShellsFor("linux", (name) => name === "sh"), ["sh"]);
  assert.deepEqual(posixRealShellsFor("linux", () => false), []);
});

test(
  "real curl sends the serialized request to a local HTTP server without loss",
  { skip: !curlAvailable || !realShells.includes("sh") },
  async () => {
    const trickyHeader = "single ' double \" $(echo PWNED) `echo PWNED` \\ backslash";
    const trickyBody = "line1\n'single' \"double\" $(echo PWNED) `echo PWNED` \\ end";
    const requestPath = "/items/a'b?filter[foo]=1&literal={a,b}&dollar=$&tick=`echo%20PWNED`&backslash=%5C";
    const curlHome = mkdtempSync(join(tmpdir(), "proxybot-curl-home-"));
    let received = null;
    const server = http.createServer((request, response) => {
      let body = "";
      request.setEncoding("utf8");
      request.on("data", (chunk) => { body += chunk; });
      request.on("end", () => {
        received = {
          method: request.method,
          url: request.url,
          headers: request.headers,
          body,
        };
        response.writeHead(200, { "content-type": "text/plain" });
        response.end("ok");
      });
    });
    await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
    try {
      const { port } = server.address();
      const detail = {
        method: "POST",
        scheme: "http",
        host: "127.0.0.1",
        path: requestPath,
        req_headers: [
          ["Host", `127.0.0.1:${port}`],
          ["X-Tricky", trickyHeader],
        ],
        req_body: {
          encoding: "utf8",
          text: trickyBody,
          size: Buffer.byteLength(trickyBody, "utf8"),
          truncated: false,
        },
        req_body_state: "complete",
      };
      const built = curl.buildCurlCommand(detail, "sh");
      assert.equal(built.ok, true, built.error);
      const env = {
        ...process.env,
        HOME: curlHome,
        CURL_HOME: curlHome,
        XDG_CONFIG_HOME: curlHome,
        NO_PROXY: "*",
        no_proxy: "*",
      };
      for (const key of ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"]) {
        delete env[key];
      }
      const result = await runShellAsync("sh", built.command, env);
      assert.equal(result.status, 0, `curl failed: ${result.stderr}`);
      assert.ok(received, "local server should receive the request");
      assert.equal(received.method, "POST");
      assert.equal(received.url, requestPath);
      assert.equal(received.headers["x-tricky"], trickyHeader);
      assert.equal(received.headers.host, `127.0.0.1:${port}`);
      assert.equal(received.body, trickyBody);
    } finally {
      await new Promise((resolve) => server.close(resolve));
      rmSync(curlHome, { recursive: true, force: true });
    }
  },
);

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
  if (realShells.includes("zsh")) {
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
