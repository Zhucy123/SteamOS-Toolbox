//! Typed process boundary between the frozen GTK 3 UI and the existing toolbox.
//! No shell, no passwords and no generic privileged-command endpoint.

use std::{env, error::Error, process::ExitCode, sync::atomic::AtomicBool};
use steamdeck_toolbox::{
    actions::Action,
    cache, catalog, clover, dualboot,
    flatpak::{self, Scope},
    proton::{self, ReleaseFamily, ReleaseList, SteamTarget, XzFamily},
    system, watt_legacy_anchor,
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn scope(value: &str) -> Result<Scope> {
    match value {
        "user" => Ok(Scope::User),
        "system" => Ok(Scope::System),
        _ => Err("Unknown Flatpak installation.".into()),
    }
}

fn classic_action(op: &str, installation: &str, value: &str) -> Result<Action> {
    let scope = scope(installation)?;
    // Keep the classic bridge smaller than the standard CLI. In particular this
    // interface cannot perform a live boot, partition or system configuration edit.
    match op {
        "catalog-install" | "online-install" | "uninstall" | "flatpak-shortcut"
            if !flatpak::valid_app(value) =>
        {
            return Err("Choose one application.".into());
        }
        "catalog-install" | "online-install" | "uninstall" | "flatpak-shortcut" | "flathub"
        | "flathub-mirror" | "update" => (),
        "ge-install"
        | "ge-remove"
        | "cachy-install"
        | "cachy-remove"
        | "dw-install"
        | "dw-remove"
        | "shader-backup"
        | "shader-restore"
        | "compat-backup"
        | "compat-restore"
        | "deck-calibrate-sticks"
        | "deck-calibrate-triggers"
        | "hosts-steam-draft"
        | "zram-export"
        | "ntfs-draft"
        | "ntfs-windows-recovery"
        | "clover-release-stage"
        | "clover-release-verify"
        | "clover-release-rehearse"
        | "decky-plugin-remove"
        | "decky-plugin-restore"
        | "decky-vendor-install"
        | "decky-vendor-update"
        | "decky-store-install"
        | "decky-store-update"
        | "decky-service-install-stopped"
        | "decky-service-activate"
        | "decky-service-update"
        | "decky-service-remove"
        | "vendor-guide"
        | "anydesk-install"
        | "anydesk-remove"
        | "asklink-stage"
        | "asklink-install"
        | "asklink-verify"
        | "game-install"
        | "game-launch"
        | "watt-install"
        | "watt-remove"
        | "watt-restore"
        | "ubisoft-install"
        | "ubisoft-remove"
        | "ubisoft-restore"
        | "epic-install"
        | "epic-remove"
        | "epic-restore"
        | "battlenet-install"
        | "battlenet-remove"
        | "battlenet-restore"
            if matches!(scope, Scope::User) =>
        {
            ()
        }
        _ => return Err("Unsupported classic operation or scope.".into()),
    }
    let action = Action::parse(op, scope, value)?;
    if !action.allowed_on(system::BuildArchitecture::current()) {
        return Err("Unavailable on this architecture.".into());
    }
    Ok(action)
}

fn versions(family: &str, mode: &str) -> Result<Vec<String>> {
    let family = match family {
        "ge" => ReleaseFamily::Ge,
        "cachyos" => ReleaseFamily::Xz(XzFamily::Cachy),
        "dw" => ReleaseFamily::Xz(XzFamily::Dw),
        _ => return Err("Unknown Proton family.".into()),
    };
    match mode {
        "install" => match proton::available_releases(SteamTarget::Native, family)? {
            ReleaseList::Available(tags) => Ok(tags),
            ReleaseList::Limited { .. } => Err("GitHub rate limit. Try again later.".into()),
        },
        "uninstall" => Ok(proton::installed(SteamTarget::Native)?
            .into_iter()
            .filter_map(|(name, managed)| {
                let matches = match family {
                    ReleaseFamily::Ge => proton::valid_ge_tag(&name),
                    ReleaseFamily::Xz(xz) => xz.valid_tag(&name),
                };
                (managed && matches).then_some(name)
            })
            .collect()),
        _ => Err("Unknown Proton operation.".into()),
    }
}

fn caches(mode: &str) -> Result<String> {
    use steamdeck_toolbox::maintenance::{CacheTargets, Request, UsageScan};
    let available = CacheTargets::discover();
    let targets = match mode {
        "shader-backup" => available.shaders,
        "shader-restore" => available.shader_backups,
        "compat-backup" => available.prefixes,
        "compat-restore" => available.prefix_backups,
        _ => return Err("Unknown cache operation.".into()),
    };
    let scan = UsageScan::discover();
    let mut rows = Vec::new();
    for target in &targets {
        let request = Request::parse(mode, target)?;
        let (id, library) = target.split_once('@').ok_or("Invalid cache target.")?;
        let title =
            cache::game_title(std::path::Path::new(library), id.parse()?).unwrap_or_default();
        let size = scan.size(&request, || false)?;
        rows.push((id, title, size.bytes.div_ceil(1024 * 1024), target));
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row.2));
    Ok(serde_json::to_string(&rows)?)
}

fn store_choices(name: &str) -> Result<String> {
    let entries = steamdeck_toolbox::decky_store::catalogue()?;
    let mut found = entries
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(name) && !p.requires_root());
    let plugin = found
        .next()
        .ok_or("No matching non-root plugin in the official Decky catalogue.")?;
    if found.next().is_some() {
        return Err("Ambiguous catalogue entry.".into());
    }
    let rows = plugin
        .versions
        .iter()
        .filter(|v| v.downloadable() && !v.name.contains(['#', '@']))
        .map(|v| format!("{}@{}", plugin.id, v.name))
        .collect::<Vec<_>>();
    Ok(serde_json::to_string(&rows)?)
}

fn run(args: &[&str]) -> Result<String> {
    match args {
        ["dual"] => Ok(dualboot::inspect().detected().to_string()),
        ["cache", mode] => caches(mode),
        ["store", name] => store_choices(name),
        ["libraries"] => Ok(serde_json::to_string(&cache::libraries().0)?),
        ["watt-anchor"] => Ok(watt_legacy_anchor::inspect()),
        ["order", mount] => {
            let p = clover::firmware::plan_first(mount)?;
            let line = |ids: &[u16]| {
                ids.iter()
                    .map(|id| format!("Boot{id:04X}"))
                    .collect::<Vec<_>>()
                    .join(" → ")
            };
            Ok(format!(
                "Clover: Boot{:04X}\nBootOrder: {}\n→ {}\nBootNext: {:?}",
                p.clover,
                line(&p.before),
                line(&p.after),
                p.next
            ))
        }
        ["versions", family, mode] => Ok(serde_json::to_string(&versions(family, mode)?)?),
        ["apps", installation] => {
            let rows = match flatpak::installed_for(Some(scope(installation)?)) {
                flatpak::Status::Available(apps) => apps,
                other => return Err(format!("Flatpak: {other:?}").into()),
            };
            Ok(serde_json::to_string(
                &rows
                    .into_iter()
                    .filter(|app| flatpak::valid_app(&app.id))
                    .map(|app| (app.id, app.name))
                    .collect::<Vec<_>>(),
            )?)
        }
        ["search", installation, query] => {
            let rows = flatpak::search_online(scope(installation)?, query)?;
            Ok(serde_json::to_string(
                &rows
                    .into_iter()
                    .filter(|a| !a.installed)
                    .take(20)
                    .map(|a| (a.id, a.name))
                    .collect::<Vec<_>>(),
            )?)
        }
        [
            verb @ ("plan" | "apply"),
            lang @ ("zh" | "en"),
            installation,
            op,
            target,
        ] => {
            if *installation == "user" && matches!(*op, "settings-park" | "settings-restore") {
                let restore = *op == "settings-restore";
                return Ok(if *verb == "plan" {
                    steamdeck_toolbox::classic_recovery::plan(target, restore, *lang == "en")?
                } else {
                    steamdeck_toolbox::classic_recovery::apply(target, restore)?
                });
            }
            if *installation == "system" && *op == "classic-setting" {
                let setting = steamdeck_toolbox::classic_admin::Setting::parse(target)?;
                return Ok(if *verb == "plan" {
                    setting.plan(*lang == "en")
                } else {
                    steamdeck_toolbox::classic_admin::authorize(target)?
                });
            }
            let action = classic_action(op, installation, target)?;
            if *verb == "plan" {
                return Ok(action.plan(*lang == "en"));
            }
            // Never try to elevate this process. System Flatpak can ask the
            // desktop's authorization agent through its own system helper.
            if unsafe { libc::geteuid() } == 0 {
                return Err("Run Classic as your desktop user.".into());
            }
            let detail = action.execute(&AtomicBool::new(false))?.unwrap_or_default();
            // Shortcuts only for successful catalog installs, never an overwrite.
            if *op == "catalog-install" {
                let id = catalog::canon(target);
                let selected = std::iter::once(id)
                    .chain(catalog::candidates(id).iter().copied())
                    .find(|id| detail.split(", ").any(|r| r == format!("app/{id}//stable")));
                if let Some(selected) = selected {
                    if let Err(e) =
                        steamdeck_toolbox::shortcuts::create(scope(installation)?, selected)
                    {
                        return Ok(format!("{detail}\nDesktop: {e}"));
                    }
                }
            }
            Ok(detail)
        }
        _ => Err("Unknown classic request.".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_localized_and_targets_stay_data() {
        assert!(
            run(&["plan", "zh", "system", "update", ""])
                .unwrap()
                .contains("系统")
        );
        assert!(
            run(&["plan", "en", "system", "update", ""])
                .unwrap()
                .contains("system")
        );
        for id in ["--apply", "org.good.App,com.other.App", "../x", "a.b.c;id"] {
            assert!(run(&["plan", "en", "user", "uninstall", id]).is_err());
        }
    }

    #[test]
    fn bridge_rejects_unknown_scope_and_non_classic_operations() {
        for args in [
            ["plan", "en", "all", "update", ""],
            ["plan", "en", "system", "ge-install", "latest"],
            ["plan", "en", "user", "clover-primary-reinstall", "/esp"],
            [
                "plan",
                "en",
                "user",
                "compat-purge",
                "12#DELETE-SAVES@/x/steamapps",
            ],
            ["plan", "en", "user", "ntfs-register-ro", "0123456789ABCDEF"],
            ["command", "en", "user", "update", ""],
        ] {
            assert!(run(&args).is_err());
        }
    }
}
