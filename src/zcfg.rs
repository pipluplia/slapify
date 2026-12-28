use crate::config::{self, UiProfile};
use std::collections::BTreeMap;
use std::io::{Read, Write};

fn assets_of(p: &UiProfile) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    v.push(p.bg_path.clone());
    v.push(p.font_path.clone());
    v.push(p.button_image.clone());
    v.push(p.play_image.clone());
    v.push(p.fs.bg_path.clone());
    v.extend(p.icons.values().cloned());
    v.extend(p.stickers.iter().chain(p.fs.stickers.iter()).map(|s| s.path.clone()));
    v.retain(|s| !s.is_empty() && !s.starts_with('@'));
    v.sort();
    v.dedup();
    v
}

fn remap(p: &mut UiProfile, map: &BTreeMap<String, String>) {
    let f = |s: &mut String| {
        if let Some(n) = map.get(s.as_str()) {
            *s = n.clone();
        }
    };
    f(&mut p.bg_path);
    f(&mut p.font_path);
    f(&mut p.button_image);
    f(&mut p.play_image);
    f(&mut p.fs.bg_path);
    for v in p.icons.values_mut() {
        f(v);
    }
    for s in p.stickers.iter_mut().chain(p.fs.stickers.iter_mut()) {
        f(&mut s.path);
    }
}

pub fn export(profile: &UiProfile, dest: &str) -> Result<(), String> {
    let mut p = profile.clone();
    let mut map = BTreeMap::new();
    let files = assets_of(&p);
    let dest = if dest.ends_with(".zcfg") { dest.to_string() } else { format!("{dest}.zcfg") };
    let file = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::FileOptions::default();
    for (i, f) in files.iter().enumerate() {
        let name = std::path::Path::new(f)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "asset".into());
        let entry = format!("assets/{i}_{name}");
        // (straight from file to file: a background video can be big)
        if let Ok(mut asset) = std::fs::File::open(f) {
            zip.start_file(entry.clone(), opts).map_err(|e| e.to_string())?;
            std::io::copy(&mut asset, &mut zip).map_err(|e| e.to_string())?;
            map.insert(f.clone(), format!("@{entry}"));
        }
    }
    remap(&mut p, &map);
    zip.start_file("profile.json", opts).map_err(|e| e.to_string())?;
    zip.write_all(serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?.as_bytes())
        .map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// The most a profile may unpack to. A small file made for it could otherwise fill the whole disk.
const MAX_PROFILE: u64 = 16 << 20;
const MAX_ASSETS: u64 = 2 << 30;

/// A plain file name for the picture `name` out of a profile somebody else made. It must not be able to lead
/// out of the folder it is put in ("..\\..\\x", "C:x", ...), and has to be a name every system accepts.
fn safe_name(i: usize, name: &str) -> String {
    let clean: Vec<char> = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).collect();
    // the end is what counts: it tells what kind of file this is
    let end: String = clean[clean.len().saturating_sub(80)..].iter().collect();
    format!("{i}_{}", end.trim().trim_end_matches('.'))
}

pub fn import(src: &str) -> Result<UiProfile, String> {
    let file = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut json = String::new();
    zip.by_name("profile.json")
        .map_err(|_| "not a sloppify profile".to_string())?
        .take(MAX_PROFILE)
        .read_to_string(&mut json)
        .map_err(|e| e.to_string())?;
    let mut p: UiProfile = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let out = config::dir().join("profile_assets").join(format!("{stamp}"));
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let mut map = BTreeMap::new();
    let names: Vec<String> = zip.file_names().map(|s| s.to_string()).collect();
    let mut room = MAX_ASSETS;
    for (i, n) in names.into_iter().filter(|n| n.starts_with("assets/")).enumerate() {
        let dest = out.join(safe_name(i, n.trim_start_matches("assets/")));
        let mut file = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
        let asset = zip.by_name(&n).map_err(|e| e.to_string())?;
        match std::io::copy(&mut asset.take(room + 1), &mut file) {
            Ok(size) if size > room => {
                drop(file);
                let _ = std::fs::remove_dir_all(&out);
                return Err("the pictures in this profile are too big".into());
            }
            Ok(size) => {
                room -= size;
                map.insert(format!("@{n}"), dest.to_string_lossy().to_string());
            }
            // a damaged picture is left out
            Err(_) => {
                drop(file);
                let _ = std::fs::remove_file(&dest);
            }
        }
    }
    // Opening "\\\\somewhere\\x.png" makes Windows sign in to that computer: a profile must not cause that.
    for f in assets_of(&p).into_iter().filter(|f| f.replace('\\', "/").starts_with("//")) {
        map.insert(f, String::new());
    }
    remap(&mut p, &map);
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_cannot_write_outside_its_folder() {
        for bad in ["..\\..\\evil.png", "../../evil.png", "C:\\evil.png", "C:evil.png", "a:stream", "..", "/etc/evil", ""] {
            let n = safe_name(3, bad);
            assert!(n.starts_with("3_") && !n.contains(['/', '\\', ':']), "{bad} became {n}");
        }
        assert_eq!(safe_name(0, "0_my wallpaper-é.gif"), "0_0_my wallpaper-é.gif");
        assert!(safe_name(0, &format!("{}.webm", "x".repeat(300))).ends_with(".webm"));

        let dir = std::env::temp_dir().join(format!("sloppify-zcfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = "assets/..\\..\\..\\sloppify-evil.png";
        let p = UiProfile { bg_path: format!("@{entry}"), font_path: "\\\\somewhere\\share\\f.ttf".into(), play_image: "//somewhere/x.png".into(), ..Default::default() };
        let z = dir.join("evil.zcfg");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&z).unwrap());
        let opts = zip::write::FileOptions::default();
        zip.start_file(entry, opts).unwrap();
        zip.write_all(b"evil").unwrap();
        zip.start_file("profile.json", opts).unwrap();
        zip.write_all(serde_json::to_string(&p).unwrap().as_bytes()).unwrap();
        zip.finish().unwrap();
        let back = import(z.to_str().unwrap()).unwrap();
        let home = config::dir().join("profile_assets").canonicalize().unwrap();
        assert!(std::path::Path::new(&back.bg_path).canonicalize().unwrap().starts_with(home), "{}", back.bg_path);
        assert_eq!(std::fs::read(&back.bg_path).unwrap(), b"evil");
        assert_eq!((back.font_path.as_str(), back.play_image.as_str()), ("", ""), "nothing is loaded from other computers");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_with_asset() {
        let dir = std::env::temp_dir().join("sloppify_test_zcfg");
        let _ = std::fs::create_dir_all(&dir);
        let asset = dir.join("bg.png");
        std::fs::write(&asset, b"fakepng").unwrap();
        let mut p = UiProfile::default();
        p.name = "t".into();
        p.bg_path = asset.to_string_lossy().to_string();
        let btn = dir.join("btn.png");
        std::fs::write(&btn, b"button").unwrap();
        p.button_image = btn.to_string_lossy().to_string();
        let z = dir.join("t.zcfg");
        export(&p, z.to_str().unwrap()).unwrap();
        let back = import(z.to_str().unwrap()).unwrap();
        assert_eq!(back.name, "t");
        assert_ne!(back.bg_path, p.bg_path);
        assert_eq!(std::fs::read(&back.bg_path).unwrap(), b"fakepng");
        // every picture the profile uses travels inside the file
        assert_ne!(back.button_image, p.button_image);
        assert_eq!(std::fs::read(&back.button_image).unwrap(), b"button");
    }
}
