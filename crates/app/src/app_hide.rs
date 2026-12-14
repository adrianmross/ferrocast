//! Apps the user does not want in results.
//!
//! "Disable Command" on an application writes `commands["app:<id>"].disabled` where the id is the
//! bundle id, or the bundle path when the app has none; a path entry (`app:/…`) hides by path.
//! Rebuild already drops disabled items. Spotlight file search is a second surface where a hidden
//! app can still surface — its `.app` bundle, or files inside it, arrive as ordinary files — so the
//! same exclusion is applied to file results.

use ferrocast_core::models::Settings;
use ferrocast_macos::apps::AppInfo;
use std::path::{Path, PathBuf};

/// The extra id a `Kind::App` item answers to, so a hidden app can be listed by path too.
/// `id` is `app:{path}` when the bundle has no identifier, in which case this is `None`.
pub(crate) fn path_id(path: &str) -> String {
    format!("app:{path}")
}

/// Is this item id disabled — for apps, by bundle id or by path?
pub(crate) fn is_hidden_item(settings: &Settings, id: &str, kind_path: Option<&str>) -> bool {
    settings.is_disabled(id) || kind_path.is_some_and(|p| settings.is_disabled(&path_id(p)))
}

/// The bundle paths of every hidden app: the literal path for path ids, or every indexed path
/// carrying a hidden bundle id. Symlinked locations appear under their resolved path as well, so a
/// result reached either way is caught.
pub(crate) fn hidden_app_paths(settings: &Settings, apps: &[AppInfo]) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut push = |p: PathBuf| {
        if let Ok(real) = std::fs::canonicalize(&p) {
            if real != p {
                out.push(real);
            }
        }
        out.push(p);
    };
    for (id, c) in &settings.commands {
        if !c.disabled {
            continue;
        }
        match id.strip_prefix("app:") {
            Some(rest) if rest.starts_with('/') => push(PathBuf::from(rest)),
            Some(bundle_id) => {
                for a in apps.iter().filter(|a| a.bundle_id.as_deref() == Some(bundle_id)) {
                    push(a.path.clone());
                }
            }
            None => {}
        }
    }
    out.sort();
    out.dedup();
    out
}

/// `p` is a hidden bundle itself or a file inside one.
pub(crate) fn hidden_path(p: &Path, hidden: &[PathBuf]) -> bool {
    let inside = |q: &Path| hidden.iter().any(|h| q == h || q.starts_with(h));
    inside(p) || std::fs::canonicalize(p).is_ok_and(|c| inside(&c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrocast_core::models::Settings;

    fn app(path: &str, bundle_id: Option<&str>) -> AppInfo {
        AppInfo { name: "X".into(), path: PathBuf::from(path), bundle_id: bundle_id.map(str::to_string), keywords: vec![] }
    }

    fn settings_with(ids: &[&str]) -> Settings {
        let mut s = Settings::default();
        for id in ids {
            s.command_mut(id).disabled = true;
        }
        s
    }

    #[test]
    fn hidden_item_answers_to_its_bundle_id_or_its_path() {
        let s = settings_with(&["app:com.example.x", "builtin:settings"]);
        assert!(is_hidden_item(&s, "app:com.example.x", Some("/Applications/X.app")));
        assert!(is_hidden_item(&s, "builtin:settings", None));
        assert!(!is_hidden_item(&s, "app:com.example.other", Some("/Applications/Other.app")));
        // a path id still hides an app whose item is keyed by bundle id
        let s = settings_with(&["app:/Applications/X.app"]);
        assert!(is_hidden_item(&s, "app:com.example.x", Some("/Applications/X.app")));
        assert!(!is_hidden_item(&s, "app:com.example.x", Some("/Applications/OtherX.app")));
        // …and a bundle id is not a path prefix
        assert!(!is_hidden_item(&s, "app:com.example.x", Some("/Applications/X.app2")));
    }

    #[test]
    fn hidden_paths_resolve_bundle_ids_and_pass_paths_through() {
        let root = std::env::temp_dir().join(format!("ferrocast-hide-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let real = std::fs::canonicalize(&root).unwrap();
        let bundle = real.join("X.app");
        std::fs::create_dir_all(&bundle).unwrap();
        let link = real.join("Link.app");
        std::os::unix::fs::symlink(&bundle, &link).unwrap();

        let apps = vec![
            app(bundle.to_str().unwrap(), Some("com.example.x")),
            app(link.to_str().unwrap(), Some("com.example.x")),
            app("/missing/Missing.app", Some("com.example.missing")),
            app("/enabled/On.app", Some("com.example.on")),
        ];
        let s = settings_with(&["app:com.example.x", "app:com.example.missing", "app:/elsewhere/Y.app", "app:com.example.on"]);
        // re-enable one: it must not be treated as hidden
        let s = {
            let mut s = s;
            s.commands.get_mut("app:com.example.on").unwrap().disabled = false;
            s
        };
        let hidden = hidden_app_paths(&s, &apps);
        assert!(hidden.contains(&bundle));
        assert!(hidden.contains(&link), "the link's own path is kept");
        assert!(hidden.contains(&std::fs::canonicalize(&link).unwrap()));
        assert!(hidden.contains(&PathBuf::from("/missing/Missing.app")), "missing bundles still resolve by id");
        assert!(hidden.contains(&PathBuf::from("/elsewhere/Y.app")));
        assert!(!hidden.contains(&PathBuf::from("/enabled/On.app")));
    }

    #[test]
    fn a_file_inside_a_hidden_bundle_is_hidden_but_its_siblings_are_not() {
        let hidden = vec![PathBuf::from("/Applications/X.app")];
        assert!(hidden_path(Path::new("/Applications/X.app"), &hidden));
        assert!(hidden_path(Path::new("/Applications/X.app/Contents/Info.plist"), &hidden));
        assert!(!hidden_path(Path::new("/Applications/X.app2"), &hidden));
        assert!(!hidden_path(Path::new("/Applications/Other.app"), &hidden));
        assert!(!hidden_path(Path::new("/Applications"), &hidden));
    }

    #[test]
    fn a_file_result_reached_through_a_symlink_is_caught_too() {
        let root = std::env::temp_dir().join(format!("ferrocast-hide-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let real = std::fs::canonicalize(&root).unwrap();
        let bundle = real.join("X.app");
        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        let link = real.join("Link.app");
        std::os::unix::fs::symlink(&bundle, &link).unwrap();

        let s = settings_with(&["app:com.example.x"]);
        let apps = vec![app(link.to_str().unwrap(), Some("com.example.x"))];
        let hidden = hidden_app_paths(&s, &apps);
        // the result arrived by the real path while the index listed the link
        assert!(hidden_path(&bundle.join("Contents/Info.plist"), &hidden));
        assert!(hidden_path(&link.join("Contents/Info.plist"), &hidden));
    }
}
