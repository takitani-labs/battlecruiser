use serde::{Deserialize, Serialize};
use std::fmt;

/// Default local Ollama endpoint.
pub const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";
/// Default Ollama model chosen when installed and no model is set explicitly.
pub const DEFAULT_OLLAMA_MODEL: &str = "qwen2.5:3b-instruct";
/// Default target language when none is set.
pub const DEFAULT_TARGET: &str = "English";

/// What translates prompts on this computer.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Translator {
    Ollama,
    /// `Translation::command`
    Command,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct Translation {
    /// `None` until the person chose. Ollama is used when reachable.
    pub translator: Option<Translator>,
    /// Empty means `DEFAULT_OLLAMA_URL`.
    pub ollama_url: String,
    /// Empty picks `DEFAULT_OLLAMA_MODEL` when installed, else the first installed model.
    pub model: String,
    /// For `sh`. Stdin is the text to translate, and stdout is the translation. It stays here while another translator
    /// is chosen. It can hold a key, so `Debug` leaves it out and a phone never gets it.
    pub command: String,
    /// Empty means `DEFAULT_TARGET`.
    pub target: String,
    /// Translate spoken words right after dictation writes them down, on this computer and on the phone.
    pub on_dictation: bool,
    /// Translate typed prompts automatically on send.
    pub on_send: bool,
}

impl Translation {
    pub fn effective_url(&self) -> &str {
        let trimmed = self.ollama_url.trim();
        if trimmed.is_empty() {
            DEFAULT_OLLAMA_URL
        } else {
            trimmed.trim_end_matches('/')
        }
    }

    pub fn effective_target(&self) -> &str {
        let trimmed = self.target.trim();
        if trimmed.is_empty() {
            DEFAULT_TARGET
        } else {
            trimmed
        }
    }

    pub fn flags(&self) -> TranslationFlags {
        TranslationFlags {
            on_dictation: self.on_dictation,
            on_send: self.on_send,
        }
    }
}

impl fmt::Debug for Translation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Translation")
            .field("translator", &self.translator)
            .field("ollama_url", &self.ollama_url)
            .field("model", &self.model)
            .field("target", &self.target)
            .field("on_dictation", &self.on_dictation)
            .field("on_send", &self.on_send)
            .finish_non_exhaustive()
    }
}

/// Safe subset of `Translation` pushed to windows in `Shell` and `ServerMsg::TranslationFlags`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TranslationFlags {
    pub on_dictation: bool,
    pub on_send: bool,
}
