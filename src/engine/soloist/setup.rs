//! Keeps Windence's own copy of Soloist: gets it from Spotify, gives it the
//! listener's key and removes it again.
//!
//! The program file is put in place last, so Soloist is set up exactly when
//! that file exists. Its modification time is the date of the build.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result, bail, ensure};
use chrono::{DateTime, Days, NaiveDate, Utc};
use futures::StreamExt as _;
use tokio::io::AsyncWriteExt as _;

use super::SoloistEngine;

/// Spotify does not allow passing Soloist on, so every copy comes from here.
const ARCHIVE_URL: &str =
    "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip";
const PROGRAM_FILE: &str = "soloist.exe";
/// The archive is about 10 MB and the program about 23 MB.
const MAX_BYTES: usize = 200 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const SAVE_KEY_TIMEOUT: Duration = Duration::from_secs(15);
/// Spotify makes a build stop working this long after its date.
const BUILD_LIFETIME: Days = Days::new(90);
/// Windows keeps a program's files locked for a moment after it has ended.
const FILE_ATTEMPTS: u32 = 10;
const FILE_RETRY: Duration = Duration::from_millis(200);

/// The folder that holds Soloist and everything it saves.
#[derive(Clone, Debug)]
pub struct Installation {
    folder: PathBuf,
}

impl Installation {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    pub(super) fn program(&self) -> PathBuf {
        self.folder.join(PROGRAM_FILE)
    }

    pub(super) fn data(&self) -> PathBuf {
        self.folder.join("data")
    }

    pub(super) fn cache(&self) -> PathBuf {
        self.folder.join("cache")
    }

    /// When the build stops working, or `None` if Soloist is not set up.
    pub fn expires(&self) -> Option<DateTime<Utc>> {
        DateTime::<Utc>::from(build_date(&self.program())?).checked_add_days(BUILD_LIFETIME)
    }

    /// Gets the newest build. Without a `key` this is an update: the saved key
    /// stays in use, and nothing changes if there is no newer build.
    /// `running` is ended only once the new build is ready to replace it.
    pub(crate) async fn install(
        &self,
        key: Option<String>,
        running: Option<SoloistEngine>,
    ) -> Result<()> {
        let archive = tokio::time::timeout(DOWNLOAD_TIMEOUT, download())
            .await
            .context("the download took too long")?
            .context("could not download Soloist from Spotify")?;
        let downloaded = self.folder.join("soloist.new.exe");
        tokio::fs::create_dir_all(self.data()).await?;
        tokio::fs::create_dir_all(self.cache()).await?;
        let target = downloaded.clone();
        tokio::task::spawn_blocking(move || unpack(&archive, &target))
            .await?
            .context("could not unpack Soloist")?;
        if key.is_none() && build_date(&downloaded) <= build_date(&self.program()) {
            std::fs::remove_file(&downloaded)?;
            return Ok(());
        }
        if let Some(running) = running {
            running.quit().await;
        }
        if let Some(key) = key {
            save_key(&downloaded, &self.data(), &key).await?;
        }
        retried(|| std::fs::rename(&downloaded, self.program()))
            .await
            .context("could not replace Soloist")
    }

    /// Deletes Soloist with its key and its sign-in.
    pub(crate) async fn remove(&self, running: Option<SoloistEngine>) -> Result<()> {
        if let Some(running) = running {
            running.quit().await;
        }
        retried(|| match std::fs::remove_dir_all(&self.folder) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        })
        .await
        .context("could not remove Soloist")
    }
}

/// Whether Soloist would take this as a key. Only Spotify can tell if it works.
pub fn valid_key(key: &str) -> bool {
    (1..=4096).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_graphic())
}

fn build_date(program: &Path) -> Option<SystemTime> {
    std::fs::metadata(program).ok()?.modified().ok()
}

async fn download() -> Result<Vec<u8>> {
    let response = reqwest::get(ARCHIVE_URL).await?.error_for_status()?;
    let mut chunks = response.bytes_stream();
    let mut archive = Vec::new();
    while let Some(chunk) = chunks.next().await {
        archive.extend_from_slice(&chunk?);
        ensure!(archive.len() <= MAX_BYTES, "the file is too large");
    }
    Ok(archive)
}

fn unpack(archive: &[u8], target: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive))?;
    let mut entry = archive.by_name(PROGRAM_FILE)?;
    ensure!(entry.size() <= MAX_BYTES as u64, "the program is too large");
    let built = entry
        .last_modified()
        .and_then(|date| {
            NaiveDate::from_ymd_opt(date.year().into(), date.month().into(), date.day().into())
        })
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .context("the program has no date")?
        .and_utc();
    let mut file = std::fs::File::create(target)?;
    std::io::copy(&mut entry, &mut file)?;
    file.set_modified(SystemTime::from(built))?;
    Ok(())
}

/// Hands the key over on standard input: arguments show up in process lists.
async fn save_key(program: &Path, data: &Path, key: &str) -> Result<()> {
    let mut child = super::command(program)
        .arg("setup-api-key")
        .arg("--data-dir")
        .arg(data)
        .stdin(Stdio::piped())
        .spawn()
        .context("could not start Soloist")?;
    let mut input = child.stdin.take().context("Soloist takes no input")?;
    let status = tokio::time::timeout(SAVE_KEY_TIMEOUT, async {
        input.write_all(format!("{key}\n").as_bytes()).await?;
        drop(input);
        child.wait().await
    })
    .await
    .context("Soloist did not save the key in time")??;
    if !status.success() {
        log::warn!("soloist: saving the key ended with {status}");
        bail!("Soloist did not accept the key");
    }
    Ok(())
}

async fn retried(mut operation: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 1..FILE_ATTEMPTS {
        if operation().is_ok() {
            return Ok(());
        }
        tokio::time::sleep(FILE_RETRY).await;
    }
    operation()
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn installation() -> Installation {
        let name = format!("windence-soloist-{:032x}", rand::random::<u128>());
        Installation::new(std::env::temp_dir().join(name))
    }

    #[tokio::test]
    async fn an_unpacked_build_expires_90_days_after_its_date() {
        let installation = installation();
        std::fs::create_dir_all(&installation.folder).unwrap();
        assert_eq!(installation.expires(), None);

        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let date = zip::DateTime::from_date_and_time(2026, 12, 25, 18, 20, 48).unwrap();
        let options = zip::write::SimpleFileOptions::default().last_modified_time(date);
        archive.start_file(PROGRAM_FILE, options).unwrap();
        archive.write_all(b"program").unwrap();
        let archive = archive.finish().unwrap().into_inner();
        unpack(&archive, &installation.program()).unwrap();

        assert_eq!(std::fs::read(installation.program()).unwrap(), b"program");
        let expires = installation.expires().unwrap();
        assert_eq!(expires.date_naive().to_string(), "2027-03-25");

        installation.remove(None).await.unwrap();
        assert!(!installation.folder.exists());
        installation.remove(None).await.unwrap();
    }

    #[test]
    fn a_key_is_one_printable_word() {
        assert!(valid_key("abc-123_DEF="));
        for key in ["", "two words", "line\nbreak", "ключ"] {
            assert!(!valid_key(key), "{key:?}");
        }
    }
}
