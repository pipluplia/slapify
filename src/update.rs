//! Updates from GitHub releases: from the original repository, or from one of its forks.
//! The release files are the ones .github/workflows/release.yml makes. Nothing is replaced before the whole file
//! has arrived and its checksum fits.
use crate::app::{run, App};
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// where sloppify comes from
pub const ORIGINAL: &str = "zanyvinyl/sloppify";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// no release comes close to this
const MAX_SIZE: u64 = 500 << 20;

/// the addresses to ask (the tests use a server of their own)
struct Site {
    api: String,
    files: String,
}

fn github() -> Site {
    Site { api: "https://api.github.com".into(), files: "https://github.com".into() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fork {
    /// owner/name
    pub repo: String,
    pub stars: u64,
    /// the day of the last change
    pub changed: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    name: String,
    url: String,
    pub size: u64,
    sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub repo: String,
    pub version: String,
    pub notes: String,
    pub page: String,
    /// the file for this computer, when the release has one
    pub asset: Option<Asset>,
}

/// What the updates section of the settings shows.
#[derive(Default)]
pub struct State {
    pub forks: Option<Result<Vec<Fork>, String>>,
    pub forks_loading: bool,
    pub checking: bool,
    pub found: Option<Result<Release, String>>,
    /// how many bytes of the running download have arrived
    pub download: Option<Arc<AtomicU64>>,
    /// the version that starts next time
    pub installed: Option<String>,
    /// typing the name of a repository that is not in the list
    pub typing: Option<String>,
}

/// The program that is running. Asked once at the start: after an update Linux no longer knows it by its old name.
pub fn exe() -> Option<PathBuf> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).clone()
}

/// whether this copy sits in the folder cargo builds into
pub fn built_here(exe: &Path) -> bool {
    let mut up = exe.ancestors().skip(1).filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
    matches!(up.next().as_deref(), Some("release" | "debug")) && up.take(2).any(|n| n == "target")
}

/// `owner/name` out of what somebody typed or pasted, also from a whole address
pub fn clean_repo(s: &str) -> Option<String> {
    let s = s.trim();
    let s = s.split_once("github.com/").map(|(_, r)| r).unwrap_or(s);
    let mut parts = s.split(['/', '?', '#']);
    let (owner, name) = (parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    let fine = |p: &str| !p.is_empty() && p.len() <= 100 && !p.starts_with('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (fine(owner) && fine(name)).then(|| format!("{owner}/{name}"))
}

/// "v1.2.3" as numbers (what follows a "-" is not part of them)
fn numbers(v: &str) -> Vec<u64> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let v = v.split(['-', '+']).next().unwrap_or("");
    let mut n: Vec<u64> = v.split('.').map_while(|p| p.parse().ok()).collect();
    while n.last() == Some(&0) {
        n.pop();
    }
    n
}

pub fn newer(version: &str, than: &str) -> bool {
    numbers(version) > numbers(than)
}

/// what the release for this kind of computer is called
fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("sloppify.exe"),
        ("linux", "x86_64") => Some("sloppify-linux-x86_64.tar.gz"),
        ("linux", "aarch64") => Some("sloppify-linux-aarch64.tar.gz"),
        _ => None,
    }
}

fn ask(site: &Site, path: &str) -> Result<Value, String> {
    let r = ureq::get(&format!("{}{path}", site.api))
        .set("User-Agent", "sloppify")
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .call();
    match r {
        Ok(r) => r.into_json().map_err(|e| format!("github sent something unreadable ({e})")),
        Err(ureq::Error::Status(404, _)) => Err("404".into()),
        Err(ureq::Error::Status(403 | 429, _)) => Err("github wants a break after many questions: try again in an hour".into()),
        Err(ureq::Error::Status(c, _)) => Err(format!("github answered with error {c}")),
        Err(e) => Err(format!("no connection to github ({e})")),
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn forks(site: &Site) -> Result<Vec<Fork>, String> {
    let v = ask(site, &format!("/repos/{ORIGINAL}/forks?sort=stargazers&per_page=100"))?;
    let list = v.as_array().ok_or("github sent something unreadable")?;
    Ok(list
        .iter()
        .filter_map(|f| {
            Some(Fork {
                repo: clean_repo(f["full_name"].as_str()?)?,
                stars: f["stargazers_count"].as_u64().unwrap_or(0),
                changed: text(&f["pushed_at"]).chars().take(10).collect(),
            })
        })
        .collect())
}

fn latest(site: &Site, repo: &str, asset: Option<&str>) -> Result<Release, String> {
    let v = ask(site, &format!("/repos/{repo}/releases/latest")).map_err(|e| {
        if e == "404" { format!("{repo} has no finished version to download (or does not exist)") } else { e }
    })?;
    let ours = format!("{}/{repo}/releases/download/", site.files);
    let asset = v["assets"].as_array().into_iter().flatten().find(|a| asset.is_some_and(|n| a["name"] == n)).and_then(|a| {
        Some(Asset {
            name: text(&a["name"]),
            // (names are not case sensitive on github)
            url: Some(text(&a["browser_download_url"])).filter(|u| u.to_lowercase().starts_with(&ours.to_lowercase()))?,
            size: a["size"].as_u64()?,
            sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|d| d.to_lowercase()),
        })
    });
    let version = text(&v["tag_name"]);
    if version.is_empty() {
        return Err("github sent something unreadable".into());
    }
    Ok(Release { repo: repo.to_string(), version, notes: text(&v["body"]).trim().to_string(), page: format!("{}/{repo}/releases", site.files), asset })
}

/// Loads the file next to the program, checks it and returns its path.
fn download(asset: &Asset, dir: &Path, so_far: &AtomicU64) -> Result<PathBuf, String> {
    if asset.size == 0 || asset.size > MAX_SIZE {
        return Err("the file has a strange size".into());
    }
    let to = dir.join("sloppify-update.tmp");
    let mut file = std::fs::File::create(&to).map_err(|e| format!("cannot write to {}: {e}. update it the way you installed it", dir.display()))?;
    let done = (|| {
        let r = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(30))
            .build()
            .get(&asset.url)
            .set("User-Agent", "sloppify")
            .call()
            .map_err(|e| format!("the download failed ({e})"))?;
        // one byte more than there should be, to notice a file that is too long
        let mut from = r.into_reader().take(asset.size + 1);
        let mut sum = ring::digest::Context::new(&ring::digest::SHA256);
        let mut buf = vec![0u8; 64 * 1024];
        let mut size = 0;
        loop {
            let n = from.read(&mut buf).map_err(|e| format!("the download broke off ({e})"))?;
            if n == 0 {
                break;
            }
            sum.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| format!("cannot save the download: {e}"))?;
            size += n as u64;
            so_far.store(size, Relaxed);
        }
        if size != asset.size {
            return Err("the download is not complete".to_string());
        }
        let sum: String = sum.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        match &asset.sha256 {
            Some(want) if *want != sum => Err("the downloaded file is damaged (its checksum is wrong)".into()),
            _ => file.sync_all().map_err(|e| format!("cannot save the download: {e}")),
        }
    })();
    drop(file);
    match done {
        Ok(()) => Ok(to),
        Err(e) => {
            let _ = std::fs::remove_file(&to);
            Err(e)
        }
    }
}

/// Takes the program out of the downloaded archive (Linux). Returns where it is and the folder to clean up.
fn unpack(archive: &Path, dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let out = dir.join("sloppify-update");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let r = std::process::Command::new("tar").arg("-xzf").arg(archive).arg("-C").arg(&out).output();
    let program = out.join("sloppify");
    match r {
        Ok(o) if o.status.success() && program.is_file() => Ok((program, out)),
        Ok(_) | Err(_) => {
            let _ = std::fs::remove_dir_all(&out);
            Err("could not unpack the download".into())
        }
    }
}

fn old_name(exe: &Path) -> PathBuf {
    let mut n = exe.file_name().unwrap_or_default().to_os_string();
    n.push(".old");
    exe.with_file_name(n)
}

/// Puts `new` in the place of the running program.
fn swap(new: &Path, exe: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    if cfg!(not(windows)) {
        return std::fs::rename(new, exe).map_err(|e| format!("cannot replace {}: {e}", exe.display()));
    }
    // Windows does not let go of a running program, but it can be renamed
    let old = old_name(exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| format!("cannot replace {}: {e}", exe.display()))?;
    std::fs::rename(new, exe).map_err(|e| {
        let _ = std::fs::rename(&old, exe);
        format!("cannot replace {}: {e}", exe.display())
    })
}

fn install(asset: &Asset, exe: &Path, so_far: &AtomicU64) -> Result<(), String> {
    let dir = exe.parent().ok_or("could not find the folder of the program")?;
    let file = download(asset, dir, so_far)?;
    let done = if asset.name.ends_with(".tar.gz") {
        unpack(&file, dir).and_then(|(program, folder)| {
            let r = is_program(&program).and_then(|()| swap(&program, exe));
            let _ = std::fs::remove_dir_all(folder);
            r
        })
    } else {
        is_program(&file).and_then(|()| swap(&file, exe))
    };
    let _ = std::fs::remove_file(&file);
    done
}

/// the first bytes every Windows / Linux program has
fn is_program(file: &Path) -> Result<(), String> {
    let mut start = [0u8; 4];
    let read = std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut start));
    let fine = if cfg!(windows) { start.starts_with(b"MZ") } else { start == *b"\x7fELF" };
    if read.is_ok() && fine { Ok(()) } else { Err("the download is not a program for this computer".into()) }
}

/// Removes what the last update left behind. Called at the start.
pub fn clean_up() {
    if let Some(exe) = exe() {
        let old = old_name(&exe);
        if old.is_file() {
            // the copy that made the update may still be closing
            std::thread::spawn(move || {
                for _ in 0..10 {
                    if std::fs::remove_file(&old).is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
        }
    }
}

impl App {
    /// the repository updates come from
    pub fn update_repo(&self) -> String {
        clean_repo(&self.settings.update_repo).unwrap_or_else(|| ORIGINAL.to_string())
    }

    pub fn set_update_repo(&mut self, repo: String) {
        if repo != self.settings.update_repo {
            self.settings.update_repo = repo;
            self.settings_dirty = true;
            self.update.found = None;
        }
    }

    pub fn load_forks(&mut self) {
        if self.update.forks_loading {
            return;
        }
        self.update.forks_loading = true;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = forks(&github());
            run(&tx, &ctx, move |a| {
                a.update.forks_loading = false;
                a.update.forks = Some(r);
            });
        });
    }

    /// `quietly`: at the start only good news is worth a message
    pub fn check_update(&mut self, quietly: bool) {
        if self.update.checking || self.update.download.is_some() {
            return;
        }
        self.update.checking = true;
        let repo = self.update_repo();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = latest(&github(), &repo, asset_name());
            run(&tx, &ctx, move |a| {
                a.update.checking = false;
                if a.update_repo() != repo {
                    return a.check_update(quietly); // another one was picked in the meantime
                }
                if let (true, Ok(r)) = (quietly, &r) {
                    if newer(&r.version, VERSION) {
                        a.say(format!("sloppify {} is out: see settings > updates", r.version));
                    }
                }
                if !quietly || r.is_ok() {
                    a.update.found = Some(r);
                }
            });
        });
    }

    pub fn install_update(&mut self) {
        let Some(Ok(release)) = self.update.found.clone() else { return };
        let (Some(asset), Some(exe), None) = (release.asset.clone(), exe(), &self.update.download) else { return };
        let so_far = Arc::new(AtomicU64::new(0));
        self.update.download = Some(so_far.clone());
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = install(&asset, &exe, &so_far);
            run(&tx, &ctx, move |a| {
                a.update.download = None;
                match r {
                    Ok(()) => {
                        a.say(format!("{} is installed: restart to use it", release.version));
                        a.update.installed = Some(release.version);
                    }
                    Err(e) => a.say(format!("update failed: {e}")),
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn versions_and_names() {
        assert!(newer("v1.0.2", "1.0.1") && newer("1.10.0", "1.9.9") && newer("v2", "1.9"));
        assert!(!newer("v1.0.1", "1.0.1") && !newer("v1.0", "1.0.0") && !newer("v0.9.9", "1.0.0") && !newer("nightly", "1.0.0"));
        for (typed, want) in [
            (" zanyvinyl/sloppify ", Some("zanyvinyl/sloppify")),
            ("https://github.com/a-b/c.d_e/releases?x=1", Some("a-b/c.d_e")),
            ("https://github.com/a/b.git", Some("a/b")),
            ("a", None),
            ("a/..", None),
            ("a/b c", None),
            ("../b", None),
            ("", None),
        ] {
            assert_eq!(clean_repo(typed).as_deref(), want, "{typed}");
        }
        assert!(built_here(Path::new("/x/sloppify/target/release/sloppify")));
        assert!(built_here(Path::new("/x/target/x86_64-pc-windows-msvc/debug/sloppify")));
        assert!(!built_here(Path::new("/home/me/.local/bin/sloppify")));
    }

    /// answers every request with what `pages` has for its address
    fn serve(pages: Vec<(String, Vec<u8>)>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let ask = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = ask.split(' ').nth(1).unwrap_or("").to_string();
                let (code, body) = pages.iter().find(|(p, _)| *p == path).map(|(_, b)| ("200 OK", b.clone())).unwrap_or(("404 Not Found", vec![]));
                let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        port
    }

    #[test]
    fn finds_and_installs_a_release() {
        let magic: &[u8] = if cfg!(windows) { b"MZ\x90\x00" } else { b"\x7fELF" };
        let program: Vec<u8> = magic.iter().copied().chain((0..200_000u32).map(|i| i as u8)).collect();
        let sum: String = ring::digest::digest(&ring::digest::SHA256, &program).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let release = |repo: &str, sum: &str, url: String| {
            serde_json::json!({ "tag_name": "v9.1.0", "body": " new things \n", "assets": [
                { "name": "other.apk", "size": 1, "browser_download_url": "x" },
                { "name": "sloppify.exe", "size": program.len(), "digest": format!("sha256:{sum}"), "browser_download_url": url },
            ], "repo": repo }).to_string().into_bytes()
        };
        let forks_page = r#"[{"full_name":"a/one","stargazers_count":3,"pushed_at":"2026-12-27T22:54:59Z"},{"full_name":"bad name/x"},{"full_name":"b/two"}]"#;
        let port = serve(vec![
            ("/a/good/releases/download/v9.1.0/sloppify.exe".into(), program.clone()),
            (format!("/repos/{ORIGINAL}/forks?sort=stargazers&per_page=100"), forks_page.into()),
        ]);
        let host = format!("http://127.0.0.1:{port}");
        let api = serve(vec![
            ("/repos/a/good/releases/latest".into(), release("good", &sum, format!("{host}/a/good/releases/download/v9.1.0/sloppify.exe"))),
            ("/repos/a/changed/releases/latest".into(), release("changed", &"0".repeat(64), format!("{host}/a/good/releases/download/v9.1.0/sloppify.exe"))),
        ]);
        let list = forks(&Site { api: host.clone(), files: String::new() }).unwrap();
        assert_eq!(list.iter().map(|f| f.repo.as_str()).collect::<Vec<_>>(), ["a/one", "b/two"]);
        assert_eq!((list[0].stars, list[0].changed.as_str()), (3, "2026-12-27"));

        let site = Site { api: format!("http://127.0.0.1:{api}"), files: host };
        let found = latest(&site, "a/good", Some("sloppify.exe")).unwrap();
        assert_eq!((found.version.as_str(), found.notes.as_str()), ("v9.1.0", "new things"));
        assert!(latest(&site, "a/good", None).unwrap().asset.is_none());
        assert!(latest(&site, "a/changed", Some("sloppify.exe")).unwrap().asset.is_none(), "a file from another repository is not taken");
        assert!(latest(&site, "a/none", None).unwrap_err().contains("no finished version"));

        let dir = std::env::temp_dir().join(format!("sloppify-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("sloppify.exe");
        std::fs::write(&exe, b"the old one").unwrap();
        let asset = found.asset.unwrap();
        let progress = AtomicU64::new(0);
        // damaged, cut off, and not there at all: the program stays as it is
        for bad in [
            Asset { sha256: Some("0".repeat(64)), ..asset.clone() },
            Asset { size: asset.size + 5, ..asset.clone() },
            Asset { size: asset.size - 5, sha256: None, ..asset.clone() },
            Asset { url: asset.url.replace("v9", "v8"), ..asset.clone() },
        ] {
            assert!(install(&bad, &exe, &progress).is_err());
            assert_eq!(std::fs::read(&exe).unwrap(), b"the old one");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing is left lying around");
        }
        install(&asset, &exe, &progress).unwrap();
        assert!(std::fs::read(&exe).unwrap() == program);
        assert_eq!(progress.load(Relaxed), program.len() as u64);
        // a second update right after it
        install(&asset, &exe, &progress).unwrap();
        assert!(!dir.join("sloppify-update.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
