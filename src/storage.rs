//! `config.json` (settings, recent files) and reading / writing scripts.
//!
//! Image paths in a script are stored relative to the script's folder when
//! they live inside it, so a folder or an exported `.zip` moved to another
//! computer keeps working. Opening a `.zip` unpacks it under `imports/`.

use crate::actions::{Kind, get_spec};
use crate::model::{Project, value_text, walk_mut};
use crate::paths;
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_RECENT: usize = 10;
/// refuse bundles that unpack to more than this (zip-bomb guard)
const MAX_UNPACKED: u64 = 512 * 1024 * 1024;

pub fn default_settings() -> Value {
    json!({
        "language": "auto",
        "theme": "auto",
        "accent": "#fffa00",
        "failsafe": true,
        "default_threshold": 0.85,
        "poll_interval": 250,
        "grayscale": true,
        "multi_scale": false,
        "autosave": true,
        "autosave_interval": 60,
        "always_on_top": false,
        "confirm_delete": true,
        "start_countdown": 3,
        "page_on_run": "console",
        "picker_zoom": 8,
        "log_limit": 500,
        "restore_last_session": true,
        "tutorial_seen": false,
        "loadout_style": "wheel",
        "input_mode": "game",
        "run_as_admin": false,
        "stop_on_error": false,
        "hotkeys": {"start": "f6", "pause": "f7", "stop": "f8", "pick_point": "f9", "capture_region": "f10"}
    })
}

fn deep_merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (key, value) in o {
                match b.get_mut(key) {
                    Some(slot) if slot.is_object() && value.is_object() => deep_merge(slot, value),
                    _ => {
                        b.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (b, o) => *b = o.clone(),
    }
}

pub struct Config {
    pub data: Value,
}

impl Config {
    pub fn load() -> Config {
        let mut data = json!({"version": env!("CARGO_PKG_VERSION"), "settings": default_settings(), "recent_files": [], "window": {}});
        if let Some(stored) = fs::read_to_string(paths::config()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            if stored.is_object() {
                deep_merge(&mut data, &stored);
            }
        }
        data["version"] = json!(env!("CARGO_PKG_VERSION"));
        Config { data }
    }

    pub fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(&self.data) {
            let _ = fs::write(paths::config(), text);
        }
    }

    pub fn get(&self, key: &str) -> Value {
        self.data["settings"].get(key).cloned().unwrap_or_else(|| default_settings()[key].clone())
    }

    pub fn bool(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }

    pub fn int(&self, key: &str) -> i64 {
        crate::model::as_f64(&self.get(key)).unwrap_or(0.0) as i64
    }

    pub fn float(&self, key: &str) -> f64 {
        crate::model::as_f64(&self.get(key)).unwrap_or(0.0)
    }

    pub fn text(&self, key: &str) -> String {
        value_text(&self.get(key))
    }

    pub fn set(&mut self, key: &str, value: Value) {
        if !self.data["settings"].is_object() {
            self.data["settings"] = json!({});
        }
        self.data["settings"][key] = value;
    }

    pub fn hotkey(&self, name: &str) -> String {
        self.data["settings"]["hotkeys"]
            .get(name)
            .map(value_text)
            .unwrap_or_else(|| value_text(&default_settings()["hotkeys"][name]))
    }

    pub fn set_hotkey(&mut self, name: &str, combo: &str) {
        if !self.data["settings"]["hotkeys"].is_object() {
            self.data["settings"]["hotkeys"] = json!({});
        }
        self.data["settings"]["hotkeys"][name] = json!(combo);
    }

    pub fn recent_files(&mut self) -> Vec<String> {
        let recent: Vec<String> = self.data["recent_files"]
            .as_array()
            .map(|l| l.iter().map(value_text).filter(|p| !p.is_empty() && Path::new(p).exists()).take(MAX_RECENT).collect())
            .unwrap_or_default();
        self.data["recent_files"] = json!(recent);
        recent
    }

    pub fn push_recent(&mut self, path: &str) {
        if path.is_empty() {
            return;
        }
        let path = fs::canonicalize(path).map(|p| plain(&p)).unwrap_or_else(|_| path.to_string());
        let mut recent: Vec<String> =
            self.data["recent_files"].as_array().map(|l| l.iter().map(value_text).filter(|p| *p != path).collect()).unwrap_or_default();
        recent.insert(0, path);
        recent.truncate(MAX_RECENT);
        self.data["recent_files"] = json!(recent);
    }

    pub fn clear_recent(&mut self) {
        self.data["recent_files"] = json!([]);
    }

    pub fn last_project_path(&self) -> Option<String> {
        self.data.get("last_project_path").map(value_text).filter(|p| !p.is_empty())
    }
}

/// A path without the `\\?\` prefix `canonicalize` adds on Windows.
pub fn plain(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    text.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(text)
}

// ---------------------------------------------------------------------------
// image paths inside a script
// ---------------------------------------------------------------------------

fn is_file_path(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('@')
}

/// Call `edit` on every image path of the project (blocks and objects).
fn for_each_image_path(project: &mut Project, edit: &mut dyn FnMut(&mut String)) {
    for group in &mut project.groups {
        for list in [&mut group.init_actions, &mut group.actions] {
            walk_mut(list, &mut |action| {
                let Some(spec) = get_spec(&action.key) else { return };
                for (index, param) in spec.params.iter().enumerate() {
                    if param.kind == Kind::File && index < action.params.len() {
                        let mut text = value_text(&action.params[index]);
                        edit(&mut text);
                        action.params[index] = json!(text);
                    }
                }
            });
        }
    }
    for (_, item) in &mut project.images {
        edit(&mut item.path);
    }
}

fn absolutize(project: &mut Project, base: &Path) {
    for_each_image_path(project, &mut |value| {
        if is_file_path(value) && Path::new(value).is_relative() {
            let joined = base.join(value.replace('/', "\\"));
            *value = fs::canonicalize(&joined).map(|p| plain(&p)).unwrap_or_else(|_| plain(&joined));
        }
    });
}

/// The project as JSON, with images inside `base` stored relative.
fn portable_json(project: &Project, base: &Path) -> Value {
    let mut copy = project.clone();
    let base = fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    for_each_image_path(&mut copy, &mut |value| {
        if !is_file_path(value) || Path::new(value).is_relative() {
            return;
        }
        let full = fs::canonicalize(&*value).unwrap_or_else(|_| PathBuf::from(&*value));
        if let Ok(relative) = full.strip_prefix(&base) {
            *value = relative.to_string_lossy().replace('\\', "/");
        }
    });
    copy.to_json()
}

// ---------------------------------------------------------------------------
// projects
// ---------------------------------------------------------------------------

pub fn load_project(path: &str) -> Result<Project, String> {
    let path = if path.to_lowercase().ends_with(".zip") { extract_zip(path, &paths::imports())? } else { path.to_string() };
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    if !data.is_object() {
        return Err(crate::i18n::tr("Not an AutoClicker script."));
    }
    let mut project = Project::from_json(&data, Some(path.clone()));
    if project.groups.is_empty() {
        return Err(crate::i18n::tr("The script contains no groups."));
    }
    let base = fs::canonicalize(&path).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    absolutize(&mut project, &base);
    Ok(project)
}

/// Write a script (the old copy kept as `.bak`); returns where it went.
pub fn save_project(project: &Project, path: &str, backup: bool) -> Result<String, String> {
    let target = PathBuf::from(path);
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if backup && target.exists() {
        let mut bak = target.clone().into_os_string();
        bak.push(".bak");
        let _ = fs::copy(&target, bak);
    }
    let base = target.parent().map(Path::to_path_buf).unwrap_or_default();
    let base = if base.as_os_str().is_empty() { PathBuf::from(".") } else { base };
    let text = serde_json::to_string_pretty(&portable_json(project, &base)).map_err(|e| e.to_string())?;
    // write then rename, so a crash never leaves half a script behind
    let mut temp = target.clone().into_os_string();
    temp.push(".tmp");
    fs::write(&temp, text).map_err(|e| e.to_string())?;
    fs::rename(&temp, &target).map_err(|e| e.to_string())?;
    Ok(path.to_string())
}

/// The working copy from the last session, pointed back at its real file.
pub fn load_session(config: &Config) -> Option<Project> {
    let session = paths::session();
    if !session.exists() {
        return None;
    }
    let mut project = load_project(&session.to_string_lossy()).ok()?;
    project.path = config.last_project_path().filter(|p| Path::new(p).exists());
    Some(project)
}

pub fn save_session(project: &Project, config: &mut Config) {
    if save_project(project, &paths::session().to_string_lossy(), false).is_ok() {
        config.data["last_project_path"] = json!(project.path.clone().unwrap_or_default());
    }
}

// ---------------------------------------------------------------------------
// zip bundles
// ---------------------------------------------------------------------------

/// Write the script and every image it uses into a zip; returns the image
/// paths that were referenced but do not exist (left out).
pub fn export_zip(project: &Project, zip_path: &str, script_name: &str) -> Result<Vec<String>, String> {
    let mut copy = project.clone();
    let file = fs::File::create(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut added: Vec<(String, String)> = vec![]; // source (normalised) -> name inside
    let mut missing: Vec<String> = vec![];
    let mut failure: Option<String> = None;
    for_each_image_path(&mut copy, &mut |value| {
        if !is_file_path(value) {
            return;
        }
        let source = value.replace('/', "\\").to_lowercase();
        if let Some((_, inside)) = added.iter().find(|(s, _)| *s == source) {
            *value = inside.clone();
            return;
        }
        let Ok(bytes) = fs::read(&*value) else {
            if !missing.contains(value) {
                missing.push(value.clone());
            }
            return;
        };
        let file = Path::new(&*value);
        let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "image".into());
        let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let mut name = format!("{stem}{ext}");
        let mut counter = 2;
        while added.iter().any(|(_, inside)| inside.to_lowercase() == format!("images/{}", name.to_lowercase())) {
            name = format!("{stem}-{counter}{ext}");
            counter += 1;
        }
        let inside = format!("images/{name}");
        if let Err(e) = archive.start_file(&inside, options).and_then(|_| archive.write_all(&bytes).map_err(Into::into)) {
            failure = Some(e.to_string());
        }
        added.push((source, inside.clone()));
        *value = inside;
    });
    if let Some(message) = failure {
        return Err(message);
    }
    let stem = Path::new(script_name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "script".into());
    let text = serde_json::to_string_pretty(&copy.to_json()).map_err(|e| e.to_string())?;
    archive.start_file(format!("{stem}.atc"), options).map_err(|e| e.to_string())?;
    archive.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    archive.finish().map_err(|e| e.to_string())?;
    Ok(missing)
}

/// A zip member name as a safe relative path, or `None` to skip it.
fn safe_member(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(name.replace('\\', "/"));
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(p) => clean.push(p),
            Component::CurDir => {}
            _ => return None, // absolute, drive letter or ".."
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

/// Unpack a script bundle into a new folder; returns its script's path.
pub fn extract_zip(zip_path: &str, imports: &Path) -> Result<String, String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut members: Vec<(usize, PathBuf)> = vec![];
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        if let Some(name) = entry.name().ok().and_then(|n| safe_member(&n)) {
            total += entry.size();
            members.push((i, name));
        }
    }
    if total > MAX_UNPACKED {
        return Err(crate::i18n::tr("The bundle is too large to open."));
    }
    let mut scripts: Vec<&PathBuf> = members
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.extension().is_some_and(|e| e.eq_ignore_ascii_case("atc") || e.eq_ignore_ascii_case("json")))
        .collect();
    scripts.sort_by_key(|n| {
        let atc = n.extension().is_some_and(|e| e.eq_ignore_ascii_case("atc"));
        (n.components().count(), !atc, n.to_string_lossy().to_string())
    });
    let script = scripts.first().map(|s| (*s).clone()).ok_or_else(|| crate::i18n::tr("There is no .atc script inside this zip."))?;
    let stem = Path::new(zip_path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "bundle".into());
    let mut target = imports.join(&stem);
    let mut counter = 2;
    while target.exists() {
        target = imports.join(format!("{stem}-{counter}")); // never overwrite an earlier import
        counter += 1;
    }
    for (index, name) in &members {
        let destination = target.join(name);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut entry = archive.by_index(*index).map_err(|e| e.to_string())?;
        let mut bytes = vec![];
        entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        fs::write(&destination, bytes).map_err(|e| e.to_string())?;
    }
    Ok(plain(&target.join(script)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, ImageObject};

    #[test]
    fn save_load_zip_round_trip() {
        let dir = std::env::temp_dir().join(format!("autoclicker-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("img")).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("img").join("coin.png")).unwrap();
        let coin = plain(&fs::canonicalize(dir.join("img").join("coin.png")).unwrap());

        let mut project = Project::default();
        project.groups[0].actions.push(Action::new("wait_image", vec![json!(coin.clone())]));
        project.images.push(("gem".into(), ImageObject { path: coin.clone(), region: json!([]), auto: false }));
        let script = dir.join("s.atc").to_string_lossy().to_string();
        save_project(&project, &script, true).unwrap();
        let raw: Value = serde_json::from_str(&fs::read_to_string(&script).unwrap()).unwrap();
        assert_eq!(raw["groups"][0]["actions"][0]["params"][0], json!("img/coin.png"));
        let loaded = load_project(&script).unwrap();
        assert_eq!(loaded.groups[0].actions[0].params[0], json!(coin));

        let zip_path = dir.join("bundle.zip").to_string_lossy().to_string();
        assert!(export_zip(&loaded, &zip_path, "s.atc").unwrap().is_empty());
        let opened = extract_zip(&zip_path, &dir.join("imports")).unwrap();
        let unpacked = load_project(&opened).unwrap();
        let path = value_text(&unpacked.groups[0].actions[0].params[0]);
        assert!(Path::new(&path).exists(), "{path}");
        assert_eq!(unpacked.images[0].1.path, path);
        assert!(safe_member("../evil").is_none() && safe_member("C:/x").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    /// The scripts the Python version left behind must load and survive a
    /// save unchanged.
    #[test]
    fn real_scripts_load() {
        let mut files: Vec<String> = fs::read_dir(paths::assets())
            .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "atc")).map(|p| plain(&p)).collect())
            .unwrap_or_default();
        files.push(r"D:\Alanwu\Downloads\egg.atc".into());
        let mut checked = 0;
        for file in files.iter().filter(|f| Path::new(f).exists()) {
            let project = load_project(file).unwrap_or_else(|e| panic!("{file}: {e}"));
            for action in project.all_actions() {
                assert!(get_spec(&action.key).is_some(), "{file}: unknown block {}", action.key);
            }
            let again = Project::from_json(&project.to_json(), project.path.clone());
            assert_eq!(again, project, "{file}");
            println!("{file}: {} groups, {} blocks, {} images", project.groups.len(), project.action_count(), project.images.len());
            checked += 1;
        }
        println!("checked {checked} script(s)");
    }
}
