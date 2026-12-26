//! A speaking server of its own, apart from the one that recognizes speech:
//! what "Test connection" in the TTS tab asks it.
//!
//! Any server with OpenAI's `POST /v1/audio/speech` can speak (see
//! [`crate::remote`]). What differs between them is how they say what they
//! have. A VoxCtrl server lists its engines and voices in one answer. Others
//! list models at `/v1/models`, and voices, for which there is no standard, at
//! one of a few places or nowhere. So everything here is optional to a server:
//! what it does not list, the user types in.

use std::time::Duration;

use serde_json::Value;

use crate::remote::{api_url, blocking_client, check_server_tts, error_message, signed, ServerLink};

const CHECK_TIMEOUT: Duration = Duration::from_secs(8);
/// A server that loads models on demand may load one to list its voices.
const VOICES_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct SpeechModel {
    pub id: String,
    pub name: String,
    /// It speaks, as far as its name or description tells. A server can list
    /// chat and recognition models beside it.
    pub likely_speech: bool,
    /// Voices listed together with the model.
    pub voices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct SpeechServerCheck {
    /// The server answered and did not turn the key away.
    pub ok: bool,
    /// What to tell the user.
    pub message: String,
    /// Likely speech models first. Empty when the server lists none.
    pub models: Vec<SpeechModel>,
}

impl SpeechServerCheck {
    fn failed(message: impl Into<String>) -> Self {
        Self { message: message.into(), ..Default::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct SpeechVoices {
    /// Empty when the server has no list; then the name is typed in.
    pub voices: Vec<String>,
    /// Why there is no list, for the user. Empty when there is one.
    pub message: String,
}

/// Why a request got no answer at all, in words for the user.
fn no_answer(e: &reqwest::Error) -> String {
    if voxctrl_pairing::is_certificate_mismatch(e) {
        voxctrl_pairing::CERTIFICATE_MISMATCH_HELP.into()
    } else if e.is_builder() {
        "That is not a valid address. It should look like http://my-server:8000/v1.".into()
    } else if e.is_connect() {
        "Could not connect to the server. Check the address, and that the server is running.".into()
    } else if e.is_timeout() {
        "The server did not answer in time.".into()
    } else {
        "The request to the server failed.".into()
    }
}

/// Ask a speaking server what it is and what it has. Never an error: every way
/// this can go wrong is something to show the user. Blocking.
pub fn check_speech_server(link: &ServerLink) -> SpeechServerCheck {
    if link.endpoint.trim().is_empty() {
        return SpeechServerCheck::failed("Enter the server's address first.");
    }
    let client = match blocking_client(link, CHECK_TIMEOUT) {
        Ok(c) => c,
        Err(e) => return SpeechServerCheck::failed(format!("{e:#}")),
    };
    let response = match signed(client.get(api_url(&link.endpoint, "models")), link).send() {
        Ok(r) => r,
        Err(e) => return SpeechServerCheck::failed(no_answer(&e)),
    };
    let status = response.status().as_u16();
    let body = response.bytes().unwrap_or_default();
    if matches!(status, 401 | 403) {
        if let Some(why) = error_message(&body) {
            return SpeechServerCheck::failed(format!("The server refused (HTTP {status}): {why}"));
        }
        return SpeechServerCheck::failed(if link.api_key.as_deref().unwrap_or("").trim().is_empty() {
            format!("The server wants an API key (HTTP {status}).")
        } else {
            format!("The server rejected the API key (HTTP {status}).")
        });
    }

    // A VoxCtrl server says more about its voices than its model list does.
    let own = check_server_tts(link);
    if own.available {
        let models = own
            .engines
            .into_iter()
            .map(|e| SpeechModel { id: e.id, name: e.name, likely_speech: true, voices: e.voices })
            .collect();
        return SpeechServerCheck { ok: true, message: format!("Connected. {}", own.message), models };
    }

    let models = if (200..300).contains(&status) { parse_models(&body) } else { Vec::new() };
    let speech = models.iter().filter(|m| m.likely_speech).count();
    let message = match (models.len(), speech) {
        (0, _) if status >= 500 => {
            let why = error_message(&body).map(|m| format!(": {m}")).unwrap_or_else(|| ".".into());
            return SpeechServerCheck::failed(format!("The server answered with an error (HTTP {status}){why}"));
        }
        (0, _) => "Connected, but the server does not list its models. Type the model and voice it should use, then \
                   press Test TTS."
            .to_string(),
        (_, 0) => {
            "Connected. None of the server's models is clearly a speech model, so pick the right one below.".into()
        }
        (_, 1) => "Connected. Found 1 speech model.".into(),
        (_, n) => format!("Connected. Found {n} speech models."),
    };
    SpeechServerCheck { ok: true, message, models }
}

/// The voices the server has for `model`. Blocking, for as long as a server
/// takes to load the model.
pub fn list_speech_voices(link: &ServerLink, model: &str) -> SpeechVoices {
    let none = |message: String| SpeechVoices { voices: Vec::new(), message };
    let client = match blocking_client(link, VOICES_TIMEOUT) {
        Ok(c) => c,
        Err(e) => return none(format!("{e:#}")),
    };
    // audio.cpp, Kokoro-FastAPI and others have the first, a few the second.
    for path in ["audio/voices", "voices"] {
        let mut request = signed(client.get(api_url(&link.endpoint, path)), link);
        if !model.trim().is_empty() {
            request = request.query(&[("model", model.trim())]);
        }
        let response = match request.send() {
            Ok(r) => r,
            Err(e) => return none(no_answer(&e)),
        };
        if !response.status().is_success() {
            continue;
        }
        let voices = response.bytes().map(|b| parse_voices(&b)).unwrap_or_default();
        if !voices.is_empty() {
            return SpeechVoices { voices, message: String::new() };
        }
    }
    none(
        "The server does not list its voices. Type the name of the one to use, or leave it blank for the default."
            .into(),
    )
}

fn text<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| value.get(k)?.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

/// `{"data": [{"id": …}]}` as OpenAI has it, or a bare list. Speech models
/// first, otherwise in the server's order.
fn parse_models(body: &[u8]) -> Vec<SpeechModel> {
    let value: Value = serde_json::from_slice(body).unwrap_or_default();
    let list = value.get("data").or_else(|| value.get("models")).unwrap_or(&value);
    let mut models: Vec<SpeechModel> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry.as_str().or_else(|| text(entry, &["id", "name"]))?;
            Some(SpeechModel {
                id: id.to_string(),
                name: text(entry, &["name"]).unwrap_or(id).to_string(),
                likely_speech: speaks(id, entry),
                voices: entry.get("voices").map(voice_names).unwrap_or_default(),
            })
        })
        .collect();
    models.sort_by_key(|m| !m.likely_speech);
    models
}

/// Whether a listed model makes speech, from what the server says about it or,
/// failing that, its name. Only used to sort and to pick a first choice.
fn speaks(id: &str, entry: &Value) -> bool {
    let task = text(entry, &["task", "type"]).unwrap_or("").to_ascii_lowercase();
    if ["text-to-speech", "text_to_speech", "tts"].contains(&task.as_str()) {
        return true;
    }
    let id = id.to_ascii_lowercase();
    let words: Vec<&str> = id.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let hears = ["whisper", "transcri", "speech-to-text", "parakeet"].iter().any(|w| id.contains(w))
        || words.iter().any(|w| ["stt", "asr"].contains(w));
    let names = ["tts", "speech", "kokoro", "orpheus", "chatterbox", "cosyvoice", "vibevoice", "voxcpm", "zonos"];
    !hears && (names.iter().any(|n| id.contains(n)) || words.iter().any(|w| ["piper", "bark", "voice"].contains(w)))
}

/// The names in any of the shapes servers list voices in: strings, or objects
/// with an id; bare, or under `voices` or `data`.
fn parse_voices(body: &[u8]) -> Vec<String> {
    let value: Value = serde_json::from_slice(body).unwrap_or_default();
    match value.get("voices").or_else(|| value.get("data")) {
        Some(list) => voice_names(list),
        None if value.is_array() => voice_names(&value),
        None => Vec::new(),
    }
}

fn voice_names(list: &Value) -> Vec<String> {
    let mut names: Vec<String> = match list {
        Value::Array(entries) => entries
            .iter()
            .filter_map(|v| v.as_str().or_else(|| text(v, &["id", "voice_id", "name"])))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        Value::Object(map) => map.keys().cloned().collect(),
        _ => Vec::new(),
    };
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<String>>>;

    /// A server that answers each path with what `answer` says. Returns its
    /// address and the requests it got, headers included.
    fn serve(answer: impl Fn(&str) -> (u16, &'static str) + Send + 'static) -> (String, Seen) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen = Seen::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                        _ => break,
                    }
                }
                let request = String::from_utf8_lossy(&request).to_string();
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                log.lock().unwrap().push(request);
                let (status, body) = answer(&path);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (address, seen)
    }

    fn link(endpoint: &str) -> ServerLink {
        ServerLink { endpoint: endpoint.into(), ..Default::default() }
    }

    #[test]
    fn a_plain_server_lists_its_models_with_the_speaking_ones_first() {
        let (address, seen) = serve(|path| match path {
            "/v1/models" => (200, r#"{"data": [{"id": "qwen4-35b"}, {"id": "whisper-1"}, {"id": "qwen3-tts-0.6b"}]}"#),
            _ => (404, "not found"),
        });
        let check = check_speech_server(&ServerLink { api_key: Some("k1".into()), ..link(&address) });
        assert!(check.ok);
        assert_eq!(check.message, "Connected. Found 1 speech model.");
        let ids: Vec<_> = check.models.iter().map(|m| (m.id.as_str(), m.likely_speech)).collect();
        assert_eq!(ids, vec![("qwen3-tts-0.6b", true), ("qwen4-35b", false), ("whisper-1", false)]);
        let seen = seen.lock().unwrap();
        assert!(seen[0].to_lowercase().contains("authorization: bearer k1"), "{}", seen[0]);
        // Another maker's server is not told which computer this is.
        assert!(!seen.iter().any(|r| r.to_lowercase().contains("x-voxctrl-client")));
    }

    #[test]
    fn a_voxctrl_server_is_recognized_and_its_engines_are_the_models() {
        let (address, _) = serve(|path| match path {
            "/v1/audio/speech" => (
                200,
                r#"{"available": true, "engine": "piper", "voice": "amy", "engines": [
                    {"id": "piper", "name": "Piper", "voices": ["amy", "joe"], "default_voice": "amy"}]}"#,
            ),
            _ => (200, r#"{"data": [{"id": "whisper-1"}]}"#),
        });
        let check = check_speech_server(&link(&address));
        assert!(check.ok);
        assert_eq!(check.models.len(), 1);
        assert_eq!(check.models[0].voices, vec!["amy", "joe"]);
    }

    #[test]
    fn what_went_wrong_is_said_plainly() {
        let (address, _) = serve(|_| (401, ""));
        assert_eq!(check_speech_server(&link(&address)).message, "The server wants an API key (HTTP 401).");
        let with_key = ServerLink { api_key: Some("bad".into()), ..link(&address) };
        assert_eq!(check_speech_server(&with_key).message, "The server rejected the API key (HTTP 401).");

        let (address, _) = serve(|_| (403, r#"{"error": {"message": "private mode"}}"#));
        assert_eq!(check_speech_server(&link(&address)).message, "The server refused (HTTP 403): private mode");

        let (address, _) = serve(|_| (502, ""));
        let check = check_speech_server(&link(&address));
        assert!(!check.ok && check.message.contains("HTTP 502"), "{}", check.message);

        assert!(check_speech_server(&link("http://127.0.0.1:1")).message.contains("Could not connect"));
        assert!(check_speech_server(&link("not an address")).message.contains("not a valid address"));
        assert!(!check_speech_server(&link(" ")).ok);
    }

    #[test]
    fn a_server_that_lists_nothing_can_still_be_used_by_typing_the_names() {
        let (address, _) = serve(|_| (404, "nope"));
        let check = check_speech_server(&link(&address));
        assert!(check.ok && check.models.is_empty());
        assert!(check.message.contains("Type the model"), "{}", check.message);
        let voices = list_speech_voices(&link(&address), "m");
        assert!(voices.voices.is_empty() && voices.message.contains("Type the name"));
    }

    #[test]
    fn voices_are_asked_for_by_model_and_found_at_either_place() {
        let (address, seen) = serve(|path| match path.split('?').next().unwrap() {
            "/v1/audio/voices" => (200, r#"{"voices": ["butler", "modern"]}"#),
            _ => (404, ""),
        });
        assert_eq!(list_speech_voices(&link(&address), "org/my tts").voices, vec!["butler", "modern"]);
        let line = seen.lock().unwrap()[0].lines().next().unwrap().to_string();
        assert!(line.contains("model=org%2Fmy+tts") || line.contains("model=org%2Fmy%20tts"), "{line}");

        let (address, _) = serve(|path| match path.split('?').next().unwrap() {
            "/v1/voices" => (200, r#"{"data": [{"id": "a1", "name": "Amy"}]}"#),
            _ => (404, ""),
        });
        assert_eq!(list_speech_voices(&link(&address), "").voices, vec!["a1"]);
    }

    #[test]
    fn voice_lists_are_read_in_every_common_shape() {
        for body in [
            r#"["a", "b"]"#,
            r#"{"voices": ["a", "b", "a"]}"#,
            r#"{"voices": [{"voice_id": "a"}, {"name": "b"}]}"#,
            r#"{"voices": {"a": {}, "b": {}}}"#,
            r#"{"data": [{"id": "a", "name": "Amy"}, {"id": "b"}]}"#,
        ] {
            assert_eq!(parse_voices(body.as_bytes()), vec!["a", "b"], "{body}");
        }
        assert!(parse_voices(b"<html>").is_empty());
        assert!(parse_voices(br#"{"error": "no"}"#).is_empty());
    }

    #[test]
    fn speech_models_are_told_from_the_others() {
        let by_name = |id| speaks(id, &Value::Null);
        for id in ["tts-1-hd", "hexgrad/Kokoro-82M", "qwen3-tts-0.6b", "melotts", "en-piper", "speech-02"] {
            assert!(by_name(id), "{id}");
        }
        for id in
            ["whisper-large-v3", "gpt-4o-transcribe", "qwen4-35b", "speech-to-text", "voice-asr", "invoice-reader"]
        {
            assert!(!by_name(id), "{id}");
        }
        assert!(speaks("sesame", &serde_json::json!({"task": "text-to-speech"})));
    }
}
