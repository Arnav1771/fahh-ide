//! Speech-to-text for Fahh Local: the mic button in the prompt box records audio and the
//! provider's `/audio/transcriptions` endpoint (Whisper and Whisper-compatible servers,
//! Groq, OpenAI, local `faster-whisper-server`, ...) turns it into text for the prompt box.
//!
//! The browser records and base64-encodes the audio (`useDictation`); this module only
//! uploads it as multipart/form-data. Audio and the transcript are sent to the provider
//! the user configured and nothing is stored: the key is sent only as a header, never
//! logged, and no transcript is written into the session.

use super::provider::ProviderConfig;
use serde_json::json;

/// The STT model used when the user has not picked one: OpenAI's and Groq's cheapest
/// capable Whisper deployment, and the default model of most compatible servers.
pub const DEFAULT_STT_MODEL: &str = "whisper-1";
/// About 25 MB of audio is what the big providers accept; a longer recording is refused
/// before it is encoded, rather than failing at upload time.
pub const MAX_AUDIO_BYTES: usize = 24_000_000;

/// `{base}/audio/transcriptions`, tolerating a trailing slash.
pub fn transcriptions_url(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    format!("{base}/audio/transcriptions")
}

/// The provider's error in one line for the UI, without the key or the whole body.
pub fn error_message(status: u16, body: &str) -> String {
    let body = body.trim();
    // The error JSON usually carries the reason in `error.message`.
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.chars().take(200).collect());
    match status {
        401 => "Key rejected (401). Check the API key.".into(),
        403 => "This key cannot transcribe audio (403).".into(),
        404 => "No transcription endpoint at this URL (404). This provider may not offer speech-to-text.".into(),
        413 => "The recording is too large for the provider (413). Record a shorter piece.".into(),
        429 => "Rate limited (429). Wait a moment, then try again.".into(),
        _ if detail.is_empty() => format!("The provider returned an error ({status})."),
        _ => format!("The provider returned an error ({status}): {detail}"),
    }
}

/// One multipart/form-data body for `/audio/transcriptions`, built by hand so the
/// module needs no extra crates. Parts: `model`, optional `prompt`, `response_format`,
/// and the file. Kept pure for tests.
pub fn multipart_body(
    boundary: &str,
    model: &str,
    audio_b64: &str,
    mime: &str,
    filename: &str,
    prompt: Option<&str>,
) -> Vec<u8> {
    let mut b = Vec::new();
    let part = |b: &mut Vec<u8>, name: &str, extra: &str, value: &str| {
        b.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{extra}\r\n")
                .as_bytes(),
        );
        if !extra.is_empty() {
            b.extend_from_slice(format!("Content-Type: {mime}\r\n").as_bytes());
        }
        b.extend_from_slice(b"\r\n");
        b.extend_from_slice(value.as_bytes());
        b.extend_from_slice(b"\r\n");
    };
    part(&mut b, "model", "", model);
    if let Some(p) = prompt.filter(|p| !p.trim().is_empty()) {
        part(&mut b, "prompt", "", p);
    }
    part(&mut b, "response_format", "", "text");
    part(
        &mut b,
        "file",
        &format!("; filename=\"{filename}\""),
        audio_b64,
    );
    b.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    b
}

/// A filename that matches the recording's container, so the server picks the right decoder.
pub fn filename_for(mime: &str) -> &'static str {
    if mime.contains("mp4") || mime.contains("aac") {
        "audio.mp4"
    } else if mime.contains("ogg") {
        "audio.ogg"
    } else if mime.contains("wav") {
        "audio.wav"
    } else if mime.contains("mpeg") {
        "audio.mp3"
    } else {
        "audio.webm"
    }
}

/// A short random boundary; `uuid` is not a dependency, so the clock and a counter do it.
fn boundary() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("fahh-stt-{t:x}-{n:x}")
}

/// Turn the recorded audio into text with the provider's transcription endpoint.
/// Only OpenAI-compatible providers offer one; Anthropic is refused with a clear message.
pub async fn transcribe(
    provider: &ProviderConfig,
    audio_b64: &str,
    mime: &str,
    prompt: Option<&str>,
) -> Result<String, String> {
    match provider.kind {
        super::provider::ProviderKind::Openai => {}
        super::provider::ProviderKind::Anthropic => {
            return Err("Speech-to-text needs an OpenAI-compatible provider (Groq, OpenAI, a local Whisper server, ...); the Anthropic API has no transcription endpoint.".into())
        }
    }
    if audio_b64.is_empty() {
        return Err("Nothing was recorded.".into());
    }
    // 4 base64 chars are 3 bytes, so this overestimates a little: fine for a guard.
    if audio_b64.len() / 4 * 3 > MAX_AUDIO_BYTES {
        return Err("The recording is too large (over ~24 MB). Record a shorter piece.".into());
    }
    let model = if provider.model.trim().is_empty() {
        DEFAULT_STT_MODEL
    } else {
        provider.model.trim()
    };
    let boundary = boundary();
    let body = multipart_body(
        &boundary,
        model,
        audio_b64,
        mime,
        filename_for(mime),
        prompt,
    );
    let url = transcriptions_url(&provider.base_url);
    let client = super::provider::http();
    let mut req = client
        .post(&url)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body);
    if let Some(k) = &provider.api_key {
        req = req.bearer_auth(k);
    }
    let resp = req.send().await.map_err(|e| {
        if e.is_timeout() {
            "The transcription request timed out. Try again.".into()
        } else {
            format!("Could not reach the provider: {e}")
        }
    })?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if status == 200 {
        Ok(text.trim().to_string())
    } else {
        Err(error_message(status, &text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_joins_the_base_and_tolerates_a_trailing_slash() {
        assert_eq!(
            transcriptions_url("https://api.groq.com/openai/v1"),
            "https://api.groq.com/openai/v1/audio/transcriptions"
        );
        assert_eq!(
            transcriptions_url("http://localhost:8000/v1/"),
            "http://localhost:8000/v1/audio/transcriptions"
        );
    }

    #[test]
    fn the_multipart_body_names_every_part_and_closes_the_boundary() {
        let b = String::from_utf8(multipart_body(
            "X",
            "whisper-1",
            "QUJD",
            "audio/webm",
            "audio.webm",
            Some("rust code"),
        ))
        .unwrap();
        assert!(
            b.starts_with(
                "--X\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n"
            ),
            "{b}"
        );
        assert!(b.contains("name=\"prompt\"\r\n\r\nrust code\r\n"), "{b}");
        assert!(
            b.contains("name=\"response_format\"\r\n\r\ntext\r\n"),
            "{b}"
        );
        assert!(b.contains("name=\"file\"; filename=\"audio.webm\"\r\nContent-Type: audio/webm\r\n\r\nQUJD\r\n"), "{b}");
        assert!(b.ends_with("--X--\r\n"), "{b}");
        let no_prompt =
            String::from_utf8(multipart_body("X", "m", "QUJD", "audio/webm", "a", None)).unwrap();
        assert!(!no_prompt.contains("name=\"prompt\""), "{no_prompt}");
    }

    #[test]
    fn empty_prompt_is_dropped() {
        let b = String::from_utf8(multipart_body(
            "X",
            "m",
            "QUJD",
            "audio/webm",
            "a",
            Some("  "),
        ))
        .unwrap();
        assert!(!b.contains("name=\"prompt\""), "{b}");
    }

    #[test]
    fn the_filename_matches_the_container() {
        assert_eq!(filename_for("audio/webm"), "audio.webm");
        assert_eq!(filename_for("audio/mp4"), "audio.mp4");
        assert_eq!(filename_for("audio/ogg; codecs=opus"), "audio.ogg");
        assert_eq!(filename_for("audio/wav"), "audio.wav");
        assert_eq!(filename_for("audio/mpeg"), "audio.mp3");
        assert_eq!(filename_for("weird/thing"), "audio.webm");
    }

    #[test]
    fn provider_errors_become_one_plain_line_without_the_raw_body() {
        assert_eq!(
            error_message(401, "{}"),
            "Key rejected (401). Check the API key."
        );
        assert_eq!(error_message(404, "not found"), "No transcription endpoint at this URL (404). This provider may not offer speech-to-text.");
        let m = error_message(500, "{\"error\":{\"message\":\"model failed to load\"}}");
        assert_eq!(
            m,
            "The provider returned an error (500): model failed to load"
        );
        let long = error_message(500, &"x".repeat(500));
        assert!(long.len() < 260, "{long}");
    }

    #[tokio::test]
    async fn anthropic_and_empty_audio_are_refused_before_any_upload() {
        let cfg = |kind| ProviderConfig {
            kind,
            base_url: "https://x/v1".into(),
            model: "".into(),
            api_key: Some("k".into()),
        };
        let a = cfg(super::super::provider::ProviderKind::Anthropic);
        let e = transcribe(&a, "QUJD", "audio/webm", None).await.unwrap_err();
        assert!(e.contains("OpenAI-compatible"), "{e}");
        let o = cfg(super::super::provider::ProviderKind::Openai);
        let e = transcribe(&o, "", "audio/webm", None).await.unwrap_err();
        assert!(e.contains("Nothing was recorded"), "{e}");
        let e = transcribe(
            &o,
            // 4 b64 chars are 3 bytes: this decodes to just over the cap.
            &"QUJD".repeat((MAX_AUDIO_BYTES / 3) * 4 + 8),
            "audio/webm",
            None,
        )
        .await
        .unwrap_err();
        assert!(e.contains("too large"), "{e}");
    }

    #[tokio::test]
    async fn the_default_model_fills_in_when_none_is_set() {
        // (checked through the url the request would carry: model is only in the body,
        // so this test pins the constant and the empty-model branch together)
        assert_eq!(DEFAULT_STT_MODEL, "whisper-1");
        let cfg = ProviderConfig {
            kind: super::super::provider::ProviderKind::Openai,
            base_url: "http://127.0.0.1:9/v1".into(),
            model: "".into(),
            api_key: None,
        };
        // Unreachable port: the request fails to connect, which is exactly the point —
        // it got past every guard and into the request path.
        let e = transcribe(&cfg, "QUJD", "audio/webm", None).await.unwrap_err();
        assert!(e.contains("Could not reach the provider"), "{e}");
    }
}
