use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    Images,
    Zip,
    Pdf,
}

impl OutputFormat {
    pub fn from_name(name: &str) -> Result<Self> {
        match name.to_ascii_lowercase().as_str() {
            "images" | "image" => Ok(Self::Images),
            "zip" => Ok(Self::Zip),
            "pdf" => Ok(Self::Pdf),
            _ => bail!("format must be images, zip, or pdf"),
        }
    }

    pub fn extension(self) -> Option<&'static str> {
        match self {
            Self::Images => None,
            Self::Zip => Some("zip"),
            Self::Pdf => Some("pdf"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Site origin. Override this when the default domain is unavailable.
    pub site_url: String,
    pub output_dir: PathBuf,
    pub concurrency: usize,
    pub retries: usize,
    pub timeout_seconds: u64,
    pub output_format: OutputFormat,
    pub proxy: Option<String>,
    pub cookies: Option<String>,
}

#[derive(Debug, Default)]
pub struct ConfigOverrides {
    pub output_dir: Option<PathBuf>,
    pub site_url: Option<String>,
    pub concurrency: Option<usize>,
    pub retries: Option<usize>,
    pub output_format: Option<OutputFormat>,
    pub proxy: Option<String>,
    pub cookies: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            site_url: "https://18comic.vip".to_owned(),
            output_dir: PathBuf::from("downloads"),
            concurrency: 3,
            retries: 3,
            timeout_seconds: 30,
            output_format: OutputFormat::Images,
            proxy: None,
            cookies: None,
        }
    }
}

impl Config {
    pub fn load(explicit_path: Option<&Path>) -> Result<Self> {
        let path = explicit_path
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("JM_OPTION_PATH").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("jmcomic.toml"));

        if !path.exists() {
            if explicit_path.is_some() || std::env::var_os("JM_OPTION_PATH").is_some() {
                bail!("Config file does not exist: {}", path.display());
            }
            return Ok(Self::default());
        }

        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Could not read config file {}", path.display()))?;
        toml::from_str(&text)
            .with_context(|| format!("Could not parse config file {}", path.display()))
    }

    pub fn write_default(path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(&Self::default())?;
        std::fs::write(path, text)
            .with_context(|| format!("Could not write config file {}", path.display()))
    }

    pub fn apply_overrides(&mut self, overrides: ConfigOverrides) {
        if let Some(value) = overrides.output_dir {
            self.output_dir = value;
        }
        if let Some(value) = overrides.site_url {
            self.site_url = value;
        }
        if let Some(value) = overrides.concurrency {
            self.concurrency = value;
        }
        if let Some(value) = overrides.retries {
            self.retries = value;
        }
        if let Some(value) = overrides.output_format {
            self.output_format = value;
        }
        if let Some(value) = overrides.proxy {
            self.proxy = Some(value);
        }
        if let Some(value) = overrides.cookies {
            self.cookies = Some(value);
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.concurrency == 0 {
            bail!("concurrency must be at least 1");
        }
        if self.timeout_seconds == 0 {
            bail!("timeout_seconds must be at least 1");
        }
        let site_url =
            url::Url::parse(&self.site_url).context("site_url must be an absolute URL")?;
        if !matches!(site_url.scheme(), "http" | "https") {
            bail!("site_url must use http or https");
        }
        Ok(())
    }
}
