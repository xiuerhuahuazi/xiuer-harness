// Test-only entry. The desktop installation always selects sdk.js or mock.js directly.
import assert from "node:assert/strict";
import { fixtureResponse } from "../../../../packages/pi-worker/dist/provider.js";

const expected = process.argv[2] === "1" ? "synthetic-first" : "synthetic-second";
const scenario = process.argv[3];
assert.equal(process.env.NODE_OPTIONS, undefined);
assert.equal(process.env.OPENAI_API_KEY, undefined);
assert.equal(process.env.HTTPS_PROXY, undefined);
const inspecting = process.env.XIUER_INSPECT === "1";
assert.equal(process.env.XIUER_PROVIDER_KEY, inspecting ? undefined : expected);
assert.ok(!process.argv.join(" ").includes(expected));
let calls = 0;
globalThis.fetch = async (url, init) => {
  if (inspecting) process.exit(1);
  assert.equal(process.env.XIUER_PROVIDER_KEY, undefined);
  assert.equal(new Headers(init.headers).get("authorization"), "Bearer " + expected);
  assert.equal(String(url), "https://api.openai.com/v1/responses");
  assert.ok(!init.body.includes(expected));
  const body = JSON.parse(init.body);
  assert.equal(body.model, process.argv[4]);
  if (scenario === "hold") return new Promise(() => {});
  if (scenario === "denied") return Response.json({ error: { message: expected } }, { status: 401 });
  if (scenario === "tool") {
    if (++calls === 1) {
      const item = { id: "fc_fixture", type: "function_call", name: "workspace_read",
        call_id: "call_fixture", arguments: JSON.stringify({ path: "file.txt" }) };
      const events = [
        { type: "response.output_item.added", output_index: 0, item: { ...item, arguments: "" } },
        { type: "response.output_item.done", output_index: 0, item },
        { type: "response.completed", response: { id: "resp_fixture", status: "completed" } },
      ];
      return new Response(events.map(e => "data: " + JSON.stringify(e) + "\n\n").join(""),
        { headers: { "content-type": "text/event-stream" } });
    }
    const result = body.input.find(i => i.type === "function_call_output");
    assert.match(JSON.stringify(result), /DENIED/);
  }
  return fixtureResponse();
};
await import("../../../../packages/pi-worker/dist/sdk.js");
