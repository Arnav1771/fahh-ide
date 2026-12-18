/**
 * The mic button's logic: records from the browser, encodes the take as base64 and
 * transcribes it through `agentTranscribe` (src-tauri/src/agent/stt.rs). The transcript
 * lands in the prompt box for the user to edit — it is never sent to the model on its own,
 * and neither the audio nor the text is stored anywhere.
 *
 * Recording itself is the platform's (MediaRecorder), so the tests only cover the pure
 * helpers; the rest is exercised by hand in the app.
 */
import { useCallback, useRef, useState } from "react";

import { agentTranscribe, toSttConfig } from "../lib/agent";
import { useAgentStore } from "../store/agentStore";

/** The STT model used when none is picked, kept in step with the backend's default. */
export const DEFAULT_STT_MODEL = "whisper-1";

/** The same ~24 MB cap as the backend (MAX_AUDIO_BYTES), in base64 chars: 4 chars are 3 bytes. */
export const MAX_AUDIO_B64_CHARS = Math.ceil((24_000_000 / 3) * 4);

/** Whether a base64 recording is over the cap (and would be refused at upload time anyway). */
export const b64TooLarge = (audioB64: string): boolean => audioB64.length > MAX_AUDIO_B64_CHARS;

/** An invoke rejection's message, whatever shape it arrives in; empty or unknown becomes a plain failure line. */
export const errText = (e: unknown): string => {
  const m = (e instanceof Error ? e.message : e == null ? "" : String(e)).trim();
  return m || "Transcription failed.";
};

type State =
  | { phase: "idle" }
  | { phase: "recording" }
  | { phase: "transcribing" }
  | { phase: "error"; msg: string };

/** Records one take and calls back with its transcript. */
export function useDictation(onTranscript: (text: string) => void) {
  const [state, setState] = useState<State>({ phase: "idle" });
  // Held across the async steps so `stop` can reach the same take `start` began.
  const recorder = useRef<MediaRecorder | null>(null);
  const chunks = useRef<Blob[]>([]);
  const mime = useRef<string>("audio/webm");

  const start = useCallback(() => {
    if (recorder.current) return; // one take at a time
    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
      setState({ phase: "error", msg: "Voice input needs microphone access (it runs in the desktop app)." });
      return;
    }
    void navigator.mediaDevices
      .getUserMedia({ audio: true })
      .then((stream) => {
        // The browser picks the container it can actually mux; Safari gives mp4/aac.
        const preferred = ["audio/webm;codecs=opus", "audio/webm", "audio/mp4", "audio/ogg;codecs=opus"].find(
          (m) => typeof MediaRecorder !== "undefined" && MediaRecorder.isTypeSupported(m),
        );
        const rec = new MediaRecorder(stream, preferred ? { mimeType: preferred } : undefined);
        mime.current = rec.mimeType || "audio/webm";
        chunks.current = [];
        rec.ondataavailable = (e) => {
          if (e.data.size > 0) chunks.current.push(e.data);
        };
        rec.onstop = () => {
          for (const t of stream.getTracks()) t.stop(); // release the mic light at once
          const blob = new Blob(chunks.current, { type: mime.current });
          if (!blob.size) {
            setState({ phase: "error", msg: "Nothing was recorded. Try again." });
            return;
          }
          const reader = new FileReader();
          reader.onerror = () => setState({ phase: "error", msg: "Could not read the recording." });
          reader.onload = () => {
            const dataUrl = String(reader.result ?? "");
            const audioB64 = dataUrl.slice(dataUrl.indexOf(",") + 1);
            if (!audioB64 || b64TooLarge(audioB64)) {
              setState({ phase: "error", msg: "The recording is too large (over ~24 MB). Record a shorter piece." });
              return;
            }
            setState({ phase: "transcribing" });
            const settings = useAgentStore.getState().settings;
            const model = settings.sttModel.trim() || DEFAULT_STT_MODEL;
            agentTranscribe(toSttConfig(settings, model), audioB64, mime.current.split(";")[0])
              .then((text) => {
                setState({ phase: "idle" });
                const t = text.trim();
                if (t) onTranscript(t);
              })
              .catch((e) => setState({ phase: "error", msg: errText(e) }));
          };
          reader.readAsDataURL(blob);
        };
        recorder.current = rec;
        rec.start();
        setState({ phase: "recording" });
      })
      .catch((e) => {
        const name = e instanceof DOMException ? e.name : "";
        setState({
          phase: "error",
          msg: name === "NotAllowedError" ? "Microphone access was denied. Allow it for Fahh and try again." : `Could not open the microphone: ${errText(e)}`,
        });
      });
  }, [onTranscript]);

  const stop = useCallback(() => {
    // onstop does the encode/transcribe; the recorder is only cleared there.
    recorder.current?.state === "recording" ? recorder.current.stop() : setState({ phase: "idle" });
  }, []);

  const reset = useCallback(() => setState({ phase: "idle" }), []);
  return { state, start, stop, reset };
}
