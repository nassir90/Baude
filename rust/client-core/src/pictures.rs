//! A chat's pictures as it shows them: sized from the file's header at once, so the chat's
//! laid out right away; decoded off the main thread at the size it's shown at, not the file's (a screenshot thousands of
//! pixels wide, uploaded whole on its first paint, held a frame up for 80 ms). The large view decodes the original.

use crate::history::{ChatBlock, ToolCall, ToolImage};
use std::sync::Arc;

/// Visit only this pane's pictures, keeping the original allocations so a click
/// identifies one occurrence even when the same file was sent twice.
pub fn visit_chat_images<'a>(
    blocks: &'a [Arc<ChatBlock>],
    mut visit: impl FnMut(Option<&'a ToolCall>, &'a ToolImage),
) {
    for block in blocks {
        let mut tool_images = |tool: &'a ToolCall| {
            for image in &tool.images {
                visit(Some(tool), image);
            }
        };
        match block.as_ref() {
            ChatBlock::Tool(tool) => tool_images(tool),
            ChatBlock::Tools(run) => run.calls().for_each(tool_images),
            ChatBlock::Pictures(images) | ChatBlock::StartPrompt { images, .. } => {
                for image in images {
                    visit(None, image);
                }
            }
            _ => {}
        }
    }
}

/// The picture's own size, from its header (no decoding).
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let s = imagesize::blob_size(bytes).ok()?;
    Some((u32::try_from(s.width).ok()?, u32::try_from(s.height).ok()?))
}

/// The picture decoded and made to fit in most_w × most_h (its shape kept; never made bigger): its size and its pixels,
/// RGBA, rows packed. Slow: off the main thread.
pub fn decoded_to_fit(bytes: &[u8], most_w: u32, most_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    let picture = image::load_from_memory(bytes).ok()?;
    let (w, h) = (picture.width(), picture.height());
    let picture = if w > most_w || h > most_h { picture.thumbnail(most_w, most_h) } else { picture };
    let rgba = picture.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sent_and_grouped_tool_pictures_keep_their_order_and_identity() {
        use super::visit_chat_images;
        use crate::history::{ChatBlock, ToolCall, ToolImage, ToolRun};
        use std::sync::Arc;

        let image = || ToolImage { media_type: "image/png".into(), data: Arc::from(png(2, 2)) };
        let tool = |id: &str, images| Arc::new(ChatBlock::Tool(ToolCall {
            id: id.into(), name: "Read".into(), input: serde_json::json!({}),
            description: String::new(), body: String::new(), output: None,
            images, failed: false, ended: true, interrupted: false,
        }));
        let sent = image();
        let repeated = image();
        let pair = [image(), image()];
        let blocks = [
            Arc::new(ChatBlock::Pictures(vec![sent.clone()])),
            Arc::new(ChatBlock::User("compare".into())),
            tool("single", vec![image()]),
            Arc::new(ChatBlock::Tools(ToolRun(vec![
                tool("first", pair.to_vec()),
                tool("empty", vec![]),
                tool("last", vec![image()]),
            ]))),
            Arc::new(ChatBlock::Pictures(vec![repeated.clone()])),
        ];
        let mut seen = Vec::new();
        visit_chat_images(&blocks, |tool, image| {
            seen.push((tool.map(|t| t.id.as_str()), &image.data));
        });
        assert_eq!(seen.iter().map(|p| p.0).collect::<Vec<_>>(),
            [None, Some("single"), Some("first"), Some("first"), Some("last"), None]);
        assert!(Arc::ptr_eq(seen[0].1, &sent.data));
        assert!(Arc::ptr_eq(seen[2].1, &pair[0].data));
        assert!(Arc::ptr_eq(seen[3].1, &pair[1].data));
        assert!(Arc::ptr_eq(seen[5].1, &repeated.data));
        assert!(!Arc::ptr_eq(seen[0].1, seen[5].1));
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn sized_from_the_header_and_fitted_when_decoded() {
        let big = png(4000, 500);
        assert_eq!(size(&big), Some((4000, 500)));
        let (w, h, px) = decoded_to_fit(&big, 1800, 720).unwrap();
        assert_eq!((w, h), (1800, 225));
        assert_eq!(px.len(), (w * h * 4) as usize);
        let small = png(100, 50);
        assert_eq!(decoded_to_fit(&small, 1800, 720).map(|(w, h, _)| (w, h)), Some((100, 50)));
    }
}
