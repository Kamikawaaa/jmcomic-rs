use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageFormat, RgbImage};
use std::io::Cursor;
use std::path::Path;

pub fn decode_scrambled_image(
    bytes: &[u8],
    chapter_id: &str,
    scramble_id: u64,
    filename: &str,
) -> Result<Vec<u8>> {
    image::guess_format(bytes).context("Downloaded bytes are not a supported image")?;
    let chapter_id_num = chapter_id
        .parse::<u64>()
        .with_context(|| format!("Invalid chapter ID {chapter_id:?}"))?;
    let slices = slice_count(scramble_id, chapter_id_num, filename);
    if slices == 0 {
        return Ok(bytes.to_vec());
    }

    let image =
        image::load_from_memory(bytes).context("Downloaded bytes are not a supported image")?;
    let source = image.to_rgb8();
    let (width, height) = source.dimensions();
    if height < slices {
        bail!("Image height {height} is too small for {slices} scramble slices");
    }

    let base_height = height / slices;
    let extra_rows = height % slices;
    let mut decoded = RgbImage::new(width, height);
    for index in 0..slices {
        let y_source = height - base_height * (index + 1) - extra_rows;
        let mut segment_height = base_height;
        if index == 0 {
            segment_height += extra_rows;
        }
        let segment =
            image::imageops::crop_imm(&source, 0, y_source, width, segment_height).to_image();
        image::imageops::replace(&mut decoded, &segment, 0, i64::from(base_height * index));
    }

    let format = ImageFormat::from_path(Path::new(filename)).unwrap_or(ImageFormat::Jpeg);
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(decoded)
        .write_to(&mut output, format)
        .with_context(|| format!("Could not encode decoded image as {format:?}"))?;
    Ok(output.into_inner())
}

fn slice_count(scramble_id: u64, chapter_id: u64, filename: &str) -> u32 {
    if chapter_id < scramble_id {
        return 0;
    }
    if chapter_id < 268_850 {
        return 10;
    }

    let modulo = if chapter_id < 421_926 { 10 } else { 8 };
    let image_name = Path::new(filename)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(filename);
    let digest = format!("{:x}", md5::compute(format!("{chapter_id}{image_name}")));
    let last_byte = digest.as_bytes().last().copied().unwrap_or_default();
    u32::from(last_byte) % modulo * 2 + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_reencode_images_before_scramble_threshold() {
        let image = RgbImage::from_pixel(1, 1, image::Rgb([10, 20, 30]));
        let mut original = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut original, ImageFormat::Png)
            .unwrap();
        let bytes = original.into_inner();
        assert_eq!(
            decode_scrambled_image(&bytes, "123", 220_980, "00001.png").unwrap(),
            bytes
        );
    }

    #[test]
    fn scramble_count_obeys_site_thresholds() {
        assert_eq!(slice_count(220_980, 220_979, "page.jpg"), 0);
        assert_eq!(slice_count(220_980, 268_849, "page.jpg"), 10);
        let count = slice_count(220_980, 421_926, "page.jpg");
        assert!((2..=16).contains(&count));
        assert_eq!(count % 2, 0);
    }

    #[test]
    fn restores_ten_reversed_rows() {
        let mut scrambled = RgbImage::new(1, 10);
        for y in 0..10 {
            let original_row = 9 - y;
            scrambled.put_pixel(0, y, image::Rgb([original_row as u8, 0, 0]));
        }
        let mut encoded = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(scrambled)
            .write_to(&mut encoded, ImageFormat::Png)
            .unwrap();

        let decoded =
            decode_scrambled_image(&encoded.into_inner(), "268849", 220_980, "00001.png").unwrap();
        let image = image::load_from_memory(&decoded).unwrap().to_rgb8();
        for y in 0..10 {
            assert_eq!(image.get_pixel(0, y)[0], y as u8);
        }
    }
}
