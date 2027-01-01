//! Bundled models.dev catalog.
//!
//! Mirrors Magpie's offline models.dev snapshot so the provider host and the
//! desktop UI have a primary model directory even when models.dev is
//! unreachable. The provider host reads the unpacked JSON file by path.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use flate2::read::GzDecoder;
use serde_json::Value;

const BUNDLED_GZ: &[u8] = include_bytes!("../assets/models-dev/api.json.gz");

/// Normalized metadata for one models.dev model entry.
#[derive(Debug, Clone, Default)]
pub struct ModelMeta {
    pub input_types: Vec<String>,
    pub output_types: Vec<String>,
    pub capabilities: Vec<String>,
    pub kind: Option<String>,
}

impl ModelMeta {
    pub fn accepts_image(&self) -> bool {
        self.input_types.iter().any(|value| value == "image")
    }
}

struct CatalogIndex {
    exact: HashMap<String, ModelMeta>,
    bare: HashMap<String, ModelMeta>,
}

static INDEX: OnceLock<Option<CatalogIndex>> = OnceLock::new();

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| item.trim().to_ascii_lowercase())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn bare_id(id: &str) -> String {
    let lower = id.trim().to_ascii_lowercase();
    lower.rsplit('/').next().unwrap_or(&lower).to_string()
}

fn has_word(id: &str, word: &str) -> bool {
    id.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == word)
}

fn names_video(id: &str) -> bool {
    has_word(id, "video")
        || has_word(id, "t2v")
        || has_word(id, "i2v")
        || [
            "sora", "veo", "kling", "seedance", "cogvideo", "hailuo", "runway", "pika", "vidu",
        ]
        .iter()
        .any(|marker| id.contains(marker))
}

fn names_image_generation(id: &str) -> bool {
    if names_video(id) {
        return false;
    }
    [
        "image",
        "imagen",
        "imagine",
        "dall-e",
        "dalle",
        "flux",
        "seedream",
        "cogview",
        "stable-diffusion",
        "sdxl",
        "wanx",
        "kolors",
        "hidream",
        "banana",
        "sensenova-u1",
        "midjourney",
    ]
    .iter()
    .any(|marker| id.contains(marker))
}

fn names_transcription(id: &str) -> bool {
    if id.starts_with("gpt-live-") || id.starts_with("gpt-realtime-") {
        return false;
    }
    [
        "whisper",
        "transcribe",
        "transcription",
        "asr",
        "sensevoice",
    ]
    .iter()
    .any(|marker| id.contains(marker))
}

fn names_speech(id: &str) -> bool {
    id.starts_with("tts-")
        || id.contains("-tts")
        || id.contains("text-to-speech")
        || id.contains("cosyvoice")
}

fn derive_meta(model_id: &str, raw: &Value) -> ModelMeta {
    let modalities = raw.get("modalities");
    let input_types = string_list(modalities.and_then(|value| value.get("input")));
    let output_types = string_list(modalities.and_then(|value| value.get("output")));
    let short = bare_id(model_id);
    let mut capabilities = Vec::new();
    if raw.get("tool_call").and_then(Value::as_bool) == Some(true) {
        capabilities.push("tools".to_string());
    }
    if raw.get("reasoning").and_then(Value::as_bool) == Some(true) {
        capabilities.push("reasoning".to_string());
    }
    if raw.get("structured_output").and_then(Value::as_bool) == Some(true) {
        capabilities.push("structured_output".to_string());
    }
    let output_has_video = output_types.iter().any(|value| value == "video");
    let output_has_image = output_types.iter().any(|value| value == "image");
    let output_has_text = output_types.iter().any(|value| value == "text");
    let video = output_has_video || names_video(&short);
    let image = !video
        && ((output_has_image && (!output_has_text || names_image_generation(&short)))
            || (output_types.is_empty() && names_image_generation(&short)));
    let transcription = names_transcription(&short);
    let speech = names_speech(&short);
    if image {
        capabilities.push("image_generation".to_string());
    }
    if video {
        capabilities.push("video_generation".to_string());
    }
    if transcription {
        capabilities.push("speech_to_text".to_string());
    }
    if speech {
        capabilities.push("text_to_speech".to_string());
    }
    let has_audio = input_types.iter().any(|value| value == "audio")
        || output_types.iter().any(|value| value == "audio");
    let kind = if video {
        Some("video".to_string())
    } else if image {
        Some("image".to_string())
    } else if transcription || speech || has_audio {
        Some("audio".to_string())
    } else {
        None
    };
    ModelMeta {
        input_types,
        output_types,
        capabilities,
        kind,
    }
}

fn merge_meta(target: &mut ModelMeta, incoming: &ModelMeta) {
    for value in &incoming.input_types {
        if !target.input_types.contains(value) {
            target.input_types.push(value.clone());
        }
    }
    for value in &incoming.output_types {
        if !target.output_types.contains(value) {
            target.output_types.push(value.clone());
        }
    }
    for value in &incoming.capabilities {
        if !target.capabilities.contains(value) {
            target.capabilities.push(value.clone());
        }
    }
    if incoming.kind.is_some() && (target.kind.is_none() || target.kind.as_deref() == Some("audio"))
    {
        target.kind.clone_from(&incoming.kind);
    }
}

fn load_index() -> Option<CatalogIndex> {
    let mut decoder = GzDecoder::new(BUNDLED_GZ);
    let mut bytes = Vec::new();
    decoder.read_to_end(&mut bytes).ok()?;
    let providers: HashMap<String, Value> = serde_json::from_slice(&bytes).ok()?;
    let mut exact = HashMap::new();
    let mut bare = HashMap::new();
    for (provider_id, provider) in providers {
        let Some(models) = provider.get("models").and_then(Value::as_object) else {
            continue;
        };
        for (model_key, raw) in models {
            let model_id = raw
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(model_key.as_str());
            let meta = derive_meta(model_id, raw);
            let keys = [
                format!("{provider_id}/{model_key}"),
                format!("{provider_id}/{model_id}"),
            ];
            for key in keys {
                exact
                    .entry(key.to_ascii_lowercase())
                    .or_insert_with(|| meta.clone());
            }
            for key in [
                model_key.to_ascii_lowercase(),
                model_id.to_ascii_lowercase(),
            ] {
                bare.entry(key)
                    .and_modify(|existing| merge_meta(existing, &meta))
                    .or_insert_with(|| meta.clone());
            }
        }
    }
    Some(CatalogIndex { exact, bare })
}

/// Looks one model up in the bundled models.dev snapshot, matching the
/// frontend catalog's exact-id then bare-id lookup order.
pub fn lookup_meta(raw_id: &str) -> Option<&'static ModelMeta> {
    let index = INDEX.get_or_init(load_index).as_ref()?;
    let id = raw_id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return None;
    }
    if let Some(meta) = index.exact.get(&id) {
        return Some(meta);
    }
    let name = bare_id(&id);
    index.bare.get(&name).or_else(|| index.exact.get(&name))
}

/// Ensures the unpacked models.dev catalog exists in the provider host
/// directory and returns its path. An existing non-empty file is kept, so a
/// newer synced catalog is not overwritten on restart.
pub fn ensure_catalog(dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|err| format!("创建 models.dev 目录失败：{err}"))?;
    let path = dir.join("models.dev.json");
    let needs_write = fs::metadata(&path)
        .map(|meta| meta.len() == 0)
        .unwrap_or(true);
    if needs_write {
        let mut decoder = GzDecoder::new(BUNDLED_GZ);
        let mut json = Vec::new();
        decoder
            .read_to_end(&mut json)
            .map_err(|err| format!("解压内置 models.dev 目录失败：{err}"))?;
        let tmp = dir.join("models.dev.json.tmp");
        fs::write(&tmp, &json).map_err(|err| format!("写入 models.dev 目录失败：{err}"))?;
        if let Err(err) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("写入 models.dev 目录失败：{err}"));
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_meta_classifies_capabilities() {
        let vision = lookup_meta("deepseek-v4.1-flash").expect("vision model metadata");
        assert!(vision.accepts_image());
        let image =
            lookup_meta("google/gemini-3.1-flash-image-preview").expect("image model metadata");
        assert!(image
            .capabilities
            .iter()
            .any(|value| value == "image_generation"));
        assert_eq!(image.kind.as_deref(), Some("image"));
        let video = lookup_meta("grok-imagine-video").expect("video model metadata");
        assert!(video
            .capabilities
            .iter()
            .any(|value| value == "video_generation"));
        assert_eq!(video.kind.as_deref(), Some("video"));
        let whisper = lookup_meta("whisper-1").expect("transcription model metadata");
        assert!(whisper
            .capabilities
            .iter()
            .any(|value| value == "speech_to_text"));
    }

    #[test]
    fn writes_the_bundled_catalog_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = ensure_catalog(dir.path()).unwrap();
        let body = fs::read_to_string(&path).unwrap();
        assert!(body.contains("\"providers\"") || body.contains("\"anthropic\""));
        let before = fs::metadata(&path).unwrap().len();
        let again = ensure_catalog(dir.path()).unwrap();
        assert_eq!(again, path);
        assert_eq!(fs::metadata(&again).unwrap().len(), before);
    }
}
