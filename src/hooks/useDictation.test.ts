import { beforeEach, describe, expect, it, vi } from "vitest";

import { b64TooLarge, DEFAULT_STT_MODEL, MAX_AUDIO_B64_CHARS, errText } from "./useDictation";
import { agentTranscribe, sttModelOf, toSttConfig, chatModels, isChatModel, DEFAULT_AGENT_SETTINGS } from "../lib/agent";

// Mock the Tauri IPC boundary — the transcription wrapper must send exactly the
// argument names the Rust command `agent_transcribe(provider, audio_b64, mime, prompt)`
// reads (Tauri 2 camelCases them), or the invoke fails at runtime.
const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}));

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(" spoken words ");
});

describe("dictation helpers", () => {
  it("caps at the same 24 MB the backend enforces (4 base64 chars are 3 bytes)", () => {
    expect(MAX_AUDIO_B64_CHARS).toBe(32_000_000);
    expect(b64TooLarge("A".repeat(32_000_000))).toBe(false);
    expect(b64TooLarge("A".repeat(32_000_001))).toBe(true);
  });

  it("keeps the frontend default STT model in step with the backend's", () => {
    expect(DEFAULT_STT_MODEL).toBe("whisper-1");
    expect(sttModelOf({ sttModel: "" })).toBe("whisper-1");
    expect(sttModelOf({ sttModel: "  whisper-large-v3  " })).toBe("whisper-large-v3");
  });

  it("builds the STT config from chat settings: same endpoint and key, its own model", () => {
    const s = { ...DEFAULT_AGENT_SETTINGS, baseUrl: "https://api.groq.com/openai/v1", apiKey: "gsk", model: "llama-3", sttModel: "whisper-large-v3" };
    expect(toSttConfig(s)).toEqual({ kind: "openai", base_url: "https://api.groq.com/openai/v1", model: "whisper-large-v3", api_key: "gsk" });
    expect(toSttConfig(s, "whisper-1").model).toBe("whisper-1");
  });

  it("works with no chat model set, like the backend does", () => {
    const s = { ...DEFAULT_AGENT_SETTINGS, model: "", sttModel: "" };
    expect(toSttConfig(s)).toEqual({ kind: "openai", base_url: s.baseUrl, model: "whisper-1", api_key: null });
  });

  it("normalises invoke errors to one line", () => {
    expect(errText(new Error("provider returned 401"))).toBe("provider returned 401");
    expect(errText("provider returned 404")).toBe("provider returned 404");
    expect(errText(undefined)).toBe("Transcription failed.");
  });

  it("still hides audio and whisper ids from the chat picker", () => {
    const ids = ["whisper-large-v3", "llama-3.3-70b", "playai-tts", "distil-whisper-large-v3-en"];
    expect(chatModels(ids)).toEqual(["llama-3.3-70b"]);
    expect(isChatModel("whisper-1")).toBe(false);
  });

  it("forwards the multipart fields the backend builds its form from", async () => {
    const cfg = { kind: "openai" as const, base_url: "https://x/v1", model: "whisper-1", api_key: "k" };
    await agentTranscribe(cfg, "QUJD", "audio/webm", "hint");
    expect(invoke).toHaveBeenCalledWith("agent_transcribe", { provider: cfg, audioB64: "QUJD", mime: "audio/webm", prompt: "hint" });
    await agentTranscribe(cfg, "QUJD", "audio/webm");
    expect(invoke).toHaveBeenLastCalledWith("agent_transcribe", { provider: cfg, audioB64: "QUJD", mime: "audio/webm", prompt: null });
  });
});
