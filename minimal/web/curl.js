/*
 * Build a copyable cURL command for an explicitly selected POSIX shell.
 *
 * Every argument is serialized independently with single quotes. An embedded
 * single quote is emitted as '\'' (close quote, escaped quote, reopen quote).
 * Inside POSIX sh/zsh single quotes, $, backticks, backslashes, double quotes,
 * newlines and glob characters are literal. If a value cannot be represented
 * unambiguously (NUL, lone surrogate, truncated or non-UTF-8 body), the helper
 * returns { ok: false, error } and never a partial command.
 */
(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.ProxyBotCurl = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  "use strict";

  const SUPPORTED_SHELLS = Object.freeze(["sh", "zsh"]);
  // Windows has no verified PowerShell quoting yet, so the copy entry stays
  // hidden there. Other unknown platforms also fail closed.
  const SHELLS_BY_PLATFORM = Object.freeze({ macos: SUPPORTED_SHELLS });

  function fail(error) {
    return { ok: false, error };
  }

  function hasLoneSurrogate(value) {
    for (let i = 0; i < value.length; i += 1) {
      const code = value.charCodeAt(i);
      if (code >= 0xd800 && code <= 0xdbff) {
        const next = value.charCodeAt(i + 1);
        if (!(next >= 0xdc00 && next <= 0xdfff)) return true;
        i += 1;
      } else if (code >= 0xdc00 && code <= 0xdfff) {
        return true;
      }
    }
    return false;
  }

  function representable(value) {
    return typeof value === "string"
      && value.indexOf("\u0000") === -1
      && !hasLoneSurrogate(value);
  }

  function shellQuote(value) {
    if (!representable(value)) return null;
    return "'" + value.replace(/'/g, "'\\''") + "'";
  }

  function copyShellsForPlatform(platform) {
    if (!Object.prototype.hasOwnProperty.call(SHELLS_BY_PLATFORM, platform)) return [];
    return SHELLS_BY_PLATFORM[platform].slice();
  }

  function buildCurlArgv(detail) {
    if (!detail || typeof detail !== "object") return fail("request detail is unavailable");
    const { method, scheme, host, path, req_headers: headers, req_body: body } = detail;
    if (typeof method !== "string" || method.length === 0) {
      return fail("request method is missing or not text");
    }
    if (typeof scheme !== "string" || scheme.length === 0
      || typeof host !== "string" || host.length === 0
      || typeof path !== "string") {
      return fail("request URL is incomplete");
    }
    if (!Array.isArray(headers)) return fail("request headers are unavailable");

    // --globoff keeps literal []/{} URL characters from turning into curl URL
    // globs. --url/--header/--data-raw keep values away from option parsing.
    // The shell, not this builder, decides how to quote each argv entry.
    const argv = [
      "curl",
      "--globoff",
      "--request",
      method,
      "--url",
      `${scheme}://${host}${path}`,
    ];
    for (const header of headers) {
      if (!Array.isArray(header) || header.length !== 2
        || typeof header[0] !== "string" || typeof header[1] !== "string") {
        return fail("a request header is malformed");
      }
      const [name, value] = header;
      if (name.length === 0) return fail("request header name is empty");
      if (["content-length", "host"].includes(name.toLowerCase())) continue;
      if (name.toLowerCase() === "x-proxybot-decoded-from") {
        return fail("request body was decoded by ProxyBot; refusing to copy a modified request");
      }
      // curl omits "Name: " with an empty value; "Name;" sends an empty header.
      const line = value === "" ? `${name};` : `${name}: ${value}`;
      // curl reads @file for --header values that start with @; refuse that
      // rather than emit a command whose meaning differs from the capture.
      if (line.startsWith("@")) {
        return fail("request header starts with @ and cannot be passed to curl unambiguously");
      }
      argv.push("--header", line);
    }
    const bodyState = detail.req_body_state;
    if (bodyState === "complete") {
      if (!body || typeof body !== "object") {
        return fail("request body is marked complete but is missing; refusing to copy");
      }
      if (body.truncated !== false) {
        return fail("request body capture is truncated or incomplete; refusing to copy an incomplete command");
      }
      if (body.encoding !== "utf8" || typeof body.text !== "string") {
        return fail("request body is not UTF-8 text; refusing to copy an incomplete command");
      }
      // --data-raw does not interpret a leading @ as a filename.
      argv.push("--data-raw", body.text);
    } else if (bodyState === "none") {
      if (body !== null && body !== undefined) {
        return fail("request body state is inconsistent with captured body; refusing to copy");
      }
    } else if (bodyState === "truncated" || bodyState === "unavailable") {
      return fail(`request body was not captured completely (${bodyState}); refusing to copy an incomplete command`);
    } else {
      return fail("request body capture state is unknown; refusing to copy an incomplete command");
    }
    for (const value of argv) {
      if (!representable(value)) {
        return fail("request contains NUL or invalid Unicode and cannot be shell-quoted unambiguously");
      }
    }
    return { ok: true, argv };
  }

  function buildCurlCommand(detail, shell) {
    if (typeof shell !== "string" || !SUPPORTED_SHELLS.includes(shell)) {
      return fail("unsupported target shell; choose sh or zsh");
    }
    const built = buildCurlArgv(detail);
    if (!built.ok) return built;
    const parts = [];
    for (const value of built.argv) {
      const quoted = shellQuote(value);
      if (quoted === null) {
        return fail("request contains NUL or invalid Unicode and cannot be shell-quoted unambiguously");
      }
      parts.push(quoted);
    }
    return { ok: true, shell, command: parts.join(" ") };
  }

  return {
    buildCurlArgv,
    buildCurlCommand,
    copyShellsForPlatform,
    shellQuote,
  };
});
