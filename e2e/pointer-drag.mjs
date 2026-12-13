import assert from "node:assert/strict";

// Real WebDriver input with the primary button held across scrolls, including
// when a calendar row and its destination cannot both fit in the viewport.
export async function pointerDrag(browser, source, target, { allowed = true, beforeRelease, checkPageScroll = false } = {}) {
  const point = async (selector) => {
    await browser.$(selector).waitForExist();
    return browser.execute((selector) => {
      const element = document.querySelector(selector);
      element.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
      const r = element.getBoundingClientRect();
      const left = Math.max(0, r.left), right = Math.min(innerWidth, r.right);
      const top = Math.max(0, r.top), bottom = Math.min(innerHeight, r.bottom);
      const x = Math.floor(left + Math.min(32, (right - left) / 2)), y = Math.floor((top + bottom) / 2);
      if (!element.contains(document.elementFromPoint(x, y))) throw new Error("Цель перекрыта: " + selector);
      return { x, y };
    }, selector);
  };
  const actions = (events) => browser.performActions([{ type: "pointer", id: "move-item", parameters: { pointerType: "mouse" }, actions: events }]);
  const move = (xy, duration) => ({ type: "pointerMove", origin: "viewport", duration, ...xy });
  try {
    const start = await point(source);
    await actions([move(start, 0), { type: "pointerDown", button: 0 }, move({ x: start.x + 8, y: start.y }, 80)]);
    if (checkPageScroll) {
      // Не помогаем прокруткой к цели, пока сама страница не сдвинулась.
      await browser.$(source + "[data-drag-active]").waitForExist({ timeout: 2400 });
      const { x, y, top } = await browser.execute(() => ({
        x: Math.floor(document.documentElement.clientWidth / 2),
        y: document.documentElement.clientHeight - 20,
        top: scrollY,
      }));
      await actions([move({ x, y }, 100)]);
      await browser.waitUntil(() => browser.execute(initial => scrollY > initial + 30, top), {
        timeout: 2400, timeoutMsg: "При переносе счёта край окна не прокручивает Главную",
      }).catch(async error => {
        const state = await browser.execute(() => ({
          active: !!document.querySelector("[data-drag-active]"), actual: scrollY,
          max: document.documentElement.scrollHeight - document.documentElement.clientHeight,
          viewport: [innerWidth, innerHeight],
        }));
        throw new Error(error.message + " " + JSON.stringify({ x, y, top, ...state }));
      });
      await actions([move(start, 60)]);
    }
    const end = await point(target);
    await actions([move(end, 130)]);
    const marks = await browser.execute((target) => ({
      active: document.querySelectorAll("[data-drag-active]").length,
      destinations: document.querySelectorAll("[data-drag-over]").length,
      overTarget: !!document.querySelector(target).closest("[data-drag-over]"),
    }), target);
    assert.deepEqual(marks, { active: 1, destinations: Number(allowed), overTarget: allowed });
    await beforeRelease?.();
    await actions([{ type: "pointerUp", button: 0 }]);
  } finally {
    await browser.releaseActions();
  }
  assert.equal(await browser.execute(() => document.querySelectorAll("[data-drag-active], [data-drag-over]").length), 0);
}
