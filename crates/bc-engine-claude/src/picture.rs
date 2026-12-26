//! The pictures in a result.

use crate::{list, string};
use bc_engine::NewPicture;
use bc_proto::Original;
use serde_json::Value;

/// `None` for a block that is something else. `file` is the one that the call read, and `data` what Claude says about
/// the result besides the block.
pub(crate) fn picture(block: &Value, file: &str, data: &Value) -> Option<NewPicture> {
    let source = &block["source"];
    let base64 = source["data"].as_str()?;
    (block["type"] == "image").then(|| NewPicture::Sent {
        base64: base64.into(),
        media_type: string(source, "media_type").into(),
        file: (!file.is_empty()).then(|| file.into()),
        original: original(&data["file"], base64),
    })
}

pub(crate) fn pictures(content: &Value, file: &str, data: &Value) -> Vec<NewPicture> {
    let blocks = list(content).iter();
    blocks
        .filter_map(|block| picture(block, file, data))
        .collect()
}

/// Claude makes a large picture smaller before it looks at it.
fn original(file: &Value, base64: &str) -> Option<Original> {
    let size = &file["dimensions"];
    let side = |name: &str| u32::try_from(size[name].as_u64().unwrap_or_default());
    let bytes = file["originalSize"].as_u64().unwrap_or_default();
    let original = Original {
        width: side("originalWidth").unwrap_or_default(),
        height: side("originalHeight").unwrap_or_default(),
        bytes,
    };
    let is_larger = original.width > side("displayWidth").unwrap_or_default()
        || original.height > side("displayHeight").unwrap_or_default()
        || bytes > base64.len() as u64 / 4 * 3;
    is_larger.then_some(original)
}
