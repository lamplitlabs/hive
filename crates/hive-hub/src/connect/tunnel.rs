//! An opt-in quick tunnel for the guest listener only. Never forward the hub.

use std::io::{self, BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Result, anyhow, ensure};

pub(super) struct Tunnel(Child);

impl Tunnel {
    pub(super) fn alive(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn executable() -> Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ])
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(format!("cloudflared{}", std::env::consts::EXE_SUFFIX)))
        .find(|file| file.is_file())
        .ok_or_else(|| {
            anyhow!("Install cloudflared and make it available on PATH to use a quick tunnel.")
        })
}

/// Blocking startup. Keep the guard until the guest room closes.
pub(super) fn start(port: u16) -> Result<(Tunnel, String)> {
    ensure!(
        port != 0,
        "The guest room must be listening before sharing it."
    );
    // Explicitly select an empty config, never a discovered user or system
    // config. Do not pass through tokens, proxy settings or the owner's HOME.
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut command = Command::new(executable()?);
    command
        .env_clear()
        .env("HOME", null)
        .env("USERPROFILE", null);
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    let mut tunnel = Tunnel(
        command
            .args([
                "tunnel",
                "--no-autoupdate",
                "--config",
                null,
                "--metrics",
                "127.0.0.1:0",
                "--url",
            ])
            .arg(format!("http://127.0.0.1:{port}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| anyhow!("Could not start cloudflared. Check its installation."))?,
    );

    let stderr = tunnel
        .0
        .stderr
        .take()
        .ok_or_else(|| anyhow!("Could not read the quick tunnel address."))?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("connect-tunnel".into())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            if let Some(origin) = read_origin(&mut reader) {
                let _ = tx.send(origin);
                // Keep the pipe flowing until the child exits; never log its output.
                let _ = io::copy(&mut reader, &mut io::sink());
            }
        })
        .map_err(|_| anyhow!("Could not monitor cloudflared."))?;
    let origin = rx
        .recv_timeout(Duration::from_secs(30))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => {
                anyhow!("Timed out waiting for a quick tunnel. Check the network and try again.")
            }
            mpsc::RecvTimeoutError::Disconnected => {
                anyhow!("Cloudflared did not provide a valid quick tunnel address.")
            }
        })?;
    ensure!(
        tunnel.alive(),
        "Cloudflared stopped before the room could be shared."
    );
    Ok((tunnel, origin))
}

fn read_origin(reader: &mut impl BufRead) -> Option<String> {
    // Bound the whole announcement, including a single unterminated line.
    let mut startup = reader.take(64 * 1024);
    let mut line = Vec::new();
    while startup.read_until(b'\n', &mut line).ok()? != 0 {
        if line.last() != Some(&b'\n') {
            return None;
        }
        if let Ok(text) = std::str::from_utf8(&line)
            && let Some(origin) = text.split_ascii_whitespace().find(|word| is_origin(word))
        {
            return Some(origin.to_owned());
        }
        line.clear();
    }
    None
}

fn is_origin(word: &str) -> bool {
    let Some(name) = word
        .strip_prefix("https://")
        .and_then(|host| host.strip_suffix(".trycloudflare.com"))
    else {
        return false;
    };
    (1..=63).contains(&name.len())
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_only_the_origin_from_the_banner() {
        let banner = b"INF Requesting a new quick Tunnel on trycloudflare.com...\nINF |  https://a-room-47.trycloudflare.com   |\r\n";
        assert_eq!(
            read_origin(&mut &banner[..]).as_deref(),
            Some("https://a-room-47.trycloudflare.com")
        );
    }

    #[test]
    fn rejects_non_origins_and_invalid_or_nested_labels() {
        for word in [
            "http://room.trycloudflare.com",
            "https://room.trycloudflare.com.example.org",
            "https://foo.bar.trycloudflare.com",
            "https://.trycloudflare.com",
            "https://user@room.trycloudflare.com",
            "https://room.trycloudflare.com:443",
            "https://room.trycloudflare.com/",
            "https://room.trycloudflare.com?x",
            "https://room.trycloudflare.com#token",
            "https://-room.trycloudflare.com",
            "https://room-.trycloudflare.com",
            "https://room_1.trycloudflare.com",
        ] {
            assert!(!is_origin(word), "{word}");
        }
        assert!(!is_origin(&format!(
            "https://{}.trycloudflare.com",
            "a".repeat(64)
        )));
    }

    #[test]
    fn never_accepts_a_truncated_announcement() {
        let origin = " https://room.trycloudflare.com";
        let input = format!("{}{}:1234\n", "x".repeat(64 * 1024 - origin.len()), origin);
        assert_eq!(read_origin(&mut input.as_bytes()), None);
        assert_eq!(read_origin(&mut origin.as_bytes()), None);
    }
}
