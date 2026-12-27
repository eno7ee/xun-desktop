use std::path::Path;

use crate::import::Links;

const MAX_QR_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_QR_IMAGE_SIDE: u32 = 2048;
const MAX_QR_IMAGE_ALLOC: u64 = 32 * 1024 * 1024;

pub(crate) fn svg_for_link(link: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(link.as_bytes())
        .map_err(|error| format!("生成二维码失败：{error:?}"))?;
    let width = code.width();
    let colors = code.to_colors();
    let quiet = 4usize;
    let size = width + quiet * 2;
    let mut path = String::new();
    for y in 0..width {
        for x in 0..width {
            if colors[y * width + x] == qrcode::Color::Dark {
                path.push_str(&format!("M{},{}h1v1h-1z", x + quiet, y + quiet));
            }
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\"><rect width=\"{size}\" height=\"{size}\" fill=\"#ffffff\"/><path d=\"{path}\" fill=\"#000000\"/></svg>"
    ))
}

pub(crate) fn png_bytes_for_link(link: &str) -> Result<Vec<u8>, String> {
    let code = qrcode::QrCode::new(link.as_bytes())
        .map_err(|error| format!("生成二维码失败：{error:?}"))?;
    let width = code.width();
    let colors = code.to_colors();
    let quiet = 4usize;
    let scale = 8usize;
    let side = (width + quiet * 2) * scale;
    let mut luma = vec![255u8; side * side];
    for y in 0..width {
        for x in 0..width {
            if colors[y * width + x] != qrcode::Color::Dark {
                continue;
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    let px = (x + quiet) * scale + dx;
                    let py = (y + quiet) * scale + dy;
                    luma[py * side + px] = 0;
                }
            }
        }
    }
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut cursor,
        &luma,
        side as u32,
        side as u32,
        image::ExtendedColorType::L8,
        image::ImageFormat::Png,
    )
    .map_err(|error| format!("生成二维码 PNG 失败：{error}"))?;
    Ok(cursor.into_inner())
}

pub(crate) fn decode_qr_file(path: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(path).map_err(|error| format!("无法读取图片：{error}"))?;
    if !metadata.is_file() {
        return Err("请选择二维码图片文件".to_owned());
    }
    if metadata.len() > MAX_QR_FILE_BYTES {
        return Err("二维码图片过大（超过 8 MiB）".to_owned());
    }
    let mut reader = image::ImageReader::open(path)
        .map_err(|error| format!("无法读取图片：{error}"))?
        .with_guessed_format()
        .map_err(|error| format!("无法识别图片格式：{error}"))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_QR_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_QR_IMAGE_SIDE);
    limits.max_alloc = Some(MAX_QR_IMAGE_ALLOC);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|error| format!("无法解码图片：{error}"))?;
    let (width, height) = (image.width(), image.height());
    let max_pixels = u64::from(MAX_QR_IMAGE_SIDE) * u64::from(MAX_QR_IMAGE_SIDE);
    if width == 0
        || height == 0
        || width > MAX_QR_IMAGE_SIDE
        || height > MAX_QR_IMAGE_SIDE
        || u64::from(width) * u64::from(height) > max_pixels
    {
        return Err("二维码图片尺寸过大（单边不超过 2048 像素）".to_owned());
    }
    let gray = image.to_luma8();
    let (width, height) = gray.dimensions();
    decode_luma(width as usize, height as usize, gray.as_raw())
}

pub(crate) fn decode_luma(width: usize, height: usize, luma: &[u8]) -> Result<String, String> {
    if width == 0 || height == 0 || luma.len() < width * height {
        return Err("图片尺寸无效".to_owned());
    }
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| luma[y * width + x]);
    let grids = prepared.detect_grids();
    if grids.is_empty() {
        return Err("没有在图片里识别到二维码".to_owned());
    }
    let mut decoded = Vec::new();
    for grid in grids {
        if let Ok((_, content)) = grid.decode() {
            decoded.push(content);
        }
    }
    if decoded.is_empty() {
        return Err("二维码解码失败".to_owned());
    }
    Ok(decoded.join("\n"))
}

pub(crate) fn extract_links(text: &str) -> Links {
    let mut links = Links::default();
    links.extract(text);
    links
}

#[cfg(test)]
fn links_from_qr_text(text: &str) -> Option<String> {
    let links = extract_links(text);
    (!links.text.is_empty()).then_some(links.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str =
        "vless://b831381d-6324-4d53-ad4f-8cda48b30811@example.com:443?security=tls#QR";

    fn rasterize(link: &str) -> (usize, Vec<u8>) {
        let code = qrcode::QrCode::new(link.as_bytes()).expect("encode qr");
        let width = code.width();
        let colors = code.to_colors();
        let quiet = 4usize;
        let scale = 4usize;
        let side = (width + quiet * 2) * scale;
        let mut luma = vec![255u8; side * side];
        for y in 0..width {
            for x in 0..width {
                if colors[y * width + x] != qrcode::Color::Dark {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = (x + quiet) * scale + dx;
                        let py = (y + quiet) * scale + dy;
                        luma[py * side + px] = 0;
                    }
                }
            }
        }
        (side, luma)
    }

    #[test]
    fn local_encode_to_decode_round_trip_recovers_the_link() {
        let (side, luma) = rasterize(LINK);
        assert_eq!(decode_luma(side, side, &luma).expect("decode"), LINK);
        let svg = svg_for_link(LINK).expect("svg");
        assert!(svg.contains("<svg") && svg.contains("viewBox"));
    }

    #[test]
    fn encoded_png_round_trips_through_file_decoder() {
        let bytes = png_bytes_for_link(LINK).expect("png");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let path =
            std::env::temp_dir().join(format!("xrz-qr-roundtrip-{}.png", std::process::id()));
        std::fs::write(&path, bytes).expect("write");
        let decoded = decode_qr_file(&path).expect("decode");
        let _ = std::fs::remove_file(&path);
        assert_eq!(decoded, LINK);
    }

    #[test]
    fn image_with_unrelated_code_still_provides_the_share_link() {
        let (side, link) = rasterize(LINK);
        let (n, other) = rasterize("unrelated");
        let mut pixels = vec![255; side * (side + n)];
        for (row, chunk) in pixels.chunks_mut(side + n).enumerate() {
            if row < n {
                chunk[..n].copy_from_slice(&other[row * n..(row + 1) * n]);
            }
            chunk[n..].copy_from_slice(&link[row * side..(row + 1) * side]);
        }
        let decoded = decode_luma(side + n, side, &pixels).unwrap();
        assert_eq!(links_from_qr_text(&decoded).as_deref(), Some(LINK));
    }

    #[test]
    fn blank_image_has_no_qr_code() {
        let luma = vec![255u8; 64 * 64];
        assert!(decode_luma(64, 64, &luma).is_err());
    }

    #[test]
    fn oversized_qr_file_is_rejected_before_decoding() {
        let path = std::env::temp_dir().join(format!("xrz-qr-large-{}.png", std::process::id()));
        let file = std::fs::File::create(&path).expect("create");
        file.set_len(MAX_QR_FILE_BYTES + 1).expect("set_len");
        drop(file);
        let error = decode_qr_file(&path).expect_err("oversized should fail");
        assert!(error.contains("过大"), "{error}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn qr_text_extraction_keeps_only_complete_share_links() {
        let text = format!("note\n{LINK}\nnoise");
        assert_eq!(links_from_qr_text(&text).as_deref(), Some(LINK));
        assert!(links_from_qr_text("no link").is_none());
    }

    #[test]
    fn qr_extraction_shares_the_batch_budget_and_reports_truncation() {
        let text = vec![LINK; crate::import::MAX_IMPORT_LINES + 1].join("\n");
        let links = extract_links(&text);
        assert_eq!(links.text.lines().count(), crate::import::MAX_IMPORT_LINES);
        assert!(links.truncated);
    }
}
