const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");

let checks = 0;
function check(name, fn) {
  fn();
  checks += 1;
  console.log(`ok - ${name}`);
}

check("TLS panel does not hardcode the macOS passthrough path", () => {
  assert.ok(!html.includes("~/Library/Application Support/ProxyBot/rules/passthrough.txt"));
  assert.ok(html.includes('id="passthrough-path"'));
  assert.ok(html.includes("setup.passthrough_path"));
});

check("TLS panel does not claim CertificateUnknown equals pinning", () => {
  assert.ok(!html.includes("CertificateUnknown = certificate pinning"));
  assert.ok(html.includes('/tls-hints.js'));
  assert.ok(html.includes('id="tls-error-check"'));
});

check("runtime path helper separates Windows and macOS paths", () => {
  const match = html.match(/function setupPath\(setup, \.\.\.parts\) \{[\s\S]*?\n\}/);
  assert.ok(match, "setupPath helper not found");
  const setupPath = new Function(`${match[0]}; return setupPath;`)();
  assert.equal(
    setupPath({ platform: "windows", data_dir: "C:\\Users\\tester\\AppData\\Local\\ProxyBot" }, "rules", "passthrough.txt"),
    "C:\\Users\\tester\\AppData\\Local\\ProxyBot\\rules\\passthrough.txt"
  );
  assert.equal(
    setupPath({ platform: "macos", data_dir: "/Users/tester/Library/Application Support/ProxyBot/" }, "rules", "passthrough.txt"),
    "/Users/tester/Library/Application Support/ProxyBot/rules/passthrough.txt"
  );
  assert.equal(
    setupPath({ platform: "macos", data_dir: "/custom/data" }, "rules", "apps.yaml"),
    "/custom/data/rules/apps.yaml"
  );
});

console.log(`ui regression tests: ${checks} passed`);
