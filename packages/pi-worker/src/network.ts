import { Agent, ProxyAgent, Dispatcher1Wrapper, type Dispatcher } from "undici";

// Bound to a single worker. Never install a global dispatcher or read ambient proxy variables.
export function transport(proxy?: string) {
  let dispatcher: Dispatcher;
  if (proxy === undefined) {
    dispatcher = new Agent();
  } else {
    if (!/^http:\/\/(?:[a-z0-9.-]+|\[[0-9a-f:.]+\]):[0-9]{1,5}$/.test(proxy)
        || !Number(proxy.slice(proxy.lastIndexOf(":") + 1))) throw new Error("CONFIG_ERROR");
    dispatcher = new ProxyAgent({ uri: proxy, proxyTunnel: true, connectTimeout: 10000 });
  }
  // Node 24 fetch consumes undici 7's handler ABI. The v8 wrapper adapts it,
  // but its declared base class still uses v8 form-data and handler types.
  const compatible = new Dispatcher1Wrapper(dispatcher) as unknown as NonNullable<RequestInit["dispatcher"]>;
  return {
    dispose() { void dispatcher.destroy().catch(() => {}); },
    async send(url: Parameters<typeof fetch>[0], init: RequestInit) {
      const request = { ...init, dispatcher: compatible, redirect: "error" as const };
      return fetch(url, request);
    },
  };
}

// The pinned CONNECT implementation reports a status through the fetch cause,
// without a Response. Never forward that cause or copy its message into a frame.
export function connectionFailure(error: unknown, proxy?: string) {
  if (!proxy) return "NETWORK";
  for (let depth = 0; depth < 4 && error instanceof Error; depth++, error = error.cause) {
    if (error.message.startsWith("Proxy response (407)") || error.message === "Proxy Authentication Required (407)") {
      return "PROXY_AUTH_REQUIRED";
    }
  }
  return "PROXY_ERROR";
}
