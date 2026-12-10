use jmcomic_rs::config::{Config, OutputFormat};
use jmcomic_rs::downloader::{
    AlbumInfo, DownloadProgress, DownloadResult, DownloadTarget, Downloader,
};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

fn app_output_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let base_dir = if cfg!(target_os = "android") {
        app.path()
            .download_dir()
            .or_else(|_| app.path().app_data_dir())
    } else {
        app.path().app_data_dir()
    }
    .map_err(|error| format!("无法确定应用下载目录：{error}"))?;
    let path = base_dir.join("JMComic").join("downloads");
    std::fs::create_dir_all(&path)
        .map_err(|error| format!("无法创建下载目录 {}：{error}", path.display()))?;
    Ok(path)
}

#[tauri::command]
fn get_default_output_dir(app: AppHandle) -> Result<String, String> {
    app_output_dir(&app).map(|path| path.to_string_lossy().into_owned())
}

#[tauri::command]
async fn pick_output_dir(app: AppHandle, current: Option<String>) -> Option<String> {
    #[cfg(desktop)]
    {
        return tauri::async_runtime::spawn_blocking(move || {
            let dialog = app.dialog().file();
            let dialog = match current.filter(|path| !path.trim().is_empty()) {
                Some(path) => dialog.set_directory(path),
                None => dialog,
            };
            dialog
                .blocking_pick_folder()
                .and_then(|path| path.into_path().ok())
                .map(|path| path.to_string_lossy().into_owned())
        })
        .await
        .ok()
        .flatten();
    }

    #[cfg(not(desktop))]
    {
        let _ = (app, current);
        None
    }
}

#[tauri::command]
fn open_output_folder(app: AppHandle, output_path: String) -> Result<(), String> {
    let output_path = PathBuf::from(output_path);
    let folder_path = if output_path.is_dir() {
        output_path
    } else {
        output_path
            .parent()
            .filter(|path| path.is_dir())
            .map(PathBuf::from)
            .ok_or_else(|| "找不到下载文件所在的文件夹".to_owned())?
    };

    #[cfg(desktop)]
    {
        app.opener()
            .open_path(folder_path.to_string_lossy().into_owned(), None::<&str>)
            .map_err(|error| format!("无法打开保存文件夹：{error}"))
    }

    #[cfg(not(desktop))]
    {
        let _ = (app, folder_path);
        Err("当前平台不支持打开下载文件夹".to_owned())
    }
}

#[tauri::command]
async fn lookup_album(target: String) -> Result<AlbumInfo, String> {
    let target =
        DownloadTarget::parse(&target).map_err(|error| format!("无效的 JM 号：{error}"))?;
    let downloader = Downloader::new(Config::default())
        .map_err(|error| format!("初始化下载器失败：{error:#}"))?;
    let album = downloader
        .get_info(target)
        .await
        .map_err(|error| format!("查询失败：{error:#}"))?;
    Ok(album)
}

#[tauri::command]
async fn download_album(
    app: AppHandle,
    target: String,
    chapters: Option<Vec<String>>,
    format: String,
    output_dir: Option<String>,
) -> Result<DownloadResult, String> {
    let mut config = Config::default();
    config.output_format = OutputFormat::from_name(&format).map_err(|error| error.to_string())?;
    config.output_dir = match output_dir.filter(|value| !value.trim().is_empty()) {
        Some(path) if !cfg!(target_os = "android") => PathBuf::from(path),
        _ => app_output_dir(&app)?,
    };
    config
        .validate()
        .map_err(|error| format!("配置无效：{error:#}"))?;

    let target =
        DownloadTarget::parse(&target).map_err(|error| format!("无效的 JM 号：{error}"))?;
    let downloader =
        Downloader::new(config).map_err(|error| format!("初始化下载器失败：{error:#}"))?;
    let progress_app = app.clone();
    downloader
        .download_with_selected_chapters(
            target,
            chapters.as_deref(),
            move |progress: DownloadProgress| {
                let _ = progress_app.emit("download-progress", progress);
            },
        )
        .await
        .map_err(|error| format!("下载失败：{error:#}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_default_output_dir,
            pick_output_dir,
            open_output_folder,
            lookup_album,
            download_album
        ])
        .run(tauri::generate_context!())
        .expect("error while running JMComic Downloader");
}
