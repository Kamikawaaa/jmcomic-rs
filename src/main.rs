use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use jmcomic_rs::config::{Config, ConfigOverrides, OutputFormat};
use jmcomic_rs::downloader::{DownloadTarget, Downloader};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "jmcomic-rs",
    version,
    about = "JMComic album and chapter downloader"
)]
struct Cli {
    #[arg(
        long,
        global = true,
        help = "Path to a TOML config file. Defaults to JM_OPTION_PATH or jmcomic.toml"
    )]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Download one or more album IDs, chapter IDs, or JMComic links
    Download {
        #[arg(required = true, value_name = "ID_OR_URL")]
        targets: Vec<String>,
        #[arg(
            long,
            value_name = "ID",
            help = "Download only this chapter from each album target"
        )]
        chapter: Option<String>,
        #[arg(short, long, value_name = "DIR")]
        output: Option<PathBuf>,
        #[arg(long, value_name = "URL")]
        site_url: Option<String>,
        #[arg(long, value_name = "N")]
        concurrency: Option<usize>,
        #[arg(long, value_name = "N")]
        retries: Option<usize>,
        #[arg(long, value_enum)]
        format: Option<OutputFormat>,
        #[arg(long, value_name = "URL", help = "HTTP or SOCKS5 proxy")]
        proxy: Option<String>,
        #[arg(
            long,
            value_name = "COOKIE",
            help = "Cookie header, for example key=value; key2=value2"
        )]
        cookies: Option<String>,
    },
    /// Fetch album metadata and print its chapters
    Info {
        #[arg(value_name = "ID_OR_URL")]
        target: String,
        #[arg(long, value_name = "URL")]
        site_url: Option<String>,
        #[arg(long, value_name = "URL")]
        proxy: Option<String>,
        #[arg(long, value_name = "COOKIE")]
        cookies: Option<String>,
    },
    /// Write a starter jmcomic.toml configuration file
    InitConfig {
        #[arg(short, long, default_value = "jmcomic.toml", value_name = "FILE")]
        output: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::InitConfig { output } => {
            Config::write_default(&output)?;
            println!("Wrote {}", output.display());
        }
        Command::Download {
            targets,
            chapter,
            output,
            site_url,
            concurrency,
            retries,
            format,
            proxy,
            cookies,
        } => {
            let mut config = Config::load(cli.config.as_deref())?;
            config.apply_overrides(ConfigOverrides {
                output_dir: output,
                site_url,
                concurrency,
                retries,
                output_format: format,
                proxy,
                cookies,
            });
            config.validate()?;
            let downloader = Downloader::new(config)?;
            let chapter = chapter
                .as_deref()
                .map(DownloadTarget::parse)
                .transpose()?
                .map(|target| target.id);

            for raw_target in targets {
                let target = DownloadTarget::parse(&raw_target)
                    .with_context(|| format!("Could not parse target {raw_target:?}"))?;
                downloader.download(target, chapter.as_deref()).await?;
            }
        }
        Command::Info {
            target,
            site_url,
            proxy,
            cookies,
        } => {
            let mut config = Config::load(cli.config.as_deref())?;
            config.apply_overrides(ConfigOverrides {
                site_url,
                proxy,
                cookies,
                ..ConfigOverrides::default()
            });
            config.validate()?;
            let downloader = Downloader::new(config)?;
            let target = DownloadTarget::parse(&target)?;
            downloader.show_info(target).await?;
        }
    }
    Ok(())
}
