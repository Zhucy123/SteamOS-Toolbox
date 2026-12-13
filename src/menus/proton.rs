//! Fetching release metadata is independent of the installation task.
use crate::Toolbox;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use steamdeck_toolbox::proton::{
    ReleaseFamily, ReleaseList, SteamTarget, XzFamily, available_releases,
};

fn selection(query: &str) -> Option<(SteamTarget, ReleaseFamily)> {
    let (family, client) = query.split_once('/')?;
    let client = match client {
        "native" => SteamTarget::Native,
        "flatpak" => SteamTarget::Flatpak,
        _ => return None,
    };
    let family = match family {
        "ge" => ReleaseFamily::Ge,
        "cachy" => ReleaseFamily::Xz(XzFamily::Cachy),
        "dw" => ReleaseFamily::Xz(XzFamily::Dw),
        _ => return None,
    };
    Some((client, family))
}

pub(super) fn bind(app: &Toolbox) {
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
