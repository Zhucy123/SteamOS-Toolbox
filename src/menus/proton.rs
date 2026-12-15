//! Fetching release metadata is independent of the installation task.
use crate::{ProtonReview, Toolbox};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use steamdeck_toolbox::proton::{
    OfflineRequest, ReleaseFamily, ReleaseList, SteamTarget, XzFamily, available_releases,
};

fn selection(query: &str) -> Option<(SteamTarget, ReleaseFamily)> {
    let (family, client) = query.split_once('/')?;
    let client = match client {
        "native" => SteamTarget::Native,
        "flatpak" => SteamTarget::Flatpak,
        _ => return None,
    };
    Some((client, release_family(family)?))
}

fn release_family(family: &str) -> Option<ReleaseFamily> {
    match family {
        "ge" => Some(ReleaseFamily::Ge),
        "cachy" => Some(ReleaseFamily::Xz(XzFamily::Cachy)),
        "dw" => Some(ReleaseFamily::Xz(XzFamily::Dw)),
        _ => None,
    }
}

fn archive_name(family: &str) -> Option<&'static str> {
    release_family(family)?
        .pinned_archive()
        .map(|(_, name)| name)
}

// No file access while typing or reviewing. Only confirmation can read the
// archive and the installer still enforces the exact size and SHA-256.
fn offline_target(family: &str, path: &str) -> Option<String> {
    let (tag, _) = release_family(family)?.pinned_archive()?;
    // Action::parse trims the entire request. Never silently change a filename.
    if path.trim() != path
        || path.ends_with('/')
        || path.ends_with("/.")
        || path.len() >= 4096
        || path.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let target = format!("{tag}|{path}");
    OfflineRequest::parse(&target).ok()?;
    Some(target)
}

fn exact_tag(family: &str, tag: &str) -> bool {
    release_family(family).is_some_and(|f| f.valid_tag(tag))
}

pub(super) fn bind(app: &Toolbox) {
    let review = app.global::<ProtonReview>();
    review.on_archive_name(|family| archive_name(&family).unwrap_or_default().into());
    review.on_offline_target(|family, path| {
        offline_target(&family, &path).unwrap_or_default().into()
    });
    review.on_exact_tag(|family, tag| exact_tag(&family, &tag));
    review.on_download_path(|family| {
        let Some(name) = archive_name(&family) else {
            return SharedString::default();
        };
        std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
            .and_then(|home| {
                home.join("Downloads")
                    .join(name)
                    .to_str()
                    .map(SharedString::from)
            })
            .unwrap_or_default()
    });
    let weak = app.as_weak();
    app.on_fetch_proton(move || {
        let Some(app) = weak.upgrade() else { return };
        let query = app.get_proton_query().to_string();
        let Some((client, family)) = selection(&query) else {
            return;
        };
        if app.get_proton_fetch_state() == "loading" {
            return;
        }
        app.set_proton_fetch_state("loading".into());
        let epoch = app.get_proton_epoch();
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let result = available_releases(client, family);
            let _ = weak.upgrade_in_event_loop(move |app| {
                // Comparing only the query would accept an old A -> B -> A result.
                if app.get_proton_epoch() != epoch
                    || app.get_proton_query().as_str() != query
                    || app.get_proton_fetch_state() != "loading"
                {
                    return;
                }
                let state = match result {
                    Err(_) => "error",
                    Ok(ReleaseList::Limited { retry_minutes }) => {
                        app.set_proton_retry_minutes(retry_minutes.unwrap_or(0) as i32);
                        "limited"
                    }
                    Ok(ReleaseList::Available(tags)) if tags.is_empty() => "empty",
                    Ok(ReleaseList::Available(tags)) => {
                        let tags: Vec<SharedString> = tags.into_iter().map(Into::into).collect();
                        app.set_release_tag(tags[0].clone());
                        app.set_proton_releases(ModelRc::new(VecModel::from(tags)));
                        "ready"
                    }
                };
                app.set_proton_fetch_state(state.into());
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_entry_cannot_fall_back_to_latest_or_another_tool() {
        for tag in [
            "",
            " ",
            "\t",
            "latest",
            " latest ",
            "GE-Proton11-17 ",
            "dwproton-11.0-18",
        ] {
            assert!(!exact_tag("ge", tag), "{tag:?}");
        }
        assert!(!exact_tag("unknown", "GE-Proton11-17"));
        assert!(exact_tag("ge", "GE-Proton11-17"));
        assert!(exact_tag("dw", "dwproton-11.0-18"));
        assert!(exact_tag("cachy", "cachyos-11.0-20261015-slr"));
    }

    #[test]
    fn offline_review_pins_the_right_archive_for_both_clients_without_file_io() {
        use steamdeck_toolbox::{actions::Action, flatpak::Scope};
        for (key, expected_tag, expected_name) in [
            ("ge", "GE-Proton11-17", "GE-Proton11-17-x86_64.tar.gz"),
            (
                "cachy",
                "cachyos-11.0-20261015-slr",
                "proton-cachyos-11.0-20261015-slr-x86_64.tar.xz",
            ),
            ("dw", "dwproton-11.0-18", "dwproton-11.0-18-x86_64.tar.xz"),
        ] {
            assert_eq!(archive_name(key), Some(expected_name));
            let path = format!("/missing path/安装包/{expected_name}");
            let target = offline_target(key, &path).unwrap();
            assert_eq!(target, format!("{expected_tag}|{path}"));
            for (op, client) in [
                ("proton-offline", SteamTarget::Native),
                ("proton-offline-flatpak", SteamTarget::Flatpak),
            ] {
                let action = Action::parse(op, Scope::User, &target).unwrap();
                assert!(Action::parse(op, Scope::System, &target).is_err());
                let Action::ProtonOffline(steam, request) = &action else {
                    panic!("must be offline")
                };
                assert_eq!(*steam, client);
                assert_eq!(request.tag(), expected_tag);
                assert_eq!(request.source_path(), std::path::Path::new(&path));
                for en in [true, false] {
                    let plan = action.plan(en);
                    assert!(plan.contains(expected_tag) && plan.contains(client.label(en)));
                    assert!(plan.contains(&path) && plan.contains("SHA-256"));
                }
            }
        }
    }

    #[test]
    fn offline_review_rejects_ambiguous_and_unpinned_targets() {
        for path in [
            "",
            "/",
            "./local",
            "~/Downloads/file",
            "/dir/",
            "/dir/.",
            "/dir/../file",
            "/dir/file ",
            "/dir/file|other",
            "/dir/file\nname",
            "/dir/\u{202e}file",
            "/dir/\u{2066}file",
        ] {
            assert!(offline_target("ge", path).is_none(), "{path:?}");
        }
        assert!(offline_target("unknown", "/dir/file").is_none());
        assert!(offline_target("ge", &format!("/{}", "a".repeat(4095))).is_none());
    }

    #[test]
    fn only_explicit_client_and_tool_pairs_make_a_request() {
        for client in ["native", "flatpak"] {
            for family in ["ge", "cachy", "dw"] {
                assert!(selection(&format!("{family}/{client}")).is_some());
            }
        }
        for query in [
            "",
            "ge/",
            "unknown/native",
            "dw/other",
            "cachy/native/extra",
        ] {
            assert!(selection(query).is_none());
        }
    }
}
