import assert from "node:assert/strict";
import { test } from "node:test";
import { renderToStaticMarkup } from "react-dom/server";
import { App } from "../src/App";

test("the initial view discloses offline operation and default permissions", () => {
  const html = renderToStaticMarkup(<App />);
  assert.match(html, /离线预览/);
  assert.match(html, /工作区权限.*默认只读/);
  assert.match(html, /引擎适配器.*未启动/);
  assert.doesNotMatch(html, /<(form|input|iframe)\b|https?:\/\//);
});
