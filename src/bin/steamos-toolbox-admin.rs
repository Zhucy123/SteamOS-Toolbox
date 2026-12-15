//! Administrator entry point for a small fixed set of persistent system operations.
use std::{env, process::ExitCode};
use steamdeck_toolbox::{
    clover::firmware::OrderOperation, cryo_memory, decky_retirement, hosts_system, memory_reset,
    swap_system, watt_legacy_anchor, zram_system::Operation,
};

fn usage() {
    println!(
        "SteamOS Toolbox administrator helper\n\nsteamos-toolbox-admin zram install-generator|remove-generator [--apply]\nsteamos-toolbox-admin zram set|bootstrap conservative|balanced [--apply|--print-config]\nsteamos-toolbox-admin zram rollback|restore [--apply]\nsteamos-toolbox-admin swap prepare|prepare-btrfs|prepare-btrfs-subvolume 1g|2g|16g [--apply]\nsteamos-toolbox-admin swap init-btrfs-subvolume UUID [--apply]\nsteamos-toolbox-admin swap register-btrfs-mount|rollback-btrfs-mount UUID [--apply]\nsteamos-toolbox-admin swap arm|rollback [--apply]\nsteamos-toolbox-admin hosts clean|rollback [--apply]\nsteamos-toolbox-admin decky-system install|update|rollback|remove|restore ACCOUNT [--apply]\nsteamos-toolbox-admin decky-legacy park|quiesce|retire-boot-link ACCOUNT [--apply]\nsteamos-toolbox-admin watt-legacy-anchor park FILE_SHA256 [--apply]\nsteamos-toolbox-admin memory reset-next-boot [--apply]\nsteamos-toolbox-admin cryo-memory stage|rollback [--apply|--print-config]\nsteamos-toolbox-admin clover-order first MOUNT [--apply]\nsteamos-toolbox-admin clover-order rollback [--apply]\n\nWithout --apply, no changes are made. Only --apply requires an administrator."
    );
}

fn main() -> ExitCode {
    let mut arguments = env::args().skip(1).collect::<Vec<_>>();
    if arguments.is_empty() || arguments == ["--help"] {
        usage();
        return ExitCode::SUCCESS;
    }
    if arguments == ["--version"] {
        println!("SteamOS Toolbox Admin {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    // A package version alone cannot distinguish old builds published under
    // the same beta label. Bump the protocol for incompatible desktop changes.
    if arguments == ["--desktop-admin-protocol"] {
        println!("steamos-toolbox-desktop-admin/1");
        return ExitCode::SUCCESS;
    }
    if !steamdeck_toolbox::system::BuildArchitecture::current().allows_platform_tools() {
        eprintln!(
            "Administrator operations are not available on this build architecture; no changes made."
        );
        return ExitCode::FAILURE;
    }
    if arguments.first().map(String::as_str) == Some("watt-legacy-anchor") {
        let apply = arguments.last().is_some_and(|s| s == "--apply");
        if apply {
            arguments.pop();
        }
        let action = match watt_legacy_anchor::Park::parse(&arguments[1..]) {
            Ok(action) => action,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        };
        if !apply {
            println!("Plan: {}\nNo changes made.", action.describe());
            return ExitCode::SUCCESS;
        }
        return match action.apply() {
            Ok(path) => {
                println!(
                    "Archived only the fixed anchor at {}. Existing trust bundles may still trust it; no bundle, other anchor, or hosts file was changed.",
                    path.display()
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().map(String::as_str) == Some("decky-system") {
        let apply = arguments.last().is_some_and(|s| s == "--apply");
        if apply {
            arguments.pop();
        }
        let request = match decky_retirement::system::Request::parse(&arguments[1..]) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        };
        if !apply {
            println!("Plan: {}\nNo changes made.", request.describe());
            return ExitCode::SUCCESS;
        }
        return match request.apply() {
            Ok(()) => {
                println!(
                    "Changed the system unit on disk. Reload systemd or reboot before further operations. No service was started."
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().map(String::as_str) == Some("decky-legacy") {
        let apply = arguments.last().is_some_and(|s| s == "--apply");
        if apply {
            arguments.pop();
        }
        if arguments.get(1).is_some_and(|s| s == "retire-boot-link") {
            let op = match decky_retirement::boot_link::BootLinkOperation::parse(&arguments[1..]) {
                Ok(op) => op,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::from(2);
                }
            };
            if !apply {
                println!("Plan: {}\nNo changes made.", op.describe());
                return ExitCode::SUCCESS;
            }
            return match op.apply() {
                Ok(path) => {
                    println!(
                        "Legacy Decky boot link archived; disabled on disk. Backup: {}. No service reload or restart requested.",
                        path.display()
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        if arguments.get(1).is_some_and(|s| s == "quiesce") {
            let op = match decky_retirement::quiesce::QuiesceOperation::parse(&arguments[1..]) {
                Ok(op) => op,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::from(2);
                }
            };
            if !apply {
                println!("Plan: {}\nNo changes made.", op.describe());
                return ExitCode::SUCCESS;
            }
            return match op.apply() {
                Ok(path) => {
                    println!(
                        "Stopped the legacy service without changing boot enablement. Backup: {}.",
                        path.display()
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        let op = match decky_retirement::ParkOperation::parse(&arguments[1..]) {
            Ok(op) => op,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        };
        if !apply {
            println!("Plan: {}\nNo changes made.", op.describe());
            return ExitCode::SUCCESS;
        }
        return match op.apply() {
            Ok(path) => {
                println!(
                    "Parked the legacy unit at {}. No loader or service was run. Reboot when convenient to refresh systemd before continuing migration.",
                    path.display()
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().map(String::as_str) == Some("clover-order") {
        let apply = arguments.last().is_some_and(|s| s == "--apply");
        if apply {
            arguments.pop();
        }
        let op = match OrderOperation::parse(&arguments[1..]) {
            Ok(op) => op,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        };
        if !apply {
            println!("Plan: {}\nNo changes made.", op.describe());
            return ExitCode::SUCCESS;
        }
        return match op.apply() {
            Ok(true) => {
                println!(
                    "Verified BootOrder change. BootNext and EFI files were unchanged; no reboot requested."
                );
                ExitCode::SUCCESS
            }
            Ok(false) => {
                println!("No firmware write needed.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().map(String::as_str) == Some("memory") {
        let apply = arguments == ["memory", "reset-next-boot", "--apply"];
        if !apply && arguments != ["memory", "reset-next-boot"] {
            eprintln!("Use memory reset-next-boot [--apply]; no custom paths are allowed.");
            return ExitCode::from(2);
        }
        return match memory_reset::run(apply) {
            Ok(report) => {
                println!("{report}");
                if !apply {
                    println!("Preview only. No changes made. Use --apply to confirm.");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().map(String::as_str) == Some("cryo-memory") {
        let mode = arguments
            .last()
            .filter(|s| matches!(s.as_str(), "--apply" | "--print-config"))
            .cloned();
        if mode.is_some() {
            arguments.pop();
        }
        let op = match cryo_memory::Operation::parse(&arguments[1..]) {
            Ok(op) => op,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        };
        return match mode.as_deref() {
            Some("--apply") => match op.apply() {
                Ok(()) => {
                    println!("Updated the next-boot profile. Running settings were not changed.");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            },
            Some("--print-config") => match op.config() {
                Some(config) => {
                    print!("{config}");
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("Use stage to print a configuration.");
                    ExitCode::from(2)
                }
            },
            _ => {
                println!("Plan: {}\nNo changes made.", op.describe());
                ExitCode::SUCCESS
            }
        };
    }
    if arguments.first().map(String::as_str) == Some("hosts") {
        let apply = arguments.last().is_some_and(|s| s == "--apply");
        if apply {
            arguments.pop();
        }
        let op = match hosts_system::Operation::parse(&arguments[1..]) {
            Ok(op) => op,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        };
        if !apply {
            println!("Plan: {}\nNo changes made.", op.describe());
            return ExitCode::SUCCESS;
        }
        return match op.apply() {
            Ok(true) => {
                println!("Updated /etc/hosts. DNS was not flushed.");
                ExitCode::SUCCESS
            }
            Ok(false) => {
                println!("No change needed.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().map(String::as_str) == Some("swap") {
        let apply = arguments.last().is_some_and(|s| s == "--apply");
        if apply {
            arguments.pop();
        }
        let op = match swap_system::Operation::parse(&arguments[1..]) {
            Ok(op) => op,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        };
        if !apply {
            println!("Plan: {}\nNo changes made.", op.describe());
            return ExitCode::SUCCESS;
        }
        return match op.apply() {
            Ok(()) => {
                println!("Done. No active swap or service was changed.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments.first().map(String::as_str) != Some("zram") {
        eprintln!("Unknown administrator operation.");
        return ExitCode::from(2);
    }
    let mode = arguments
        .last()
        .filter(|s| matches!(s.as_str(), "--apply" | "--print-config"))
        .cloned();
    if mode.is_some() {
        arguments.pop();
    }
    let op = match Operation::parse(&arguments[1..]) {
        Ok(op) => op,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match mode.as_deref() {
        Some("--apply") => match op.apply() {
            Ok(()) => println!("Saved for a future boot. No running swap or service was changed."),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        Some("--print-config") => match op.proposed_config() {
            Some(s) => print!("{s}"),
            None => {
                eprintln!("Only zram set and bootstrap can print a proposed configuration.");
                return ExitCode::from(2);
            }
        },
        _ => println!("Plan: {}\nNo changes made.", op.describe()),
    }
    ExitCode::SUCCESS
}
