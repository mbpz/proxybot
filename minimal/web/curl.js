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

  function parseHostAuthority(value) {
    if (typeof value !== "string" || value.length === 0 || value !== value.trim()) return null;
    if (/[\s/?#@]/.test(value)) return null;
    let host;
    let port = null;
    if (value.startsWith("[")) {
      const end = value.indexOf("]");
      if (end === -1) return null;
      host = value.slice(0, end + 1);
      if (!/^\[[0-9A-Fa-f:.%]+\]$/.test(host)) return null;
      const rest = value.slice(end + 1);
      if (rest !== "") {
        if (!/^:[0-9]{1,5}$/.test(rest)) return null;
        port = Number(rest.slice(1));
      }
    } else {
      const first = value.indexOf(":");
      if (first === -1) {
        host = value;
      } else {
        if (value.indexOf(":", first + 1) !== -1) return null;
        host = value.slice(0, first);
        const portText = value.slice(first + 1);
        if (!/^[0-9]{1,5}$/.test(portText)) return null;
        port = Number(portText);
      }
    }
    if (host.length === 0) return null;
    if (port !== null && (port < 1 || port > 65535)) return null;
    return { host, port };
  }

  function normalizeHostName(host) {
    const value = String(host);
    if (value.startsWith("[") && value.endsWith("]")) return value.slice(1, -1);
    return value;
  }

  function urlAuthorityHost(host) {
    const value = String(host);
    if (value.startsWith("[") && value.endsWith("]")) return value;
    if (value.includes(":")) return `[${value}]`;
    return value;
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

    const hostHeaders = [];
    for (const header of headers) {
      if (!Array.isArray(header) || header.length !== 2
        || typeof header[0] !== "string" || typeof header[1] !== "string") {
        return fail("a request header is malformed");
      }
      if (header[0].toLowerCase() === "host") hostHeaders.push(header[1]);
    }
    if (hostHeaders.length > 1) {
      return fail("multiple Host headers cannot be replayed unambiguously; refusing to copy");
    }
    const authorityHost = urlAuthorityHost(host);
    let authority = authorityHost;
    if (hostHeaders.length === 1) {
      const hostValue = hostHeaders[0];
      if (hostValue.length === 0) {
        return fail("Host header is empty; refusing to copy an ambiguous destination");
      }
      const parsedHost = parseHostAuthority(hostValue);
      if (!parsedHost) {
        return fail("Host header cannot be parsed as an unambiguous authority; refusing to copy");
      }
      if (
        normalizeHostName(parsedHost.host).toLowerCase()
        !== normalizeHostName(host).toLowerCase()
      ) {
        return fail(
          `Host header "${hostValue}" differs from destination host "${host}"; destination authority/port is ambiguous, refusing to copy`,
        );
      }
      if (parsedHost.port !== null) authority = `${authorityHost}:${parsedHost.port}`;
    }

    // --globoff keeps literal []/{} URL characters from turning into curl URL
    // globs. --url/--header/--data-raw keep values away from option parsing.
    // The shell, not this builder, decides how to quote each argv entry.
    const argv = [
      "curl",
      "--globoff",
      "--request",
      method,
      "--url",
      `${scheme}://${authority}${path}`,
    ];
    for (const header of headers) {
      const [name, value] = header;
      if (name.length === 0) return fail("request header name is empty");
      if (name.toLowerCase() === "content-length") continue;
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
