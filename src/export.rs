use crate::config::OutputFormat;
use anyhow::{Context, Result, bail};
use printpdf::{Mm, Op, PdfDocument, PdfPage, PdfSaveOptions, RawImage, XObjectTransform};
use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Exports downloaded pages as a ZIP archive or a multi-page PDF.
///
/// The image path order is preserved in the PDF. ZIP paths are stored relative to
/// the common parent directory of the supplied images, retaining chapter folders.
pub fn export_images(format: OutputFormat, output: &Path, image_paths: &[PathBuf]) -> Result<()> {
    if format == OutputFormat::Images {
        return Ok(());
    }
    if image_paths.is_empty() {
        bail!("Cannot export an empty image list");
    }

    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("Could not create output directory {}", parent.display()))?;
    }

    match format {
        OutputFormat::Zip => export_zip(output, image_paths),
        OutputFormat::Pdf => export_pdf(output, image_paths),
        OutputFormat::Images => unreachable!("image output is handled above"),
    }
}

fn export_zip(output: &Path, image_paths: &[PathBuf]) -> Result<()> {
    let common_parent = common_parent_directory(image_paths)?;
    let file = File::create(output)
        .with_context(|| format!("Could not create ZIP file {}", output.display()))?;
    let mut archive = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for image_path in image_paths {
        let archive_path = archive_path(image_path, &common_parent)?;
        archive
            .start_file(&archive_path, options)
            .with_context(|| format!("Could not add {archive_path} to ZIP archive"))?;
        let mut image = File::open(image_path)
            .with_context(|| format!("Could not open image {}", image_path.display()))?;
        std::io::copy(&mut image, &mut archive).with_context(|| {
            format!(
                "Could not write image {} to ZIP archive",
                image_path.display()
            )
        })?;
    }

    archive
        .finish()
        .with_context(|| format!("Could not finish ZIP file {}", output.display()))?;
    Ok(())
}

fn common_parent_directory(image_paths: &[PathBuf]) -> Result<PathBuf> {
    let mut common = image_paths
        .first()
        .and_then(|path| path.parent())
        .context("Image path has no parent directory")?
        .to_path_buf();

    for path in image_paths.iter().skip(1) {
        let parent = path
            .parent()
            .with_context(|| format!("Image path has no parent directory: {}", path.display()))?;
        while !parent.starts_with(&common) {
            if !common.pop() {
                bail!("Image paths do not share a common directory");
            }
        }
    }

    Ok(common)
}

fn archive_path(image_path: &Path, common_parent: &Path) -> Result<String> {
    let relative = image_path.strip_prefix(common_parent).with_context(|| {
        format!(
            "Image is outside the common directory: {}",
            image_path.display()
        )
    })?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str().with_context(|| {
                format!("Image path is not valid UTF-8: {}", image_path.display())
            })?),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!(
                    "Image path cannot be safely represented in a ZIP archive: {}",
                    image_path.display()
                );
            }
        }
    }
    if parts.is_empty() {
        bail!("Image path has no filename: {}", image_path.display());
    }
    Ok(parts.join("/"))
}

fn export_pdf(output: &Path, image_paths: &[PathBuf]) -> Result<()> {
    let mut document = PdfDocument::new("JMComic download");
    let mut pages = Vec::with_capacity(image_paths.len());
    let mut warnings = Vec::new();

    for image_path in image_paths {
        let bytes = fs::read(image_path)
            .with_context(|| format!("Could not read image {}", image_path.display()))?;
        let image = RawImage::decode_from_bytes(&bytes, &mut warnings)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("Could not decode image {}", image_path.display()))?;
        let width_mm = image.width as f32 * 25.4 / 300.0;
        let height_mm = image.height as f32 * 25.4 / 300.0;
        let image_id = document.add_image(&image);
        let page = PdfPage::new(
            Mm(width_mm),
            Mm(height_mm),
            vec![Op::UseXobject {
                id: image_id,
                transform: XObjectTransform {
                    dpi: Some(300.0),
                    ..Default::default()
                },
            }],
        );
        pages.push(page);
    }

    document.with_pages(pages);
    let options = PdfSaveOptions {
        image_optimization: None,
        ..Default::default()
    };
    let bytes = document.save(&options, &mut warnings);
    fs::write(output, bytes)
        .with_context(|| format!("Could not write PDF file {}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::export_images;
    use crate::config::OutputFormat;
    use std::fs;
    use std::io::Cursor;
    use std::io::Read;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::ZipArchive;

    #[test]
    fn zip_export_preserves_chapter_paths_and_image_bytes() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("jmcomic-export-{}-{unique}", std::process::id()));
        let chapter_one = root.join("download").join("chapter-1");
        let chapter_two = root.join("download").join("chapter-2");
        fs::create_dir_all(&chapter_one).expect("first test chapter directory should be created");
        fs::create_dir_all(&chapter_two).expect("second test chapter directory should be created");
        let image_one = chapter_one.join("0001.jpg");
        let image_two = chapter_two.join("0001.jpg");
        let zip_path = root.join("comic.zip");
        let first_image_bytes = b"first test image contents";
        let second_image_bytes = b"second test image contents";
        fs::write(&image_one, first_image_bytes).expect("first test image should be written");
        fs::write(&image_two, second_image_bytes).expect("second test image should be written");

        export_images(
            OutputFormat::Zip,
            &zip_path,
            &[PathBuf::from(&image_one), PathBuf::from(&image_two)],
        )
        .expect("ZIP export should succeed");

        let archive_file = fs::File::open(&zip_path).expect("ZIP file should exist");
        let mut archive = ZipArchive::new(archive_file).expect("ZIP archive should be readable");
        assert_eq!(archive.len(), 2);
        for (entry_name, expected_bytes) in [
            ("chapter-1/0001.jpg", first_image_bytes.as_slice()),
            ("chapter-2/0001.jpg", second_image_bytes.as_slice()),
        ] {
            let mut entry = archive
                .by_name(entry_name)
                .expect("ZIP should preserve each chapter directory");
            let mut extracted = Vec::new();
            entry
                .read_to_end(&mut extracted)
                .expect("ZIP image entry should be readable");
            assert_eq!(extracted, expected_bytes);
        }

        fs::remove_dir_all(root).expect("test files should be cleaned up");
    }

    #[test]
    fn pdf_export_writes_a_valid_pdf_header() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("jmcomic-pdf-{}-{unique}", std::process::id()));
        fs::create_dir_all(&root).expect("test directory should be created");
        let image_path = root.join("page.png");
        let pdf_path = root.join("comic.pdf");
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            3,
            5,
            image::Rgb([240, 120, 80]),
        ));
        let mut png_bytes = Cursor::new(Vec::new());
        image
            .write_to(&mut png_bytes, image::ImageFormat::Png)
            .expect("test PNG should be encoded");
        fs::write(&image_path, png_bytes.into_inner()).expect("test image should be written");

        export_images(OutputFormat::Pdf, &pdf_path, &[image_path])
            .expect("PDF export should succeed");

        let pdf_bytes = fs::read(&pdf_path).expect("PDF file should exist");
        assert!(pdf_bytes.starts_with(b"%PDF-"));
        fs::remove_dir_all(root).expect("test files should be cleaned up");
    }
}
