//! What a picture's bytes are, for gpui to read them as: Baude's large view, Ongoing Feedback's rounds, Record's.

/// Whether the bytes are an SVG's (text, an <svg> in its first kilobyte).
pub fn is_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    std::str::from_utf8(head).is_ok_and(|t| t.trim_start().starts_with('<') && t.contains("<svg"))
}

/// What gpui's to read the bytes as (Files' pictures can be any of the kinds it reads, not only what tools send).
pub fn format_of(data: &[u8]) -> gpui::ImageFormat {
    if is_svg(data) {
        return gpui::ImageFormat::Svg;
    }
    match image::guess_format(data) {
        Ok(image::ImageFormat::Jpeg) => gpui::ImageFormat::Jpeg,
        Ok(image::ImageFormat::Gif) => gpui::ImageFormat::Gif,
        Ok(image::ImageFormat::WebP) => gpui::ImageFormat::Webp,
        Ok(image::ImageFormat::Bmp) => gpui::ImageFormat::Bmp,
        Ok(image::ImageFormat::Tiff) => gpui::ImageFormat::Tiff,
        Ok(image::ImageFormat::Ico) => gpui::ImageFormat::Ico,
        Ok(image::ImageFormat::Pnm) => gpui::ImageFormat::Pnm,
        _ => gpui::ImageFormat::Png,
    }
}
