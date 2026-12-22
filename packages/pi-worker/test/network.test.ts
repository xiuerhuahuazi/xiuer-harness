import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer, type Server } from "node:http";
import { connect } from "node:net";
import { test } from "node:test";
import { connectionFailure, transport } from "../src/network.js";

async function listen(server: Server) {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address !== "string");
  return "127.0.0.1:" + address.port;
}

test("A22 direct, CONNECT, refused proxy, 407, switch and recovery never leak to direct", { timeout: 12000 }, async t => {
  let hits = 0;
  const origin = createServer((req, res) => {
    assert.equal(req.headers.authorization, "Bearer synthetic");
    hits++;
    res.writeHead(200, { "content-type": "text/event-stream" });
    res.end("data: synthetic\n\n");
  });
  const target = await listen(origin);
  const proxy = createServer();
  const endpoint = "http://" + await listen(proxy);
  let tunnels = 0;
  let response = 200;
  proxy.on("connect", (req, socket) => {
    tunnels++;
    assert.equal(req.url, target);
    assert.equal(req.headers.authorization, undefined);
    assert.equal(req.headers["proxy-authorization"], undefined);
    if (response !== 200) {
      socket.end("HTTP/1.1 " + response + " rejected\r\nConnection: close\r\n\r\n");
      return;
    }
    const upstream = connect(Number(target.split(":")[1]), "127.0.0.1", () => {
      socket.write("HTTP/1.1 200 Connection Established\r\n\r\n");
      upstream.pipe(socket).pipe(upstream);
    });
    socket.on("close", () => upstream.destroy());
    upstream.on("error", () => socket.destroy());
  });
  t.after(() => { proxy.close(); origin.close(); });
  const send = async (address?: string) => {
    const client = transport(address);
    try {
      const reply = await client.send("http://" + target, {
        method: "POST", body: "test", headers: { authorization: "Bearer synthetic" }, signal: AbortSignal.timeout(2500),
      });
      return await reply.text();
    } catch (error) {
      return connectionFailure(error, address);
    } finally { client.dispose(); }
  };
  assert.equal(await send(), "data: synthetic\n\n");
  assert.deepEqual([hits, tunnels], [1, 0]);
  assert.equal(await send(endpoint), "data: synthetic\n\n");
  assert.deepEqual([hits, tunnels], [2, 1]);
  response = 407;
  assert.equal(await send(endpoint), "PROXY_AUTH_REQUIRED");
  response = 502;
  assert.equal(await send(endpoint), "PROXY_ERROR");
  assert.deepEqual([hits, tunnels], [2, 3]);
  const down = createServer();
  const closed = await listen(down);
  down.close();
  await once(down, "close");
  assert.equal(await send("http://" + closed), "PROXY_ERROR");
  assert.equal(hits, 2);
  response = 200;
  assert.equal(await send(endpoint), "data: synthetic\n\n");
  assert.deepEqual([hits, tunnels], [3, 4]);
});

test("A22 adapter rejects proxy credentials and non-HTTP schemes", () => {
  for (const value of ["", "http://user@localhost:8888", "https://localhost:8000", "http://a:0", "http://host:1234/path"]) {
    assert.throws(() => transport(value), /CONFIG_ERROR/);
  }
});
