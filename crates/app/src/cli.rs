//! Command line interface. `ferrocast <subcommand>` answers without starting the launcher; no
//! subcommand (or only `--hidden`) starts it. Everything here reads and writes the same data
//! directory the launcher uses, so the two agree on what is hidden, ranked and shown.

use crate::{app_hide, items::Builtin, services};
use ferrocast_core::{
    models::{Quicklink, Settings},
    ranking::{self, Frecency, Rankable},
    storage::Store,
    tiling,
};
use ferrocast_macos::{
    apps::{self, AppInfo},
    files, system, windows,
};
use std::path::{Path, PathBuf};

const USAGE: &str = "\
Ferrocast — keyboard launcher for macOS

usage: ferrocast [command]

  (none)              start the launcher (--hidden keeps the window closed)
  search <query>      what the launcher would show for <query>
  apps                every indexed application (hidden ones marked)
  hidden              applications currently kept out of results
  hide <app>          keep an app out of results, by path or bundle id
  unhide <app>        put an app back into results
  login <on|off>      launch Ferrocast at login
  data-dir            the directory settings and history live in
  version             print the version
  help                this text
";

/// `Some(code)` when the process was a command line call; `None` starts the launcher.
pub fn run(args: &[String]) -> Option<i32> {
    if args.is_empty() || args.iter().all(|a| a == "--hidden") {
        return None;
    }
    let store = Store::default_location();
    let code = match args[0].as_str() {
        "search" if args.len() > 1 => search(&store, &args[1..].join(" ")),
        "apps" => list_apps(&store, args.iter().any(|a| a == "--all")),
        "hidden" => list_hidden(&store),
        "hide" if args.len() > 1 => hide(&store, &args[1..].join(" "), true),
        "unhide" if args.len() > 1 => hide(&store, &args[1..].join(" "), false),
        "login" if args.len() > 1 => login(&store, &args[1]),
        "data-dir" => {
            println!("{}", store.root.display());
            0
        }
        "version" | "--version" | "-V" => {
            println!("ferrocast {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            0
        }
        other => {
            eprintln!("ferrocast: unknown or incomplete command \"{other}\"\n\n{USAGE}");
            2
        }
    };
    Some(code)
}

/// One row of `search` output: what the item shows plus what `ranking::score` reads.
struct Row {
    id: String,
    title: String,
    /// The subtitle the launcher scores, not necessarily what is displayed.
    subtitle: String,
    keywords: Vec<String>,
    accessory: &'static str,
    /// Path or link printed after the title.
    detail: String,
}

fn row(id: String, title: String, subtitle: String, accessory: &'static str, keywords: Vec<String>, detail: String) -> Row {
    Row { id, title, subtitle, keywords, accessory, detail }
}

/// The same first-class items `App::rebuild` makes, minus extension commands (they need the
/// extension runtime) and inline script results.
fn command_rows(settings: &Settings, store: &Store, apps: &[AppInfo]) -> Vec<Row> {
    let mut v = vec![];
    for a in apps {
        let id = format!("app:{}", a.bundle_id.clone().unwrap_or_else(|| a.path.to_string_lossy().to_string()));
        let path = a.path.to_string_lossy().to_string();
        if app_hide::is_hidden_item(settings, &id, Some(&path)) {
            continue;
        }
        v.push(row(id, a.name.clone(), String::new(), "Application", a.keywords.clone(), path));
    }
    for b in Builtin::ALL {
        let id = b.id();
        if settings.is_disabled(&id) {
            continue;
        }
        v.push(row(id, b.title().to_string(), b.extension().to_string(), "Command", b.keywords(), String::new()));
    }
    for c in windows::WindowCommand::ALL {
        let id = c.id();
        if settings.is_disabled(&id) {
            continue;
        }
        v.push(row(id, c.title().to_string(), "Window Management".into(), "Command", vec!["window".into()], String::new()));
    }
    for a in tiling::Action::ALL {
        let id = a.id();
        if settings.is_disabled(&id) {
            continue;
        }
        v.push(row(id, a.title(), "Window Tiling".into(), "Command", vec!["window".into()], String::new()));
    }
    for c in system::SystemCommand::ALL {
        let id = c.id();
        if settings.is_disabled(&id) {
            continue;
        }
        v.push(row(id, c.title(), "System".into(), "Command", c.keywords().iter().map(|s| s.to_string()).collect(), String::new()));
    }
    for q in store.load::<Vec<Quicklink>>("quicklinks.json") {
        let id = format!("quicklink:{}", q.id);
        if settings.is_disabled(&id) {
            continue;
        }
        v.push(row(id, q.name.clone(), q.link.clone(), "Quicklink", vec![], q.link.clone()));
    }
    for s in services::load_scripts(&script_dirs(settings, store)) {
        if settings.is_disabled(&s.id()) {
            continue;
        }
        v.push(row(
            s.id(),
            s.title.clone(),
            s.package_name.clone().unwrap_or_default(),
            "Script Command",
            s.description.iter().cloned().collect(),
            String::new(),
        ));
    }
    v
}

fn script_dirs(settings: &Settings, store: &Store) -> Vec<PathBuf> {
    let mut v = vec![store.scripts_dir()];
    v.extend(settings.script_directories.iter().map(|d| match d.strip_prefix("~/") {
        Some(r) => dirs::home_dir().unwrap_or_default().join(r),
        None => PathBuf::from(d),
    }));
    v
}

fn search(store: &Store, q: &str) -> i32 {
    let settings: Settings = store.load("settings.json");
    let frecency: Frecency = store.load("frecency.json");
    let apps = apps::list_apps_cached(Some(&store.path("apps-cache.plist")));
    let items = command_rows(&settings, store, &apps);
    let now = services::now_secs();
    let mut scored: Vec<(f64, &Row)> = items
        .iter()
        .filter_map(|r| {
            let rk = Rankable { id: &r.id, title: &r.title, subtitle: &r.subtitle, keywords: &r.keywords, alias: settings.alias(&r.id) };
            ranking::score(&rk, q, &frecency, now, settings.sensitivity).map(|s| (s, r))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.truncate(20);
    if !scored.is_empty() {
        println!("Results");
        for (_, r) in &scored {
            let detail = if r.detail.is_empty() { String::new() } else { format!("  {}", tilde_home(r.detail.as_ref())) };
            println!("  {:<14} {}{detail}", r.accessory, r.title);
        }
    }
    let hidden = app_hide::hidden_app_paths(&settings, &apps);
    let found: Vec<PathBuf> =
        files::search(q, 30, settings.file_search_content).into_iter().filter(|p| !app_hide::hidden_path(p, &hidden)).take(8).collect();
    if !found.is_empty() {
        println!("Files");
        for p in &found {
            println!("  {:<14} {}", "File", tilde_home(p));
        }
    }
    if scored.is_empty() && found.is_empty() {
        println!("Nothing matches “{q}”.");
    }
    0
}

fn list_apps(store: &Store, all: bool) -> i32 {
    let settings: Settings = store.load("settings.json");
    for a in apps::list_apps_cached(Some(&store.path("apps-cache.plist"))) {
        let path = a.path.to_string_lossy().to_string();
        let id = format!("app:{}", a.bundle_id.clone().unwrap_or_else(|| path.clone()));
        let hidden = app_hide::is_hidden_item(&settings, &id, Some(&path));
        if hidden && !all {
            continue;
        }
        let mark = if hidden { "  [hidden]" } else { "" };
        println!("{:<32} {:<52} {}{mark}", a.name, a.bundle_id.clone().unwrap_or_else(|| "—".into()), tilde_home(&a.path));
    }
    0
}

fn list_hidden(store: &Store) -> i32 {
    let settings: Settings = store.load("settings.json");
    let apps = apps::list_apps_cached(Some(&store.path("apps-cache.plist")));
    let mut n = 0;
    for (id, c) in &settings.commands {
        if !c.disabled {
            continue;
        }
        let Some(rest) = id.strip_prefix("app:") else { continue };
        n += 1;
        let name = apps
            .iter()
            .find(|a| a.bundle_id.as_deref() == Some(rest) || a.path.to_string_lossy() == rest)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| rest.rsplit('/').next().unwrap_or(rest).trim_end_matches(".app").to_string());
        println!("{name}\t{id}");
    }
    if n == 0 {
        println!("No hidden apps.");
    }
    0
}

/// `target` is an `app:` id, a bundle id, or a path (absolute, `~/…` or ending in `.app`).
/// Returns the item id to write plus, when the index knows the app, its info for messages.
fn resolve_app(apps: &[AppInfo], target: &str) -> (String, Option<AppInfo>) {
    if target.starts_with("app:") {
        return (target.to_string(), None);
    }
    let by_path = target.contains('/') || target.ends_with(".app");
    if !by_path {
        let found = apps.iter().find(|a| a.bundle_id.as_deref() == Some(target));
        return (format!("app:{target}"), found.cloned());
    }
    let p = tilde_expand(target);
    let canon = std::fs::canonicalize(&p).unwrap_or(p);
    let found = apps.iter().find(|a| std::fs::canonicalize(&a.path).unwrap_or_else(|_| a.path.clone()) == canon);
    match found {
        Some(a) => (format!("app:{}", a.bundle_id.clone().unwrap_or_else(|| a.path.to_string_lossy().to_string())), Some(a.clone())),
        None => (format!("app:{}", canon.to_string_lossy()), None),
    }
}

fn hide(store: &Store, target: &str, hide: bool) -> i32 {
    let mut settings: Settings = store.load("settings.json");
    let apps = apps::list_apps_cached(Some(&store.path("apps-cache.plist")));
    let (id, found) = resolve_app(&apps, target);
    if hide {
        settings.command_mut(&id).disabled = true;
    } else {
        // unhide by any spelling: the resolved id, the literal argument and the bundle path
        let mut gone = vec![id.clone(), format!("app:{target}")];
        if let Some(a) = &found {
            gone.push(crate::app_hide::path_id(&a.path.to_string_lossy()));
            if let Some(b) = &a.bundle_id {
                gone.push(format!("app:{b}"));
            }
        }
        for k in gone {
            if let Some(c) = settings.commands.get_mut(&k) {
                c.disabled = false;
            }
        }
    }
    match store.save("settings.json", &settings) {
        Ok(()) => {
            let name = found.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| id.clone());
            let verb = if hide { "hidden" } else { "shown again" };
            println!("{name} is {verb} ({id}). A running Ferrocast picks it up when it next shows; at the latest, next launch.");
            0
        }
        Err(e) => {
            eprintln!("ferrocast: could not save settings.json: {e}");
            1
        }
    }
}

fn login(store: &Store, arg: &str) -> i32 {
    let on = match arg {
        "on" | "yes" | "true" | "1" => true,
        "off" | "no" | "false" | "0" => false,
        _ => {
            eprintln!("ferrocast: login takes on or off");
            return 2;
        }
    };
    if let Err(e) = services::set_launch_at_login(on) {
        eprintln!("ferrocast: could not set launch at login: {e}");
        return 1;
    }
    let mut settings: Settings = store.load("settings.json");
    settings.launch_at_login = on;
    if let Err(e) = store.save("settings.json", &settings) {
        eprintln!("ferrocast: could not save settings.json: {e}");
        return 1;
    }
    println!("Launch at login {}.", if on { "on" } else { "off" });
    0
}

fn tilde_expand(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(r) => dirs::home_dir().unwrap_or_default().join(r),
        None => PathBuf::from(p),
    }
}

/// `p` with a leading home directory written as `~`.
fn tilde_home(p: &Path) -> String {
    if let Some(h) = dirs::home_dir() {
        if let Ok(r) = p.strip_prefix(&h) {
            return if r.as_os_str().is_empty() { "~".into() } else { format!("~/{}", r.display()) };
        }
    }
    p.to_string_lossy().to_string()
}
