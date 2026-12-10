//! Discovery only. Never read ExecStart, unit contents, environment or plugin data.
use crate::decky_service::{UNIT, systemctl_at};
use std::{collections::BTreeMap, fmt::Write, io, path::Path, thread};

const LEGACY: &str = "plugin_loader.service";
const PROPS: &str =
    "--property=LoadState,ActiveState,UnitFileState,FragmentPath,DropInPaths,NeedDaemonReload";

#[derive(Debug, Default, PartialEq, Eq)]
enum UnitStatus {
    #[default]
    Unknown,
    Absent,
    Present {
        load: &'static str,
        activity: &'static str,
        enablement: &'static str,
        origin: &'static str,
        overrides: &'static str,
        stale: &'static str,
    },
}

fn label(value: &str, allowed: &[&'static str]) -> &'static str {
    allowed
        .iter()
        .copied()
        .find(|&v| v == value)
        .unwrap_or("unknown")
}

fn origin(path: &str, user: bool) -> &'static str {
    let path = Path::new(path);
    if !path.is_absolute()
        || path
            .components()
            .any(|p| p == std::path::Component::ParentDir)
    {
        return "unknown";
    }
    if path.starts_with("/run") {
        return "runtime";
    }
    let layer = if user { "user" } else { "system" };
    if ["/usr/lib", "/lib"]
        .iter()
        .any(|p| path.starts_with(Path::new(p).join("systemd").join(layer)))
    {
        "distribution"
    } else if path.starts_with(Path::new("/etc/systemd").join(layer)) {
        "administrator"
    } else {
        "custom"
    }
}

fn parse(ok: bool, output: &str, user: bool) -> UnitStatus {
    let mut fields = BTreeMap::new();
    for (key, value) in output.lines().filter_map(|l| l.split_once('=')) {
        if matches!(
            key,
            "LoadState"
                | "ActiveState"
                | "UnitFileState"
                | "FragmentPath"
                | "DropInPaths"
                | "NeedDaemonReload"
        ) && fields.insert(key, value).is_some()
        {
            return UnitStatus::Unknown;
        }
    }
    let get = |key| fields.get(key).copied().unwrap_or("");
    let load = get("LoadState");
    let active = get("ActiveState");
    let stale = get("NeedDaemonReload");
    let fragment = get("FragmentPath");
    let enabled = get("UnitFileState");
    let overrides = get("DropInPaths");
    if load == "not-found"
        && active == "inactive"
        && stale != "yes"
        && fragment.is_empty()
        && enabled.is_empty()
        && overrides.is_empty()
    {
        return UnitStatus::Absent;
    }
    let known_load = label(
        load,
        &[
            "loaded",
            "masked",
            "not-found",
            "error",
            "bad-setting",
            "merged",
        ],
    );
    if known_load == "unknown" || (!ok && load == "loaded") {
        return UnitStatus::Unknown;
    }
    UnitStatus::Present {
        load: known_load,
        activity: label(
            active,
            &[
                "active",
                "inactive",
                "failed",
                "activating",
                "deactivating",
                "reloading",
                "maintenance",
                "refreshing",
            ],
        ),
        enablement: label(
            enabled,
            &[
                "enabled",
                "enabled-runtime",
                "disabled",
                "masked",
                "masked-runtime",
                "static",
                "linked",
                "linked-runtime",
                "alias",
                "indirect",
                "generated",
                "transient",
            ],
        ),
        origin: origin(fragment, user),
        overrides: match fields.get("DropInPaths") {
            Some(&"") => "no",
            Some(_) => "yes",
            None => "unknown",
        },
        stale: label(stale, &["yes", "no"]),
    }
}

fn query(
    user: bool,
    name: &str,
    read: impl Fn(bool, &[&str]) -> io::Result<(bool, String)>,
) -> UnitStatus {
    read(
        user,
        &[
            "--no-pager",
            "--no-ask-password",
            "show",
            "--all",
            PROPS,
            name,
        ],
    )
    .map(|(ok, output)| parse(ok, &output, user))
    .unwrap_or_default()
}

fn conflict(states: &[UnitStatus; 3]) -> Option<bool> {
    if states
        .iter()
        .filter(|s| matches!(s, UnitStatus::Present { .. }))
        .count()
        > 1
    {
        Some(true)
    } else if states.contains(&UnitStatus::Unknown) {
        None
    } else {
        Some(false)
    }
}

pub fn report(en: bool) -> String {
    let checks = [(false, LEGACY), (true, LEGACY), (true, UNIT)];
    let states = thread::scope(|scope| {
        let reads = checks.map(|(user, unit)| {
            scope.spawn(move || {
                query(user, unit, |u, argv| {
                    systemctl_at("/usr/bin/systemctl", u, argv)
                })
            })
        });
        reads.map(|result| result.join().unwrap_or_default())
    });
    let mut output = String::new();
    let local = |zh: &'static str, english: &'static str| if en { english } else { zh };
    for ((user, unit), state) in checks.into_iter().zip(&states) {
        let scope = if user {
            local("用户", "User")
        } else {
            local("系统", "System")
        };
        let _ = write!(output, "{scope} {unit}: ");
        match state {
            UnitStatus::Unknown => {
                let _ = writeln!(output, "{}", local("无法核实", "unavailable"));
            }
            UnitStatus::Absent => {
                let _ = writeln!(output, "{}", local("未找到", "not found"));
            }
            UnitStatus::Present {
                load,
                activity,
                enablement,
                origin,
                overrides,
                stale,
            } => {
                let headings = local(
                    "加载/运行/启用/来源/覆盖/待重载",
                    "load/activity/enablement/origin/overrides/reload-needed",
                );
                let _ = writeln!(
                    output,
                    "{headings}: {load} / {activity} / {enablement} / {origin} / {overrides} / {stale}"
                );
            }
        }
    }
    let note = match conflict(&states) {
        Some(true) => local(
            "多个 Decky 服务条目并存。迁移前需确认实际使用哪个。",
            "Multiple Decky unit registrations coexist. Identify the one in use before migrating.",
        ),
        Some(false) => local(
            "在这三个固定条目中未发现并存。",
            "No overlap found among these three fixed unit registrations.",
        ),
        None => local(
            "状态不全，无法排除并存。",
            "Some states are unavailable; coexistence cannot be ruled out.",
        ),
    };
    let _ = writeln!(output, "{note}");
    let _ = writeln!(
        output,
        "{}",
        local(
            "仅查看 systemd 报告；未核验加载器来源，也未修改任何服务。",
            "Read-only systemd metadata; no loader provenance is verified and no services were changed."
        )
    );
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_read_only_query_never_emits_paths_or_arbitrary_values() {
        let found = query(false, LEGACY, |user, args| {
            assert!(!user);
            assert_eq!(
                args,
                &[
                    "--no-pager",
                    "--no-ask-password",
                    "show",
                    "--all",
                    PROPS,
                    LEGACY
                ]
            );
            Ok((true, "LoadState=loaded\nActiveState=active\nUnitFileState=enabled\nFragmentPath=/etc/systemd/system/plugin_loader.service\nDropInPaths=/home/private/some.conf\nNeedDaemonReload=yes\n".into()))
        });
        assert_eq!(
            found,
            UnitStatus::Present {
                load: "loaded",
                activity: "active",
                enablement: "enabled",
                origin: "administrator",
                overrides: "yes",
                stale: "yes"
            }
        );
        assert_eq!(
            origin("/usr/lib/systemd/system/../alternate", false),
            "unknown"
        );
        assert_eq!(
            parse(false, "LoadState=loaded\nActiveState=active\n", false),
            UnitStatus::Unknown
        );
    }

    #[test]
    fn manager_failure_and_duplicate_properties_are_not_absence() {
        assert_eq!(parse(false, "", true), UnitStatus::Unknown);
        assert_eq!(
            parse(false, "LoadState=not-found\nActiveState=inactive\n", true),
            UnitStatus::Absent
        );
        assert_ne!(
            parse(false, "LoadState=not-found\nActiveState=active\n", true),
            UnitStatus::Absent
        );
        assert_eq!(
            parse(
                true,
                "LoadState=loaded\nLoadState=not-found\nActiveState=inactive\n",
                false
            ),
            UnitStatus::Unknown
        );
        assert_eq!(
            conflict(&[UnitStatus::Unknown, UnitStatus::Absent, UnitStatus::Absent]),
            None
        );
        assert_eq!(
            conflict(&[
                parse(false, "LoadState=masked\nActiveState=inactive\n", false),
                parse(true, "LoadState=loaded\nActiveState=inactive\n", true),
                UnitStatus::Unknown
            ]),
            Some(true)
        );
    }
}
