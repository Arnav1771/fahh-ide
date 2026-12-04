import { describe, expect, it } from "vitest";
import { createPresenceTracker, IDLE_AFTER_MS, OFFLINE_AFTER_MS } from "./presence";

const T0 = 1_000_000;

describe("presence", () => {
  it("starts active, with the run beginning at the start", () => {
    const p = createPresenceTracker(T0);
    expect(p.read(T0)).toEqual({ state: "active", since: T0 });
    expect(p.read(T0 + 60_000)).toEqual({ state: "active", since: T0 });
  });

  it("input inside the idle window keeps the same run going", () => {
    const p = createPresenceTracker(T0);
    p.touch(T0 + 2 * 60_000);
    p.touch(T0 + 6 * 60_000);
    expect(p.read(T0 + 7 * 60_000)).toEqual({ state: "active", since: T0 });
  });

  it("goes idle after the quiet window, counting from the moment it went idle", () => {
    const p = createPresenceTracker(T0);
    p.touch(T0 + 10_000);
    expect(p.read(T0 + 10_000 + IDLE_AFTER_MS - 1).state).toBe("active");
    expect(p.read(T0 + 10_000 + IDLE_AFTER_MS)).toEqual({ state: "idle", since: T0 + 10_000 + IDLE_AFTER_MS });
  });

  it("goes offline after the long quiet spell", () => {
    const p = createPresenceTracker(T0);
    expect(p.read(T0 + OFFLINE_AFTER_MS - 1).state).toBe("idle");
    expect(p.read(T0 + OFFLINE_AFTER_MS)).toEqual({ state: "offline", since: T0 + OFFLINE_AFTER_MS });
    expect(p.read(T0 + OFFLINE_AFTER_MS + 3_600_000).since).toBe(T0 + OFFLINE_AFTER_MS);
  });

  it("coming back from idle or offline starts a fresh active run", () => {
    const p = createPresenceTracker(T0);
    const back = T0 + 3_600_000;
    p.touch(back);
    expect(p.read(back + 1000)).toEqual({ state: "active", since: back });
  });

  it("a clock that steps backwards does not erase the run", () => {
    const p = createPresenceTracker(T0);
    p.touch(T0 + 60_000);
    p.touch(T0 + 10_000);
    expect(p.read(T0 + 61_000)).toEqual({ state: "active", since: T0 });
  });
});
