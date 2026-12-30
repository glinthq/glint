import assert from "node:assert/strict";
import { test } from "node:test";
import { scrollScenes } from "../lib/scroll-scenes.ts";

test("a scene starts on entry and only replays after leaving", t => {
  const anchor = {} as Element;
  let report: (ratio: number) => void = () => assert.fail("Missing observer");
  class Observer {
    constructor(callback: IntersectionObserverCallback) {
      report = ratio => callback([{
        target: anchor, isIntersecting: ratio > 0, intersectionRatio: ratio,
      } as IntersectionObserverEntry], this as unknown as IntersectionObserver);
    }
    observe() {}
    disconnect() {}
  }
  Object.defineProperty(globalThis, "IntersectionObserver", { value: Observer, configurable: true });
  t.after(() => { Reflect.deleteProperty(globalThis, "IntersectionObserver"); });
  const life = new AbortController();
  const visits: AbortSignal[] = [];
  scrollScenes(life.signal)(anchor, (_, signal) => visits.push(signal), .2);
  report(.1);
  assert.equal(visits.length, 0);
  report(.3);
  assert.equal(visits.length, 1);
  report(.1);
  report(.4);
  assert.equal(visits.length, 1);
  report(0);
  assert.ok(visits[0].aborted);
  report(.3);
  assert.equal(visits.length, 2);
  life.abort();
  assert.ok(visits[1].aborted);
  report(.3);
  assert.equal(visits.length, 2);
});
