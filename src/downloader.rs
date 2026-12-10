use crate::config::Config;
use crate::config::OutputFormat;
use crate::image_decode::decode_scrambled_image;
use aes::Aes256;
use anyhow::{Context, Result, bail};
use base64::Engine;
use ecb::cipher::{BlockDecryptMut, KeyInit, block_padding::Pkcs7};
use futures::{StreamExt, stream};
use regex::Regex;
use reqwest::header::{
    ACCEPT, ACCEPT_LANGUAGE, COOKIE, HeaderMap, HeaderValue, REFERER, USER_AGENT,
};
use reqwest::{Client, Proxy, Response, Url};
use scraper::{Html, Selector};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::OnceCell;
use tokio::time::sleep;

static DIGIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("valid ID regex"));
static JM_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)jm\s*(\d+)").expect("valid JM ID regex"));
static PHOTO_ROUTE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/photo/(\d+)").expect("valid photo route regex"));
static CHAPTER_INDEX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"第\s*(\d+)\s*[话話]").expect("valid chapter index regex"));
static ALBUM_ROUTE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/album/(\d+)").expect("valid album route regex"));
static ID_QUERY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[?&]|\b)id=(\d+)").expect("valid query ID regex"));
static SCRAMBLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"var\s+scramble_id\s*=\s*(\d+)\s*;").expect("valid scramble regex")
});
static PAGE_ARR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"var\s+page_arr\s*=\s*(\[[\s\S]*?\])\s*;").expect("valid page_arr regex")
});
static ALBUM_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"JM(\d+)").expect("valid album ID regex"));
static BASE64_HTML_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"const\s+html\s*=\s*base64DecodeUtf8\("([A-Za-z0-9+/=]+)"\)"#)
        .expect("valid base64 HTML regex")
});
const APP_USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 9; V1938CT Build/PQ3A.190705.11211812; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/91.0.4472.114 Safari/537.36";
const APP_VERSION: &str = "2.1.14";
const APP_TOKEN_SECRET: &str = "185Hcomic3PAPP7R";
const APP_DATA_SECRET: &str = "185Hcomic3PAPP7R";
const APP_SCRAMBLE_SECRET: &str = "18comicAPPContent";
const API_DOMAIN_SERVER_SECRET: &str = "diosfjckwpqpdfjkvnqQjsik";
const FALLBACK_API_DOMAINS: &[&str] = &[
    "www.cdnutc.club",
    "www.cdnutc.cc",
    "www.cdngwc.net",
    "www.cdngwc.club",
];
const API_DOMAIN_SERVER_URLS: &[&str] = &[
    "https://rup4a04-c01.tos-ap-southeast-1.bytepluses.com/newsvr-2025.txt",
    "https://rup4a04-c02.tos-cn-hongkong.bytepluses.com/newsvr-2025.txt",
    "https://rup4a04-c03.tos-cn-beijing.bytepluses.com.cn/newsvr-2025.txt",
];
const FALLBACK_IMAGE_DOMAINS: &[&str] = &[
    "cdn-msp.jmdanjonproxy.vip",
    "cdn-msp2.jmdanjonproxy.vip",
    "cdn-msp.jmdanjonproxy.xyz",
    "cdn-msp12.jmdanjonproxy.xyz",
    "cdn-msp.jmapiproxy3.cc",
    "cdn-msp2.jmapiproxy3.cc",
    "cdn-msp.jmapiproxy1.cc",
    "cdn-msp.jmapiproxy2.cc",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Album,
    Photo,
}

#[derive(Debug, Clone)]
pub struct DownloadTarget {
    pub kind: TargetKind,
    pub id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChapterInfo {
    pub id: String,
    pub index: usize,
    pub name: String,
    pub pages: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlbumInfo {
    pub id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub total_pages: Option<usize>,
    pub chapters: Vec<ChapterInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    pub message: String,
    pub completed: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadResult {
    pub image_count: usize,
    pub output_path: String,
}

impl DownloadTarget {
    pub fn parse(raw: &str) -> Result<Self> {
        let value = raw.trim();
        let lower = value.to_ascii_lowercase();
        let (kind, matched_id) = if let Some(found) = PHOTO_ROUTE_RE.captures(value) {
            (TargetKind::Photo, found.get(1).map(|m| m.as_str()))
        } else if let Some(found) = ALBUM_ROUTE_RE.captures(value) {
            (TargetKind::Album, found.get(1).map(|m| m.as_str()))
        } else if let Some(found) = ID_QUERY_RE.captures(value) {
            let kind = if lower.contains("/photo") {
                TargetKind::Photo
            } else {
                TargetKind::Album
            };
            (kind, found.get(1).map(|m| m.as_str()))
        } else if lower.starts_with('p') {
            (
                TargetKind::Photo,
                DIGIT_RE.find(&value[1..]).map(|m| m.as_str()),
            )
        } else if let Some(found) = JM_ID_RE.captures(value) {
            (TargetKind::Album, found.get(1).map(|m| m.as_str()))
        } else {
            (TargetKind::Album, DIGIT_RE.find(value).map(|m| m.as_str()))
        };

        let id = matched_id.context("No numeric album or chapter ID found")?;
        Ok(Self {
            kind,
            id: id.to_owned(),
        })
    }
}

#[derive(Debug, Clone)]
struct Chapter {
    id: String,
    index: usize,
    name: String,
}

#[derive(Debug)]
struct Album {
    id: String,
    name: String,
    series_id: String,
    total_pages: Option<usize>,
    chapters: Vec<Chapter>,
    scramble_id: u64,
}

#[derive(Debug)]
struct Photo {
    id: String,
    name: String,
    images: Vec<ImageTask>,
}

#[derive(Debug, Clone)]
struct ImageTask {
    url: String,
    fallback_urls: Vec<String>,
    filename: String,
    chapter_id: String,
    chapter_index: usize,
    scramble_id: u64,
    referer: String,
    api_image_headers: bool,
}

#[derive(Debug, Clone)]
struct ApiRuntime {
    api_domains: Vec<String>,
    image_domains: Vec<String>,
    app_version: String,
}

struct ApiData {
    data: Value,
    api_domain: String,
}

pub struct Downloader {
    config: Config,
    client: Client,
    site_url: Url,
    api_runtime: OnceCell<ApiRuntime>,
}

impl Downloader {
    pub fn new(config: Config) -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
            ),
        );
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"),
        );
        let site_url = Url::parse(&config.site_url).context("Invalid site_url")?;
        headers.insert(
            REFERER,
            HeaderValue::from_str(site_url.as_str()).context("Invalid site_url header")?,
        );
        let mut builder = Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(config.timeout_seconds))
            .cookie_store(true)
            .redirect(reqwest::redirect::Policy::limited(10));
        if let Some(proxy) = &config.proxy {
            builder = builder.proxy(Proxy::all(proxy).context("Invalid proxy URL")?);
        }
        let client = builder.build().context("Could not create HTTP client")?;
        Ok(Self {
            config,
            client,
            site_url,
            api_runtime: OnceCell::new(),
        })
    }

    pub async fn download(
        &self,
        target: DownloadTarget,
        selected_chapter: Option<&str>,
    ) -> Result<()> {
        self.download_with_progress(target, selected_chapter, |_| {})
            .await
            .map(|_| ())
    }

    pub async fn download_with_progress<F>(
        &self,
        target: DownloadTarget,
        selected_chapter: Option<&str>,
        on_progress: F,
    ) -> Result<DownloadResult>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        let selected_chapters = selected_chapter.map(|chapter| vec![chapter.to_owned()]);
        self.download_with_selected_chapters(target, selected_chapters.as_deref(), on_progress)
            .await
    }

    pub async fn download_with_selected_chapters<F>(
        &self,
        target: DownloadTarget,
        selected_chapters: Option<&[String]>,
        mut on_progress: F,
    ) -> Result<DownloadResult>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        match target.kind {
            TargetKind::Album => {
                self.download_album(target.id, selected_chapters, &mut on_progress)
                    .await
            }
            TargetKind::Photo => {
                if selected_chapters.is_some() {
                    bail!("--chapter can only be used with an album target");
                }
                let photo = self.fetch_photo(&target.id, 1, 0).await?;
                let image_count = photo.images.len();
                let image_paths = self
                    .download_photo_images(
                        photo,
                        target.id.clone(),
                        "Chapter".into(),
                        &mut on_progress,
                    )
                    .await?;
                let result = self
                    .export_download(
                        image_paths,
                        &target.id,
                        "Chapter",
                        image_count,
                        &mut on_progress,
                    )
                    .await?;
                self.cleanup_staging(&target.id, "Chapter").await;
                Ok(result)
            }
        }
    }

    pub async fn get_info(&self, target: DownloadTarget) -> Result<AlbumInfo> {
        match target.kind {
            TargetKind::Album => {
                let album = self.fetch_album(&target.id).await?;
                let runtime = self.get_api_runtime().await.ok().cloned();
                let cover_url = runtime
                    .as_ref()
                    .and_then(|runtime| runtime.image_domains.first())
                    .map(|domain| format!("https://{domain}/media/albums/{}_3x4.jpg", album.id));
                let page_lookups = stream::iter(album.chapters.iter().cloned().enumerate())
                    .map(|(position, chapter)| async move {
                        let pages = self
                            .fetch_chapter_page_count(&chapter.id, chapter.index, album.scramble_id)
                            .await;
                        (
                            position,
                            ChapterInfo {
                                id: chapter.id,
                                index: chapter.index,
                                name: chapter.name,
                                pages,
                            },
                        )
                    })
                    .buffer_unordered(self.config.concurrency)
                    .collect::<Vec<_>>()
                    .await;
                let mut page_lookups = page_lookups;
                page_lookups.sort_by_key(|(position, _)| *position);
                let chapters = page_lookups
                    .into_iter()
                    .map(|(_, chapter)| chapter)
                    .collect::<Vec<_>>();
                let total_pages = album.total_pages.or_else(|| {
                    chapters
                        .iter()
                        .all(|chapter| chapter.pages.is_some())
                        .then(|| {
                            chapters
                                .iter()
                                .map(|chapter| chapter.pages.unwrap_or_default())
                                .sum()
                        })
                });
                Ok(AlbumInfo {
                    id: album.id,
                    name: album.name,
                    cover_url,
                    total_pages,
                    chapters,
                })
            }
            TargetKind::Photo => {
                let photo = self.fetch_photo(&target.id, 1, 0).await?;
                Ok(AlbumInfo {
                    id: target.id,
                    name: photo.name.clone(),
                    cover_url: None,
                    total_pages: Some(photo.images.len()),
                    chapters: vec![ChapterInfo {
                        id: photo.id,
                        index: 1,
                        name: photo.name,
                        pages: Some(photo.images.len()),
                    }],
                })
            }
        }
    }

    pub async fn show_info(&self, target: DownloadTarget) -> Result<()> {
        match target.kind {
            TargetKind::Album => {
                let album = self.fetch_album(&target.id).await?;
                println!("Album {}  {}", album.id, album.name);
                println!("Chapters: {}", album.chapters.len());
                for chapter in album.chapters {
                    println!(
                        "  {:>3}. {}  (id: {})",
                        chapter.index, chapter.name, chapter.id
                    );
                }
            }
            TargetKind::Photo => {
                let photo = self.fetch_photo(&target.id, 1, 0).await?;
                println!("Chapter {}  {}", photo.id, photo.name);
                println!("Pages: {}", photo.images.len());
            }
        }
        Ok(())
    }

    async fn download_album<F>(
        &self,
        album_id: String,
        selected_chapters: Option<&[String]>,
        on_progress: &mut F,
    ) -> Result<DownloadResult>
    where
        F: FnMut(DownloadProgress),
    {
        let album = self.fetch_album(&album_id).await?;
        let chapters = select_album_chapters(&album.chapters, selected_chapters, &album_id)?;

        let mut failures = Vec::new();
        let mut photos = Vec::new();
        for chapter in chapters {
            on_progress(DownloadProgress {
                message: format!("正在读取第 {} 话", chapter.index),
                completed: 0,
                total: 0,
            });
            let photo_result = self
                .fetch_photo(&chapter.id, chapter.index, album.scramble_id)
                .await;
            match photo_result {
                Ok(photo) => photos.push((chapter, photo)),
                Err(error) => failures.push(format!("chapter {}: {error:#}", chapter.id)),
            }
        }
        let total_images = photos
            .iter()
            .map(|(_, photo)| photo.images.len())
            .sum::<usize>();
        let mut image_paths = Vec::with_capacity(total_images);
        let mut completed_before_chapter = 0usize;
        for (chapter, photo) in photos {
            let chapter_images = photo.images.len();
            let download_result = {
                let mut report_progress = |mut progress: DownloadProgress| {
                    progress.completed += completed_before_chapter;
                    progress.total = total_images;
                    progress.message = format!(
                        "第 {} 话，整体进度 {}/{} 页",
                        chapter.index, progress.completed, total_images
                    );
                    on_progress(progress);
                };
                self.download_photo_images(
                    photo,
                    album.id.clone(),
                    album.name.clone(),
                    &mut report_progress,
                )
                .await
            };
            match download_result {
                Ok(mut chapter_paths) => image_paths.append(&mut chapter_paths),
                Err(error) => failures.push(format!("chapter {}: {error:#}", chapter.id)),
            }
            completed_before_chapter += chapter_images;
        }
        if !failures.is_empty() {
            bail!(
                "Album {album_id} completed with chapter failures: {}",
                failures.join(" | ")
            );
        }
        let result = self
            .export_download(
                image_paths,
                &album.id,
                &album.name,
                total_images,
                on_progress,
            )
            .await?;
        self.cleanup_staging(&album.id, &album.name).await;
        Ok(result)
    }

    async fn download_photo_images<F>(
        &self,
        photo: Photo,
        album_id: String,
        album_name: String,
        on_progress: &mut F,
    ) -> Result<Vec<PathBuf>>
    where
        F: FnMut(DownloadProgress),
    {
        if photo.images.is_empty() {
            bail!("No images found for chapter {}", photo.id);
        }
        let chapter_dir = self.chapter_dir(&album_id, &album_name, &photo);
        tokio::fs::create_dir_all(&chapter_dir)
            .await
            .with_context(|| format!("Could not create {}", chapter_dir.display()))?;

        let chapter_index = photo.images[0].chapter_index;
        let image_total = photo.images.len();
        let tasks = photo.images;
        let results = stream::iter(tasks)
            .map(|task| {
                let output_dir = chapter_dir.clone();
                async move {
                    let path = output_dir.join(&task.filename);
                    match tokio::fs::metadata(&path).await {
                        Ok(metadata) if metadata.is_file() && metadata.len() > 0 => {
                            return Ok::<_, anyhow::Error>((path, true));
                        }
                        Ok(_) => tokio::fs::remove_file(&path).await.with_context(|| {
                            format!("Could not remove incomplete file {}", path.display())
                        })?,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(error)
                                .with_context(|| format!("Could not inspect {}", path.display()));
                        }
                    }
                    let candidate_urls = if task.fallback_urls.is_empty() {
                        vec![task.url.clone()]
                    } else {
                        task.fallback_urls.clone()
                    };
                    let mut decoded = None;
                    let mut decode_failures = Vec::new();
                    for candidate_url in candidate_urls {
                        let bytes = match self.fetch_bytes(&candidate_url, &task).await {
                            Ok(bytes) => bytes,
                            Err(error) => {
                                decode_failures.push(format!("{candidate_url}: {error:#}"));
                                continue;
                            }
                        };
                        match decode_scrambled_image(
                            &bytes,
                            &task.chapter_id,
                            task.scramble_id,
                            &task.filename,
                        ) {
                            Ok(image) => {
                                decoded = Some(image);
                                break;
                            }
                            Err(error) => {
                                decode_failures.push(format!("{candidate_url}: {error:#}"))
                            }
                        }
                    }
                    let decoded = decoded.with_context(|| {
                        format!(
                            "Could not fetch or decode {} from any image host: {}",
                            task.filename,
                            decode_failures.join(" | ")
                        )
                    })?;
                    let temporary_path = path.with_extension("part");
                    tokio::fs::write(&temporary_path, decoded)
                        .await
                        .with_context(|| format!("Could not write {}", temporary_path.display()))?;
                    tokio::fs::rename(&temporary_path, &path)
                        .await
                        .with_context(|| {
                            format!("Could not move completed image to {}", path.display())
                        })?;
                    Ok((path, false))
                }
            })
            .buffer_unordered(self.config.concurrency);

        let mut completed = 0usize;
        let mut skipped = 0usize;
        let mut failures = Vec::new();
        let mut image_paths = Vec::new();
        tokio::pin!(results);
        while let Some(result) = results.next().await {
            match result {
                Ok((path, was_skipped)) => {
                    completed += 1;
                    skipped += usize::from(was_skipped);
                    image_paths.push(path);
                    on_progress(DownloadProgress {
                        message: format!(
                            "第 {} 话，已完成 {}/{} 页",
                            chapter_index, completed, image_total
                        ),
                        completed,
                        total: image_total,
                    });
                }
                Err(error) => failures.push(format!("{error:#}")),
            }
        }
        if !failures.is_empty() {
            bail!(
                "Downloaded {} of {} pages for chapter {} ({} already existed). Failures: {}",
                completed,
                completed + failures.len(),
                photo.id,
                skipped,
                failures.join(" | ")
            );
        }
        let _ = skipped;
        image_paths.sort();
        Ok(image_paths)
    }

    fn chapter_dir(&self, album_id: &str, album_name: &str, photo: &Photo) -> PathBuf {
        self.image_root(album_id, album_name).join(format!(
            "{:02} - {} - {}",
            photo
                .images
                .first()
                .map(|image| image.chapter_index)
                .unwrap_or(1),
            safe_component(&photo.id),
            safe_component(&photo.name)
        ))
    }

    fn image_root(&self, album_id: &str, album_name: &str) -> PathBuf {
        let album_dir = format!(
            "{} - {}",
            safe_component(album_id),
            safe_component(album_name)
        );
        match self.config.output_format {
            OutputFormat::Images => self.config.output_dir.join(album_dir),
            OutputFormat::Zip | OutputFormat::Pdf => {
                self.config.output_dir.join(".jmcomic-work").join(album_dir)
            }
        }
    }

    async fn cleanup_staging(&self, album_id: &str, album_name: &str) {
        if self.config.output_format == OutputFormat::Images {
            return;
        }
        let staging_dir = self.image_root(album_id, album_name);
        let _ = tokio::fs::remove_dir_all(staging_dir).await;
    }

    async fn export_download<F>(
        &self,
        image_paths: Vec<PathBuf>,
        album_id: &str,
        album_name: &str,
        image_count: usize,
        on_progress: &mut F,
    ) -> Result<DownloadResult>
    where
        F: FnMut(DownloadProgress),
    {
        if image_paths.is_empty() {
            bail!("The download completed without any image files");
        }
        let output_path = if let Some(extension) = self.config.output_format.extension() {
            let path = self.config.output_dir.join(format!(
                "{} - {}.{}",
                safe_component(album_id),
                safe_component(album_name),
                extension
            ));
            let paths = image_paths.clone();
            let format = self.config.output_format;
            let export_path = path.clone();
            tokio::task::spawn_blocking(move || {
                crate::export::export_images(format, &export_path, &paths)
            })
            .await
            .context("Export task failed")??;
            path
        } else {
            self.config.output_dir.join(format!(
                "{} - {}",
                safe_component(album_id),
                safe_component(album_name)
            ))
        };
        on_progress(DownloadProgress {
            message: match self.config.output_format {
                OutputFormat::Images => "图片已保存".to_owned(),
                OutputFormat::Zip => "ZIP 文件已生成".to_owned(),
                OutputFormat::Pdf => "PDF 文件已生成".to_owned(),
            },
            completed: image_count,
            total: image_count,
        });
        Ok(DownloadResult {
            image_count,
            output_path: output_path.to_string_lossy().to_string(),
        })
    }

    async fn fetch_album(&self, album_id: &str) -> Result<Album> {
        match self.fetch_album_api(album_id, true).await {
            Ok(album) => Ok(album),
            Err(api_error) => match self.fetch_album_html(album_id).await {
                Ok(album) => Ok(album),
                Err(html_error) => bail!(
                    "Mobile API lookup failed: {api_error:#}. HTML fallback failed: {html_error:#}"
                ),
            },
        }
    }

    async fn fetch_album_html(&self, album_id: &str) -> Result<Album> {
        let url = self.site_path(&format!("/album/{album_id}/"))?;
        let html = self.fetch_html(url.as_str()).await?;
        parse_album(&html, album_id)
    }

    async fn fetch_photo(
        &self,
        photo_id: &str,
        chapter_index: usize,
        album_scramble_id: u64,
    ) -> Result<Photo> {
        match self
            .fetch_photo_api(photo_id, chapter_index, album_scramble_id)
            .await
        {
            Ok(photo) => Ok(photo),
            Err(api_error) => match self
                .fetch_photo_html(photo_id, chapter_index, album_scramble_id)
                .await
            {
                Ok(photo) => Ok(photo),
                Err(html_error) => bail!(
                    "Mobile API lookup failed: {api_error:#}. HTML fallback failed: {html_error:#}"
                ),
            },
        }
    }

    async fn fetch_chapter_page_count(
        &self,
        photo_id: &str,
        chapter_index: usize,
        album_scramble_id: u64,
    ) -> Option<usize> {
        let query = vec![("id", photo_id.to_owned())];
        let api_photo = async {
            let response = self.fetch_api_data("/chapter", &query).await?;
            let runtime = self.get_api_runtime().await?.clone();
            parse_api_photo(
                &response.data,
                photo_id,
                chapter_index,
                album_scramble_id,
                &response.api_domain,
                &runtime.image_domains,
            )
        }
        .await;

        match api_photo {
            Ok(photo) => Some(photo.images.len()),
            Err(_) => self
                .fetch_photo_html(photo_id, chapter_index, album_scramble_id)
                .await
                .ok()
                .map(|photo| photo.images.len()),
        }
    }

    async fn fetch_photo_html(
        &self,
        photo_id: &str,
        chapter_index: usize,
        album_scramble_id: u64,
    ) -> Result<Photo> {
        let url = self.site_path(&format!("/photo/{photo_id}/"))?;
        let html = self.fetch_html(url.as_str()).await?;
        let mut parsed = parse_photo(&html, photo_id, chapter_index, album_scramble_id)?;
        for image in &mut parsed.images {
            image.referer = url.to_string();
        }
        Ok(parsed)
    }

    async fn fetch_album_api(&self, album_id: &str, allow_redirect: bool) -> Result<Album> {
        let query = vec![("id", album_id.to_owned())];
        let response = self.fetch_api_data("/album", &query).await?;
        let album = parse_api_album(&response.data, album_id)?;
        if allow_redirect
            && album.series_id != "0"
            && album.series_id != album.id
            && album.series_id != album_id
        {
            return Box::pin(self.fetch_album_api(&album.series_id, false)).await;
        }
        Ok(album)
    }

    async fn fetch_photo_api(
        &self,
        photo_id: &str,
        chapter_index: usize,
        album_scramble_id: u64,
    ) -> Result<Photo> {
        let query = vec![("id", photo_id.to_owned())];
        let response = self.fetch_api_data("/chapter", &query).await?;
        let runtime = self.get_api_runtime().await?.clone();
        let scramble_id = self
            .fetch_api_scramble_id(photo_id, &runtime)
            .await
            .unwrap_or_else(|| {
                if album_scramble_id > 0 {
                    album_scramble_id
                } else {
                    220_980
                }
            });
        parse_api_photo(
            &response.data,
            photo_id,
            chapter_index,
            scramble_id,
            &response.api_domain,
            &runtime.image_domains,
        )
    }

    async fn get_api_runtime(&self) -> Result<&ApiRuntime> {
        self.api_runtime
            .get_or_try_init(|| async {
                Ok::<_, anyhow::Error>(self.initialize_api_runtime().await)
            })
            .await
    }

    async fn initialize_api_runtime(&self) -> ApiRuntime {
        let api_domains = self.fetch_api_domains().await.unwrap_or_else(|_| {
            FALLBACK_API_DOMAINS
                .iter()
                .map(|value| (*value).to_owned())
                .collect()
        });
        let mut image_domains = FALLBACK_IMAGE_DOMAINS
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>();
        let mut app_version = APP_VERSION.to_owned();

        for domain in &api_domains {
            let Ok((body, timestamp)) = self
                .request_api_text(domain, "/setting", &[], &app_version, APP_TOKEN_SECRET)
                .await
            else {
                continue;
            };
            let Ok(setting) = decode_api_envelope(&body, &timestamp) else {
                continue;
            };
            if let Some(version) =
                value_string(&setting["jm3_version"]).filter(|value| valid_app_version(value))
            {
                app_version = version;
            }
            if let Some(image_domain) =
                value_string(&setting["img_host"]).and_then(|value| normalize_domain(&value))
            {
                image_domains.retain(|domain| domain != &image_domain);
                image_domains.insert(0, image_domain);
            }
            break;
        }

        ApiRuntime {
            api_domains,
            image_domains,
            app_version,
        }
    }

    async fn fetch_api_domains(&self) -> Result<Vec<String>> {
        for endpoint in API_DOMAIN_SERVER_URLS {
            let response = match self.client.get(*endpoint).send().await {
                Ok(response) if response.status().is_success() => response,
                Ok(_) => continue,
                Err(_) => continue,
            };
            let body = match response.text().await {
                Ok(body) => body,
                Err(_) => continue,
            };
            let body = body.trim_start_matches(|character: char| !character.is_ascii());
            let Ok(decoded) = decode_api_data(body, "", API_DOMAIN_SERVER_SECRET) else {
                continue;
            };
            let Ok(data) = serde_json::from_str::<Value>(&decoded) else {
                continue;
            };
            let Some(servers) = data["Server"].as_array() else {
                continue;
            };
            let domains = unique_domains(servers.iter().filter_map(value_string));
            if !domains.is_empty() {
                return Ok(domains);
            }
        }

        bail!("Could not refresh the mobile API domain list")
    }

    async fn fetch_api_data(
        &self,
        path: &str,
        query: &[(&'static str, String)],
    ) -> Result<ApiData> {
        let runtime = self.get_api_runtime().await?.clone();
        let mut errors = Vec::new();
        for domain in &runtime.api_domains {
            let (body, timestamp) = match self
                .request_api_text(domain, path, query, &runtime.app_version, APP_TOKEN_SECRET)
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    errors.push(format!("{domain}: {error:#}"));
                    continue;
                }
            };
            match decode_api_envelope(&body, &timestamp) {
                Ok(data) => {
                    return Ok(ApiData {
                        data,
                        api_domain: domain.clone(),
                    });
                }
                Err(error) => errors.push(format!("{domain}: {error:#}")),
            }
        }
        bail!(
            "Mobile API {path} failed on all configured domains: {}",
            errors.join(" | ")
        )
    }

    async fn fetch_api_scramble_id(&self, photo_id: &str, runtime: &ApiRuntime) -> Option<u64> {
        let version = runtime.app_version.as_str();
        let version_timestamp = current_timestamp();
        let query = vec![
            ("id", photo_id.to_owned()),
            ("mode", "vertical".to_owned()),
            ("page", "0".to_owned()),
            ("app_img_shunt", "1".to_owned()),
            ("express", "off".to_owned()),
            ("v", version_timestamp),
        ];
        for domain in &runtime.api_domains {
            let Ok((body, _)) = self
                .request_api_text(
                    domain,
                    "/chapter_view_template",
                    &query,
                    version,
                    APP_SCRAMBLE_SECRET,
                )
                .await
            else {
                continue;
            };
            if let Some(value) = parse_api_scramble_id(&body) {
                return Some(value);
            }
        }
        None
    }

    async fn request_api_text(
        &self,
        domain: &str,
        path: &str,
        query: &[(&'static str, String)],
        app_version: &str,
        token_secret: &str,
    ) -> Result<(String, String)> {
        let timestamp = current_timestamp();
        let token = format!("{:x}", md5::compute(format!("{timestamp}{token_secret}")));
        let tokenparam = format!("{timestamp},{app_version}");
        let mut url =
            Url::parse(&format!("https://{domain}{path}")).context("Invalid mobile API URL")?;
        if !query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(query.iter().map(|(key, value)| (*key, value.as_str())));
        }
        let mut last_error = String::from("request failed");
        for attempt in 0..=self.config.retries {
            let request = self
                .client
                .get(url.clone())
                .header(USER_AGENT, APP_USER_AGENT)
                .header(ACCEPT, "*/*")
                .header(ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9,en-US;q=0.8,en;q=0.7")
                .header("token", &token)
                .header("tokenparam", &tokenparam);
            let request = if let Some(cookie) = &self.config.cookies {
                request.header(COOKIE, cookie)
            } else {
                request
            };
            match request.send().await {
                Ok(response) if response.status().is_success() => {
                    return Ok((
                        response
                            .text()
                            .await
                            .context("Could not read API response")?,
                        timestamp,
                    ));
                }
                Ok(response) => last_error = format!("HTTP {} for {url}", response.status()),
                Err(error) => last_error = format!("{error} for {url}"),
            }
            if attempt < self.config.retries {
                let delay = 400u64.saturating_mul(1u64 << attempt.min(6));
                sleep(Duration::from_millis(delay)).await;
            }
        }
        bail!("{} after {} attempts", last_error, self.config.retries + 1)
    }

    async fn fetch_html(&self, url: &str) -> Result<String> {
        let response = self.request_with_retry(url).await?;
        let text = response
            .text()
            .await
            .context("Could not read HTML response")?;
        if text.contains("Just a moment...") || text.contains("cf-challenge") {
            bail!(
                "The site returned a Cloudflare challenge. Configure a working domain, proxy, or browser cookies."
            );
        }
        Ok(text)
    }

    async fn fetch_bytes(&self, url: &str, task: &ImageTask) -> Result<Vec<u8>> {
        let mut last_error = String::from("request failed");
        for attempt in 0..=self.config.retries {
            let mut request = self.client.get(url).header(REFERER, &task.referer);
            if task.api_image_headers {
                request = request
                    .header(USER_AGENT, APP_USER_AGENT)
                    .header(
                        ACCEPT,
                        "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                    )
                    .header(ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9,en-US;q=0.8,en;q=0.7")
                    .header("X-Requested-With", "com.JMComic3.app");
            }
            let request = if let Some(cookie) = &self.config.cookies {
                request.header(COOKIE, cookie)
            } else {
                request
            };
            match request.send().await {
                Ok(response) if response.status().is_success() => {
                    return response
                        .bytes()
                        .await
                        .map(|bytes| bytes.to_vec())
                        .context("Could not read image response");
                }
                Ok(response) => last_error = format!("HTTP {} for {url}", response.status()),
                Err(error) => last_error = format!("{error} for {url}"),
            }
            if attempt < self.config.retries {
                let delay = 400u64.saturating_mul(1u64 << attempt.min(6));
                sleep(Duration::from_millis(delay)).await;
            }
        }
        bail!("{} after {} attempts", last_error, self.config.retries + 1)
    }

    async fn request_with_retry(&self, url: &str) -> Result<Response> {
        self.request_with_referer(url, None).await
    }

    async fn request_with_referer(&self, url: &str, referer: Option<&str>) -> Result<Response> {
        let mut last_error = String::from("request failed");
        for attempt in 0..=self.config.retries {
            let mut request = self.client.get(url);
            if let Some(referer) = referer {
                request = request.header(REFERER, referer);
            }
            let request = if let Some(cookie) = &self.config.cookies {
                request.header(COOKIE, cookie)
            } else {
                request
            };
            match request.send().await {
                Ok(response) if response.status().is_success() => return Ok(response),
                Ok(response) => {
                    last_error = format!("HTTP {} for {url}", response.status());
                }
                Err(error) => last_error = format!("{error} for {url}"),
            }
            if attempt < self.config.retries {
                let delay = 400u64.saturating_mul(1u64 << attempt.min(6));
                sleep(Duration::from_millis(delay)).await;
            }
        }
        bail!("{} after {} attempts", last_error, self.config.retries + 1)
    }

    fn site_path(&self, path: &str) -> Result<Url> {
        let mut url = self.site_url.clone();
        url.set_path(path);
        url.set_query(None);
        Ok(url)
    }
}

fn decode_api_envelope(body: &str, timestamp: &str) -> Result<Value> {
    let envelope: Value = serde_json::from_str(body).context("API response was not JSON")?;
    let code = envelope["code"]
        .as_i64()
        .or_else(|| envelope["code"].as_str()?.parse::<i64>().ok())
        .unwrap_or_default();
    if code != 200 {
        bail!(
            "API returned code {code}: {}",
            value_string(&envelope["msg"]).unwrap_or_else(|| "unknown API error".to_owned())
        );
    }
    let encoded = envelope["data"]
        .as_str()
        .context("API response did not include encrypted data")?;
    let decoded = decode_api_data(encoded, timestamp, APP_DATA_SECRET)?;
    serde_json::from_str(&decoded).context("Decrypted API payload was not JSON")
}

fn decode_api_data(encoded: &str, timestamp: &str, secret: &str) -> Result<String> {
    let encrypted = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .context("Could not Base64-decode API payload")?;
    if encrypted.is_empty() || encrypted.len() % 16 != 0 {
        bail!("API payload has an invalid AES block length");
    }
    let key = format!("{:x}", md5::compute(format!("{timestamp}{secret}")));
    let mut buffer = encrypted;
    let decoded = ecb::Decryptor::<Aes256>::new_from_slice(key.as_bytes())
        .map_err(|_| anyhow::anyhow!("Could not initialize API AES key"))?
        .decrypt_padded_mut::<Pkcs7>(&mut buffer)
        .map_err(|_| anyhow::anyhow!("Could not AES-decrypt API payload"))?;
    String::from_utf8(decoded.to_vec()).context("Decrypted API payload was not UTF-8")
}

fn current_timestamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}

fn parse_api_scramble_id(body: &str) -> Option<u64> {
    SCRAMBLE_RE
        .captures(body)
        .and_then(|capture| capture.get(1))
        .and_then(|value| value.as_str().parse::<u64>().ok())
        .filter(|value| *value > 0)
}

fn value_string(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.trim().is_empty() => Some(value.trim().to_owned()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn valid_app_version(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.')
        && value.chars().any(|character| character.is_ascii_digit())
}

fn normalize_domain(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let candidate = if value.contains("://") {
        Url::parse(value).ok()?
    } else {
        Url::parse(&format!("https://{value}")).ok()?
    };
    if candidate.scheme() != "https"
        || !candidate.username().is_empty()
        || candidate.password().is_some()
        || candidate.port().is_some()
        || candidate.path() != "/"
        || candidate.query().is_some()
        || candidate.fragment().is_some()
    {
        return None;
    }
    candidate.host_str().map(|host| host.to_ascii_lowercase())
}

fn unique_domains(domains: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    domains
        .into_iter()
        .filter_map(|domain| normalize_domain(&domain))
        .filter(|domain| seen.insert(domain.clone()))
        .collect()
}

fn parse_api_album(data: &Value, requested_id: &str) -> Result<Album> {
    let id = value_string(&data["id"]).unwrap_or_else(|| requested_id.to_owned());
    let name = value_string(&data["name"]).context("API album did not include a name")?;
    let series_id = value_string(&data["series_id"]).unwrap_or_else(|| "0".to_owned());
    let total_pages = value_string(&data["total_photos"])
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0);
    let mut chapters = Vec::new();
    let mut seen = HashSet::new();
    if let Some(series) = data["series"].as_array() {
        for (position, item) in series.iter().enumerate() {
            let Some(chapter_id) = value_string(&item["id"]) else {
                continue;
            };
            if !chapter_id
                .chars()
                .all(|character| character.is_ascii_digit())
                || !seen.insert(chapter_id.clone())
            {
                continue;
            }
            let index = value_string(&item["sort"])
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|value| *value > 0)
                .unwrap_or(position + 1);
            let chapter_name =
                value_string(&item["name"]).unwrap_or_else(|| format!("Chapter {index}"));
            chapters.push(Chapter {
                id: chapter_id,
                index,
                name: chapter_name,
            });
        }
    }
    chapters.sort_by_key(|chapter| chapter.index);
    if chapters.is_empty() {
        chapters.push(Chapter {
            id: id.clone(),
            index: 1,
            name: name.clone(),
        });
    }
    Ok(Album {
        id,
        name,
        series_id,
        total_pages,
        chapters,
        scramble_id: 0,
    })
}

fn parse_api_photo(
    data: &Value,
    requested_id: &str,
    chapter_index: usize,
    scramble_id: u64,
    api_domain: &str,
    image_domains: &[String],
) -> Result<Photo> {
    let id = value_string(&data["id"]).unwrap_or_else(|| requested_id.to_owned());
    let name = value_string(&data["name"]).unwrap_or_else(|| format!("Chapter {requested_id}"));
    let page_names = data["images"]
        .as_array()
        .context("API chapter did not include an image list")?;
    if page_names.is_empty() {
        bail!("API chapter {requested_id} contains no images");
    }
    let api_domain = normalize_domain(api_domain).context("Invalid API image referer domain")?;
    let image_domains = unique_domains(image_domains.iter().cloned());
    let mut images = Vec::with_capacity(page_names.len());
    let mut seen = HashSet::new();
    for page in page_names {
        let Some(raw_filename) = value_string(page) else {
            continue;
        };
        let filename = Path::new(&raw_filename)
            .file_name()
            .and_then(|value| value.to_str())
            .filter(|value| *value == raw_filename)
            .context("Invalid image filename in API chapter")?
            .to_owned();
        if !seen.insert(filename.clone()) {
            continue;
        }
        let fallback_urls = image_domains
            .iter()
            .filter_map(|domain| {
                Url::parse(&format!("https://{domain}/media/photos/{id}/{filename}"))
                    .ok()
                    .map(|url| url.to_string())
            })
            .collect::<Vec<_>>();
        let url = fallback_urls
            .first()
            .context("No image CDN domain is configured")?
            .clone();
        images.push(ImageTask {
            url,
            fallback_urls,
            filename,
            chapter_id: id.clone(),
            chapter_index,
            scramble_id,
            referer: format!("https://{api_domain}/"),
            api_image_headers: true,
        });
    }
    if images.is_empty() {
        bail!("API chapter {requested_id} has no valid image filenames");
    }
    Ok(Photo { id, name, images })
}

fn parse_album(html: &str, requested_id: &str) -> Result<Album> {
    let html = decode_embedded_html(html)?;
    let document = Html::parse_document(&html);
    let title_selector = Selector::parse("#book-name").expect("valid title selector");
    let title = document
        .select(&title_selector)
        .next()
        .map(|element| element.text().collect::<String>())
        .or_else(|| {
            let title_selector = Selector::parse("title").ok()?;
            document
                .select(&title_selector)
                .next()
                .map(|element| element.text().collect())
        })
        .map(|value| clean_text(&value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("Album {requested_id}"));

    let mut chapters = Vec::new();
    let mut seen = HashSet::new();
    let data_album_selector = Selector::parse("[data-album]").expect("valid data-album selector");
    for element in document.select(&data_album_selector) {
        let Some(id) = element.value().attr("data-album") else {
            continue;
        };
        let name = clean_text(&element.text().collect::<String>());
        let Some(index) = CHAPTER_INDEX_RE
            .captures(&name)
            .and_then(|capture| capture.get(1))
            .and_then(|value| value.as_str().parse::<usize>().ok())
        else {
            continue;
        };
        if !id.chars().all(|character| character.is_ascii_digit()) || !seen.insert(id.to_owned()) {
            continue;
        }
        chapters.push(Chapter {
            id: id.to_owned(),
            index,
            name,
        });
    }
    if chapters.is_empty() {
        let link_selector = Selector::parse("a[href]").expect("valid link selector");
        for element in document.select(&link_selector) {
            let Some(href) = element.value().attr("href") else {
                continue;
            };
            let Some(id) = PHOTO_ROUTE_RE
                .captures(href)
                .and_then(|captures| captures.get(1))
                .map(|value| value.as_str())
            else {
                continue;
            };
            let name = clean_text(&element.text().collect::<String>());
            let Some(index) = CHAPTER_INDEX_RE
                .captures(&name)
                .and_then(|capture| capture.get(1))
                .and_then(|value| value.as_str().parse::<usize>().ok())
            else {
                continue;
            };
            if !seen.insert(id.to_owned()) {
                continue;
            }
            chapters.push(Chapter {
                id: id.to_owned(),
                index,
                name,
            });
        }
    }
    chapters.sort_by_key(|chapter| chapter.index);
    if chapters.is_empty() {
        chapters.push(Chapter {
            id: requested_id.to_owned(),
            index: 1,
            name: title.clone(),
        });
    }

    let scramble_id = SCRAMBLE_RE
        .captures(&html)
        .and_then(|capture| capture.get(1))
        .and_then(|value| value.as_str().parse::<u64>().ok())
        .unwrap_or(220_980);
    let album_id = ALBUM_ID_RE
        .captures(&html)
        .and_then(|capture| capture.get(1))
        .map(|capture| capture.as_str().to_owned())
        .unwrap_or_else(|| requested_id.to_owned());

    Ok(Album {
        id: album_id,
        name: title,
        series_id: "0".to_owned(),
        total_pages: None,
        chapters,
        scramble_id,
    })
}

fn parse_photo(
    html: &str,
    requested_id: &str,
    chapter_index: usize,
    album_scramble_id: u64,
) -> Result<Photo> {
    let document = Html::parse_document(html);
    let title_selector = Selector::parse("title").expect("valid title selector");
    let name = document
        .select(&title_selector)
        .next()
        .map(|element| element.text().collect::<String>())
        .map(|value| value.split('|').next().unwrap_or(&value).to_owned())
        .map(|value| clean_text(&value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("Chapter {requested_id}"));
    let scramble_id = SCRAMBLE_RE
        .captures(html)
        .and_then(|capture| capture.get(1))
        .and_then(|value| value.as_str().parse::<u64>().ok())
        .filter(|value| *value != 0)
        .unwrap_or(if album_scramble_id == 0 {
            220_980
        } else {
            album_scramble_id
        });

    let first_image_selector =
        Selector::parse("img[data-original], img[src]").expect("valid image selector");
    let first_image_url = document.select(&first_image_selector).find_map(|element| {
        let value = element
            .value()
            .attr("data-original")
            .or_else(|| element.value().attr("src"))?;
        if value.contains("/media/photos/") {
            Some(value.to_owned())
        } else {
            None
        }
    });

    let mut filenames = PAGE_ARR_RE
        .captures(html)
        .and_then(|capture| capture.get(1))
        .and_then(|value| serde_json::from_str::<Vec<String>>(value.as_str()).ok())
        .unwrap_or_default();
    if filenames.is_empty() {
        let image_urls = document
            .select(&first_image_selector)
            .filter_map(|element| {
                let value = element
                    .value()
                    .attr("data-original")
                    .or_else(|| element.value().attr("src"))?;
                value.contains("/media/photos/").then(|| value.to_owned())
            })
            .collect::<Vec<_>>();
        filenames = image_urls
            .into_iter()
            .filter_map(|url| Url::parse(&url).ok())
            .filter_map(|url| url.path_segments()?.next_back().map(str::to_owned))
            .collect();
    }
    if filenames.is_empty() {
        bail!("No image list found in chapter {requested_id}");
    }

    let base_url = first_image_url
        .as_deref()
        .and_then(|value| Url::parse(value).ok())
        .context("Could not find the original image URL in the chapter page")?;
    let image_dir = base_url
        .path()
        .rsplit_once('/')
        .map(|(prefix, _)| prefix.to_owned())
        .context("Could not determine image directory")?;
    let mut images = Vec::with_capacity(filenames.len());
    let mut seen_filenames = HashSet::new();
    for raw_filename in filenames {
        let filename = Path::new(&raw_filename)
            .file_name()
            .and_then(|value| value.to_str())
            .context("Invalid image filename in page_arr")?
            .to_owned();
        if !seen_filenames.insert(filename.clone()) {
            continue;
        }
        let mut url = base_url.clone();
        url.set_path(&format!("{image_dir}/{filename}"));
        images.push(ImageTask {
            url: url.to_string(),
            fallback_urls: Vec::new(),
            filename,
            chapter_id: requested_id.to_owned(),
            chapter_index,
            scramble_id,
            referer: String::new(),
            api_image_headers: false,
        });
    }

    Ok(Photo {
        id: requested_id.to_owned(),
        name,
        images,
    })
}

fn decode_embedded_html(html: &str) -> Result<String> {
    let Some(capture) = BASE64_HTML_RE.captures(html) else {
        return Ok(html.to_owned());
    };
    let encoded = capture
        .get(1)
        .context("Missing embedded HTML payload")?
        .as_str();
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded)
        .context("Could not decode embedded album HTML")?;
    String::from_utf8(bytes).context("Embedded album HTML is not UTF-8")
}

fn clean_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn select_album_chapters(
    chapters: &[Chapter],
    selected_ids: Option<&[String]>,
    album_id: &str,
) -> Result<Vec<Chapter>> {
    let Some(selected_ids) = selected_ids else {
        return Ok(chapters.to_vec());
    };
    if selected_ids.is_empty() {
        bail!("At least one chapter must be selected for album {album_id}");
    }

    let requested: std::collections::HashSet<&str> =
        selected_ids.iter().map(String::as_str).collect();
    let selected: Vec<_> = chapters
        .iter()
        .filter(|chapter| requested.contains(chapter.id.as_str()))
        .cloned()
        .collect();
    let found: std::collections::HashSet<&str> =
        selected.iter().map(|chapter| chapter.id.as_str()).collect();
    let missing = requested
        .iter()
        .filter(|chapter_id| !found.contains(**chapter_id))
        .copied()
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        bail!(
            "Chapter(s) {} were not found in album {album_id}",
            missing.join(", ")
        );
    }

    Ok(selected)
}

fn safe_component(value: &str) -> String {
    let filtered = value
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .collect::<String>();
    let trimmed = filtered.trim_matches([' ', '.']);
    if trimmed.is_empty() {
        "untitled".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_multiple_chapters_in_album_order() {
        let chapters = vec![
            Chapter {
                id: "101".to_owned(),
                index: 1,
                name: "First".to_owned(),
            },
            Chapter {
                id: "102".to_owned(),
                index: 2,
                name: "Second".to_owned(),
            },
            Chapter {
                id: "103".to_owned(),
                index: 3,
                name: "Third".to_owned(),
            },
        ];
        let selected_ids = vec!["103".to_owned(), "101".to_owned()];

        let selected = select_album_chapters(&chapters, Some(&selected_ids), "album-1")
            .expect("known chapter IDs should be selected");

        assert_eq!(
            selected
                .iter()
                .map(|chapter| chapter.id.as_str())
                .collect::<Vec<_>>(),
            ["101", "103"]
        );
    }

    #[test]
    fn parses_album_photo_and_url_targets() {
        assert_eq!(DownloadTarget::parse("JM12345").unwrap().id, "12345");
        assert_eq!(
            DownloadTarget::parse("p456").unwrap().kind,
            TargetKind::Photo
        );
        assert_eq!(
            DownloadTarget::parse("https://example.test/photo/789")
                .unwrap()
                .id,
            "789"
        );
        assert_eq!(
            DownloadTarget::parse("https://example.test/album/321")
                .unwrap()
                .kind,
            TargetKind::Album
        );
        assert_eq!(
            DownloadTarget::parse("https://18comic.vip/album/?id=654321")
                .unwrap()
                .id,
            "654321"
        );
        assert_eq!(
            DownloadTarget::parse("https://18comic.vip/photo/?id=654321")
                .unwrap()
                .kind,
            TargetKind::Photo
        );
    }

    #[test]
    fn parses_chapters_from_album_html() {
        let html = r#"
            <h1 id="book-name">Test Album</h1>
            <span class="number">車號：JM123</span>
            <a href="/photo/125">第2話 後編</a>
            <a href="/photo/124">第1話 前編</a>
        "#;
        let album = parse_album(html, "123").unwrap();
        assert_eq!(album.name, "Test Album");
        assert_eq!(album.chapters[0].id, "124");
        assert_eq!(album.chapters[1].id, "125");
    }

    #[test]
    fn parses_data_album_episode_list() {
        let html = r#"
            <h1 id="book-name">Test Album</h1>
            <div data-album="125">第2話 後編</div>
            <div data-album="124">第1話 前編</div>
        "#;
        let album = parse_album(html, "123").unwrap();
        assert_eq!(album.chapters[0].id, "124");
        assert_eq!(album.chapters[1].id, "125");
    }

    #[test]
    fn parses_photo_image_list_and_preserves_version_query() {
        let html = r#"
            <title>Chapter name | JMComic</title>
            <script>
                var scramble_id = 220980;
                var page_arr = ["00001.webp", "00002.webp"];
            </script>
            <img id="album_photo_1" data-original="https://cdn.example/media/photos/456/00001.webp?v=1700000000">
        "#;
        let photo = parse_photo(html, "456", 1, 220_980).unwrap();
        assert_eq!(photo.name, "Chapter name");
        assert_eq!(photo.images.len(), 2);
        assert!(photo.images[1].url.ends_with("00002.webp?v=1700000000"));
    }

    #[test]
    fn uses_single_album_as_a_chapter_when_no_links_exist() {
        let album = parse_album("<h1 id='book-name'>One shot</h1>", "99").unwrap();
        assert_eq!(album.chapters.len(), 1);
        assert_eq!(album.chapters[0].id, "99");
    }

    #[test]
    fn maps_mobile_api_album_series() {
        let data = serde_json::json!({
            "id": "350234",
            "name": "Sample album",
            "series_id": "350234",
            "total_photos": "50",
            "series": [
                {"id": "350236", "sort": "2", "name": "第2话"},
                {"id": "350235", "sort": "1", "name": "第1话"}
            ]
        });

        let album = parse_api_album(&data, "350234").unwrap();

        assert_eq!(album.id, "350234");
        assert_eq!(album.series_id, "350234");
        assert_eq!(album.total_pages, Some(50));
        assert_eq!(
            album
                .chapters
                .iter()
                .map(|chapter| chapter.id.as_str())
                .collect::<Vec<_>>(),
            ["350235", "350236"]
        );
    }

    #[test]
    fn maps_mobile_api_single_chapter_album() {
        let data = serde_json::json!({
            "id": "350234",
            "name": "One shot",
            "series": []
        });

        let album = parse_api_album(&data, "350234").unwrap();

        assert_eq!(album.chapters.len(), 1);
        assert_eq!(album.chapters[0].id, "350234");
        assert_eq!(album.chapters[0].name, "One shot");
    }

    #[test]
    fn parses_scramble_id_from_mobile_chapter_template() {
        assert_eq!(
            parse_api_scramble_id("<script>var scramble_id = 220980;</script>"),
            Some(220_980)
        );
        assert_eq!(
            parse_api_scramble_id("<html>no scramble value</html>"),
            None
        );
    }

    #[test]
    fn maps_mobile_api_chapter_image_names_and_hosts() {
        let data = serde_json::json!({
            "id": "350235",
            "name": "Chapter 1",
            "images": ["00001.webp", "00002.webp"]
        });

        let photo = parse_api_photo(
            &data,
            "350235",
            1,
            220_980,
            "api.example.test",
            &["cdn.example.test".to_owned()],
        )
        .unwrap();

        assert_eq!(photo.images.len(), 2);
        assert_eq!(photo.images[0].chapter_id, "350235");
        assert_eq!(photo.images[0].scramble_id, 220_980);
        assert!(
            photo.images[0]
                .url
                .ends_with("/media/photos/350235/00001.webp")
        );
        assert!(Url::parse(&photo.images[0].url).unwrap().query().is_none());
        assert_eq!(photo.images[0].referer, "https://api.example.test/");
    }
}
