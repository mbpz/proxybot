const assert = require("node:assert/strict");
const hints = require("./tls-hints.js");

let checks = 0;
function check(name, fn) {
  fn();
  checks += 1;
  console.log(`ok - ${name}`);
}

check("CertificateUnknown lists CA trust and pinning as possibilities without a verdict", () => {
  const result = hints.classifyTlsError("TLS alert: CertificateUnknown");
  assert.equal(result.definitive, false);
  const ids = result.possible_causes.map((cause) => cause.id);
  assert.ok(ids.includes("ca-trust"));
  assert.ok(ids.includes("pinning"));
  assert.ok(result.note.includes("not proof"));
  assert.ok(!result.note.includes("CertificateUnknown = certificate pinning"));
});

check("unknown_ca and bad certificate are treated as possible causes", () => {
  for (const raw of ["unknown_ca", "bad certificate", "certificate verify failed"]) {
    const ids = hints.classifyTlsError(raw).possible_causes.map((cause) => cause.id);
    assert.ok(ids.includes("ca-trust"), raw);
    assert.ok(ids.includes("pinning"), raw);
  }
});

check("handshake EOF distinguishes EOF, pinning, CA trust and network interruption", () => {
  const ids = hints.classifyTlsError("unexpected EOF during handshake").possible_causes.map((cause) => cause.id);
  for (const id of ["handshake-eof", "pinning", "ca-trust", "network"]) {
    assert.ok(ids.includes(id), `missing ${id}`);
  }
  assert.equal(hints.classifyTlsError("connection reset").definitive, false);
});

check("timeouts surface network and early handshake candidates", () => {
  const ids = hints.classifyTlsError("handshake timed out").possible_causes.map((cause) => cause.id);
  assert.ok(ids.includes("network"));
  assert.ok(ids.includes("handshake-eof"));
});

check("empty and unknown errors return the full candidate list", () => {
  assert.equal(hints.classifyTlsError("").possible_causes.length, 4);
  assert.equal(hints.classifyTlsError("some unexpected alert text").possible_causes.length, 4);
  assert.equal(hints.troubleshootingGuide().causes.length, 4);
});

console.log(`tls-hints tests: ${checks} passed`);
