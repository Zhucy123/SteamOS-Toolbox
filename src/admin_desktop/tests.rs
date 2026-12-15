use super::*;
use std::{ffi::OsStr, os::unix::process::ExitStatusExt, path::Path, process::ExitStatus};
use steamdeck_toolbox::{cryo_memory, hosts_system, swap_system, zram_system};

fn output(code: i32, stdout: &str, stderr: &str) -> Output {
    Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    }
}

fn version() -> Output {
    output(
        0,
        concat!("SteamOS Toolbox Admin ", env!("CARGO_PKG_VERSION"), "\n"),
        "",
    )
}

fn ready(key: &str) -> Operation {
    let spec = ACTIONS.iter().find(|s| s.key == key).unwrap();
    Operation {
        spec,
        target: spec.choices[0],
        review: Ok(Review::fixture()),
    }
}

#[test]
fn all_choices_match_the_real_helper_grammar_and_never_pass_through_input() {
    let ui = include_str!("../../ui/admin-tools.slint");
    assert_eq!(ACTIONS.len(), 14);
    for spec in ACTIONS {
        assert!(Operation::is_admin(spec.key));
        assert!(ui.contains(&format!("\"{}\"", spec.key)));
        assert_eq!(Operation::title(spec.key, true), spec.title.1);
        assert_eq!(Operation::title(spec.key, false), spec.title.0);
        for invalid in [
            "--apply",
            "2g ",
            "2g --apply",
            "default",
            "/tmp/a",
            "x\0",
            "16G",
            ";",
        ] {
            assert!(Operation::parse(spec.key, true, invalid).is_err());
        }
        for &choice in spec.choices {
            assert!(Operation::parse(spec.key, false, choice).is_err());
            let mut op = ready(spec.key);
            op.target = choice;
            assert!(!op.blocked());
            for english in [true, false] {
                let plan = op.plan(english);
                assert!(plan.contains(label(spec.scope, english)));
                if spec.choices == SIZE {
                    assert!(plan.contains(&format!("{} GiB", choice.trim_end_matches('g'))));
                }
                if spec.choices == PROFILE {
                    assert!(plan.contains(if choice == "balanced" {
                        "4 GiB"
                    } else {
                        "2 GiB"
                    }));
                }
            }
            let mut calls = 0;
            let result = op.run(
                || Ok(Review::fixture()),
                |cmd| {
                    calls += 1;
                    assert_eq!(cmd.get_current_dir(), Some(Path::new("/")));
                    assert_eq!(
                        cmd.get_envs().collect::<Vec<_>>(),
                        [(OsStr::new("LC_ALL"), Some(OsStr::new("C")))]
                    );
                    let args = cmd
                        .get_args()
                        .map(|a| a.to_str().unwrap())
                        .collect::<Vec<_>>();
                    if calls == 1 {
                        assert_eq!(cmd.get_program(), HELPER);
                        assert_eq!(args, ["--version"]);
                        return Ok(version());
                    }
                    if calls == 2 {
                        assert_eq!(cmd.get_program(), HELPER);
                        assert_eq!(args, ["--desktop-admin-protocol"]);
                        return Ok(output(0, "steamos-toolbox-desktop-admin/1\n", ""));
                    }
                    assert_eq!(cmd.get_program(), PKEXEC);
                    assert_eq!(args[..2], ["--disable-internal-agent", HELPER]);
                    assert_eq!(args[2..4], spec.words);
                    assert_eq!(args.last(), Some(&"--apply"));
                    assert_eq!(args.len(), if choice.is_empty() { 5 } else { 6 });
                    if !choice.is_empty() {
                        assert_eq!(args[4], choice);
                    }
                    let tail = args[3..args.len() - 1]
                        .iter()
                        .map(|s| s.to_string())
                        .collect::<Vec<_>>();
                    match args[2] {
                        "hosts" => {
                            hosts_system::Operation::parse(&tail).unwrap();
                        }
                        "zram" => {
                            zram_system::Operation::parse(&tail).unwrap();
                        }
                        "swap" => {
                            swap_system::Operation::parse(&tail).unwrap();
                        }
                        "cryo-memory" => {
                            cryo_memory::Operation::parse(&tail).unwrap();
                        }
                        "memory" => assert_eq!(tail, ["reset-next-boot"]),
                        _ => panic!("not a desktop operation"),
                    }
                    Ok(output(126, "", "discard credentials"))
                },
            );
            assert_eq!(calls, 3);
            let error = result.unwrap_err();
            assert!(error.starts_with("Authorization cancelled."));
            assert!(!error.contains("credentials"));
        }
    }
    for key in [
        "admin-zram-install-generator",
        "admin-shell",
        "admin-swap-arm ",
        "admin-clover-order",
    ] {
        assert!(Operation::parse(key, true, "").is_err());
    }
    assert!(Operation::parse("admin-zram-set", true, "").is_err());
    assert!(Operation::parse("admin-swap-arm", true, "1g").is_err());
    assert!(Operation::parse("admin-hosts-clean", true, "/etc/hosts").is_err());
}

#[test]
fn no_authorization_after_a_blocked_or_stale_review_or_version_mismatch() {
    let mut op = ready("admin-hosts-clean");
    op.review = Err(Block::Helper);
    assert!(op.blocked() && op.plan(true).contains(HELPER));
    assert!(op.run(|| panic!(), |_| panic!()).is_err());

    let op = ready("admin-swap-arm");
    assert!(op.run(|| Err(Block::Broker), |_| panic!()).is_err());
    let mut checks = 0;
    let error = op
        .run(
            || {
                checks += 1;
                if checks == 1 {
                    Ok(Review::fixture())
                } else {
                    Err(Block::Restricted)
                }
            },
            |cmd| {
                assert_eq!(cmd.get_program(), HELPER);
                Ok(version())
            },
        )
        .unwrap_err();
    assert_eq!(checks, 2);
    assert!(error.contains("blocks elevation"));
    let error = op
        .run(
            || Ok(Review::fixture()),
            |cmd| {
                assert_eq!(cmd.get_program(), HELPER);
                Ok(output(0, "SteamOS Toolbox Admin 0.0.0\n", ""))
            },
        )
        .unwrap_err();
    assert!(error.contains("version mismatch"));
}

#[test]
fn verify_the_specific_result_and_never_echo_untrusted_output() {
    let hosts = ["hosts", "clean"];
    let message = "Updated /etc/hosts. DNS was not flushed.\n";
    assert!(
        outcome(hosts, output(0, message, ""))
            .unwrap()
            .contains("Original retained")
    );
    assert!(
        outcome(hosts, output(0, "No change needed.\n", ""))
            .unwrap()
            .contains("No change needed.")
    );
    assert!(outcome(["swap", "arm"], output(0, message, "")).is_err());
    for code in [0, 1, 2, 126, 127, 254] {
        let error = outcome(hosts, output(code, "secret", "secret")).unwrap_err();
        assert!(!error.contains("secret"));
        if code == 127 {
            assert!(error.contains("Not authorized"));
        }
    }
    let op = ["memory", "reset-next-boot"];
    let report = "disk swap registration: reset\nZRAM profile: no enabled Toolbox setting\nCryo-style profile: reset\nNo live swap, kernel settings or services were changed.\n";
    assert!(
        outcome(op, output(0, report, ""))
            .unwrap()
            .contains("ZRAM profile: no enabled Toolbox setting")
    );
    assert!(outcome(op, output(0, &format!("{report}extra"), "")).is_err());
    let failed = "Reset stopped at Cryo-style profile: secret. Confirmed earlier changes: disk swap registration, ZRAM profile. Recheck the failed step before trying again; later steps were not run.";
    let error = outcome(op, output(1, "", failed)).unwrap_err();
    assert!(error.contains("disk swap registration, ZRAM profile"));
    assert!(!error.contains("secret"));
}

#[test]
fn same_version_legacy_helper_or_bad_protocol_never_starts_authorization() {
    for response in [
        output(2, "", "Unknown administrator operation.\n"),
        output(1, "steamos-toolbox-desktop-admin/1\n", ""),
        output(0, "steamos-toolbox-desktop-admin/2\n", ""),
        output(0, "steamos-toolbox-desktop-admin/1\nextra\n", ""),
        output(0, "steamos-toolbox-desktop-admin/1\n", "unexpected"),
    ] {
        let mut calls = 0;
        let error = ready("admin-hosts-clean")
            .run(
                || Ok(Review::fixture()),
                |cmd| {
                    calls += 1;
                    assert_eq!(cmd.get_program(), HELPER);
                    match calls {
                        1 => {
                            assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["--version"]);
                            Ok(version())
                        }
                        2 => {
                            assert_eq!(
                                cmd.get_args().collect::<Vec<_>>(),
                                ["--desktop-admin-protocol"]
                            );
                            Ok(response.clone())
                        }
                        _ => panic!("unexpected authorization attempt"),
                    }
                },
            )
            .unwrap_err();
        assert_eq!(calls, 2);
        assert!(error.contains("protocol mismatch"));
    }
}
