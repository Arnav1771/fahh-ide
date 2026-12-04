/**
 * Discord-style presence for the status bar: Active while you are working, Idle after a few quiet
 * minutes, Offline after a long quiet spell. Pure and clock-injected so it is testable; the status bar
 * feeds it keyboard / pointer input.
 */
export type PresenceState = "active" | "idle" | "offline";

export const IDLE_AFTER_MS = 5 * 60_000;
export const OFFLINE_AFTER_MS = 30 * 60_000;

export interface Presence {
  state: PresenceState;
  /** When the current state began: the start of this working run, or the moment it went idle / offline. */
  since: number;
}

export interface PresenceTracker {
  /** Call on any input (key, click, scroll, mouse move). */
  touch(now: number): void;
  read(now: number): Presence;
}

export function createPresenceTracker(start: number, idleMs = IDLE_AFTER_MS, offlineMs = OFFLINE_AFTER_MS): PresenceTracker {
  let lastInput = start;
  let runStart = start;
  return {
    touch(now) {
      if (now < lastInput) return; // a clock that stepped back must not erase the run
      if (now - lastInput >= idleMs) runStart = now; // coming back from idle / offline starts a new run
      lastInput = now;
    },
    read(now) {
      const gap = now - lastInput;
      if (gap >= offlineMs) return { state: "offline", since: lastInput + offlineMs };
      if (gap >= idleMs) return { state: "idle", since: lastInput + idleMs };
      return { state: "active", since: runStart };
    },
  };
}

export const PRESENCE_LABEL: Record<PresenceState, string> = { active: "Active", idle: "Idle", offline: "Offline" };

export function presenceHint(state: PresenceState): string {
  if (state === "active") return "Typing, clicking or scrolling keeps you active.";
  if (state === "idle") return `No input for ${IDLE_AFTER_MS / 60_000} minutes.`;
  return `No input for ${OFFLINE_AFTER_MS / 60_000} minutes.`;
}
