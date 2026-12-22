// Only injected by examples/installed.rs. Observe rendered frames, not IPC acks.
(() => {
  const get = selector => document.querySelector(selector);
  const shown = element => {
    if (!element || !element.getClientRects().length) return false;
    const { top, bottom } = element.getBoundingClientRect();
    return top < innerHeight && bottom > 0 && getComputedStyle(element).visibility === "visible";
  };
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  async function visible(selector, check = () => true) {
    for (;;) {
      await frame();
      const element = get(selector);
      if (!shown(element) || !check(element)) continue;
      await frame();
      if (shown(element) && check(element)) return element;
    }
  }

  async function measure() {
    const project = await visible(".start-actions button:last-child", e => !e.disabled);
    window.readyAt = Date.now();
    project.click();
    const field = await visible("textarea", e => !e.disabled);
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(field, "/measure");
    field.dispatchEvent(new Event("input", { bubbles: true }));
    (await visible('.send[aria-label="发送"]', e => !e.disabled)).click();
    await visible(".assistant p", e => e.textContent === "首段");
    window.firstVisible = true;
    const stop = await visible('.send[aria-label="停止模拟"]', e => !e.disabled);
    const clicked = performance.now();
    stop.click();
    await visible(".progress", e => e.textContent.includes("正在停止"));
    const feedback = performance.now() - clicked;
    await visible(".outcome", e => e.textContent.includes("停止"));
    window.stopTimes = [feedback, performance.now() - clicked];
  }
  void measure();
})();
