//! Confirmed desktop requests for the separately installed system helper.
//! Nothing from an editable text field, the environment or PATH is executed.
mod trust;

use std::{
    io,
    process::{Command, Output, Stdio},
};
use trust::{Block, HELPER, PKEXEC, Review};

type Pair = (&'static str, &'static str);

struct Spec {
    key: &'static str,
    words: [&'static str; 2],
    choices: &'static [&'static str],
    title: Pair,
    scope: Pair,
}

const PROFILE: &[&str] = &["conservative", "balanced"];
const SIZE: &[&str] = &["1g", "2g", "16g"];
const FIXED: &[&str] = &[""];

// Keep this narrower than the command-line helper. In particular there is
// no installer, mount, arbitrary account, command, path or file input.
const ACTIONS: &[Spec] = &[
    Spec {
        key: "admin-hosts-clean",
        words: ["hosts", "clean"],
        choices: FIXED,
        title: ("清理系统 Steam hosts", "Clean system Steam hosts"),
        scope: (
            "只从 /etc/hosts 移除旧版指定的 Steam 域名。保留其他别名、注释和私有原件，可在本页恢复。不清理 DNS 缓存。",
            "Remove only legacy Steam aliases from /etc/hosts. Keep other aliases, comments and a private original for restore on this page. No DNS flush.",
        ),
    },
    Spec {
        key: "admin-hosts-rollback",
        words: ["hosts", "rollback"],
        choices: FIXED,
        title: ("恢复系统 hosts", "Restore system hosts"),
        scope: (
            "从系统私有备份恢复原始 /etc/hosts。仅在当前文件仍与上次清理结果一致时写入。不清理 DNS 缓存。",
            "Restore the exact private original only if /etc/hosts still matches the Toolbox cleanup. No DNS flush.",
        ),
    },
    Spec {
        key: "admin-zram-set",
        words: ["zram", "set"],
        choices: PROFILE,
        title: ("设置 ZRAM", "Set ZRAM profile"),
        scope: (
            "只为已由 zram-generator 管理的 zram0 写入下次启动配置。不改变当前交换空间或其他运行设置。",
            "Write a next-boot profile only for an existing zram0 swap managed by zram-generator. No change to live swap, priority or compression.",
        ),
    },
    Spec {
        key: "admin-zram-bootstrap",
        words: ["zram", "bootstrap"],
        choices: PROFILE,
        title: ("首次配置 ZRAM", "Set up initial ZRAM"),
        scope: (
            "为下次启动配置 zram0。要求已安装 zram-generator、没有其他配置或已启用的设备。不会安装组件或启用交换空间。",
            "Configure zram0 for the next boot. Requires zram-generator with no competing policy or initialized device. No component install or swap activation.",
        ),
    },
    Spec {
        key: "admin-zram-rollback",
        words: ["zram", "rollback"],
        choices: FIXED,
        title: ("撤销 ZRAM 配置", "Roll back ZRAM"),
        scope: (
            "仅移出并备份未被修改的工具箱 ZRAM 配置。保留当前交换空间，可从备份恢复配置。",
            "Move only the unchanged Toolbox profile to a retained backup. Live swap stays active. Use Restore saved profile to undo.",
        ),
    },
    Spec {
        key: "admin-zram-restore",
        words: ["zram", "restore"],
        choices: FIXED,
        title: ("恢复 ZRAM 配置", "Restore ZRAM"),
        scope: (
            "只从验证通过的工具箱备份恢复下次启动配置。不覆盖其他文件或修改当前交换空间。",
            "Restore a verified Toolbox backup for the next boot. Never overwrite an existing file or change live swap.",
        ),
    },
    Spec {
        key: "admin-swap-prepare",
        words: ["swap", "prepare"],
        choices: SIZE,
        title: ("准备 ext4 Swap 文件", "Prepare ext4 swap"),
        scope: (
            "仅在可写的 ext4 上完整分配私有 Swap 文件。保留 1 GiB 和 5% 中更大的可用空间。",
            "Fully allocate a private file on writable ext4 only. Leave at least 1 GiB or 5% of the volume free, whichever is larger.",
        ),
    },
    Spec {
        key: "admin-swap-prepare-btrfs",
        words: ["swap", "prepare-btrfs"],
        choices: SIZE,
        title: ("准备专用 Btrfs Swap 文件", "Prepare dedicated Btrfs swap"),
        scope: (
            "需要已挂载到 /var/lib/steamos_toolbox 的空单设备专用 Btrfs 卷和 btrfs-progs 6.1+。不会分区或挂载。",
            "Requires an empty dedicated single-device Btrfs volume mounted at /var/lib/steamos_toolbox and btrfs-progs 6.1+. No partitioning or mounting.",
        ),
    },
    Spec {
        key: "admin-swap-prepare-subvolume",
        words: ["swap", "prepare-btrfs-subvolume"],
        choices: SIZE,
        title: ("准备 Btrfs 子卷 Swap 文件", "Prepare Btrfs subvolume swap"),
        scope: (
            "需要已挂载的空 /@steamos-toolbox-swap 子卷及匹配的 fstab 或工具箱挂载单元。不会创建子卷、挂载或修改 fstab。",
            "Requires the mounted, empty /@steamos-toolbox-swap subvolume with a matching fstab or Toolbox mount unit. No creation, mount or fstab edit.",
        ),
    },
    Spec {
        key: "admin-swap-arm",
        words: ["swap", "arm"],
        choices: FIXED,
        title: ("登记下次启动 Swap", "Register swap for next boot"),
        scope: (
            "核验 /var/lib/steamos_toolbox/ready/swapfile 后写入 systemd 交换单元和开机链接。不会立即启用、重载服务或重启。可撤销登记。",
            "Verify /var/lib/steamos_toolbox/ready/swapfile and register its systemd swap unit and boot link. No live activation, reload or reboot. Registration can be undone.",
        ),
    },
    Spec {
        key: "admin-swap-rollback",
        words: ["swap", "rollback"],
        choices: FIXED,
        title: ("撤销 Swap 开机登记", "Undo swap registration"),
        scope: (
            "只移除工具箱的开机链接。保留 Swap 文件和单元，不会释放空间或停止当前交换区。",
            "Remove only the Toolbox boot link. Keep the swap file and unit. No disk space is reclaimed and no active swap is stopped.",
        ),
    },
    Spec {
        key: "admin-cryo-stage",
        words: ["cryo-memory", "stage"],
        choices: FIXED,
        title: ("保存 Cryo 内存配置", "Stage Cryo memory profile"),
        scope: (
            "只为下次启动写入5 项内存参数。dirty_ratio=50 可能让更多未写入的数据留在内存中，不适合所有设备。不会改变当前内核设置。",
            "Stage five VM settings for the next boot only. dirty_ratio=50 may retain more unwritten data in memory and is not suited to every device. No live kernel changes.",
        ),
    },
    Spec {
        key: "admin-cryo-rollback",
        words: ["cryo-memory", "rollback"],
        choices: FIXED,
        title: ("撤销 Cryo 内存配置", "Undo Cryo memory profile"),
        scope: (
            "只移除工具箱写入且未被修改的配置。不改变正在使用的内核参数或交换空间。",
            "Remove only the unchanged Toolbox profile. Running VM settings and swap remain unchanged.",
        ),
    },
    Spec {
        key: "admin-memory-reset",
        words: ["memory", "reset-next-boot"],
        choices: FIXED,
        title: (
            "撤销工具箱内存开机配置",
            "Reset Toolbox memory boot settings",
        ),
        scope: (
            "按顺序撤销工具箱的磁盘 Swap 开机登记、ZRAM 配置和 Cryo 参数。保留 Swap 文件，不改变当前系统运行状态。三项先一起检查再分别写入，中途出错可能只完成一部分，请核对结果后再试。",
            "Undo Toolbox disk swap registration, ZRAM profile and Cryo settings in order. Keep the swap file and all live settings. All are checked first, but writes are separate and may stop partway. Check results before retrying.",
        ),
    },
];

pub(super) struct Operation {
    spec: &'static Spec,
    target: &'static str,
    review: Result<Review, Block>,
}

fn label(pair: Pair, english: bool) -> &'static str {
    if english { pair.1 } else { pair.0 }
}

impl Operation {
    pub(super) fn is_admin(op: &str) -> bool {
        op.starts_with("admin-")
    }

    pub(super) fn title(op: &str, english: bool) -> &'static str {
        let title = ACTIONS
            .iter()
            .find(|s| s.key == op)
            .map(|s| s.title)
            .unwrap_or(("系统操作", "System change"));
        label(title, english)
    }

    pub(super) fn parse(op: &str, system: bool, target: &str) -> Result<Self, &'static str> {
        let spec = ACTIONS
            .iter()
            .find(|s| system && s.key == op)
            .ok_or("Unknown or non-system administrator request.")?;
        // Only the literal from our table can become a command argument.
        let target = spec
            .choices
            .iter()
            .copied()
            .find(|&choice| choice == target)
            .ok_or("Invalid parameter for this administrator request.")?;
        Ok(Self {
            spec,
            target,
            review: Review::inspect(spec.words),
        })
    }

    pub(super) fn blocked(&self) -> bool {
        self.review.is_err()
    }

    pub(super) fn plan(&self, english: bool) -> String {
        let title = label(self.spec.title, english);
        let scope = label(self.spec.scope, english);
        let state = match &self.review {
            Err(reason) => reason.reason(english),
            Ok(_) => label(
                (
                    "确认后将核对管理程序版本和支持的操作，再请求系统授权。请只在系统授权窗口中确认。",
                    "Confirm to verify the helper version and protocol, then request system authorization. Toolbox never reads your password.",
                ),
                english,
            ),
        };
        let mut text = format!("{title}\n{state}\n\n{scope}");
        match self.spec.words {
            ["hosts", "clean"] => {
                if let Ok(review) = &self.review
                    && let Some(hosts) = review.hosts
                {
                    text.push_str(&format!(
                        "\n{}: {}",
                        label(("匹配的域名", "Matching aliases"), english),
                        hosts.aliases
                    ));
                }
            }
            ["zram", _] => {
                text.push_str("\n/etc/systemd/zram-generator.conf.d/90-steamos-toolbox.conf");
                let profile = match self.target {
                    "conservative" => (
                        "保守 · 内存的一半，上限 2 GiB",
                        "Conservative · half RAM, capped at 2 GiB",
                    ),
                    "balanced" => (
                        "均衡 · 内存的一半，上限 4 GiB",
                        "Balanced · half RAM, capped at 4 GiB",
                    ),
                    _ => return text,
                };
                text.push_str(&format!("\n{}", label(profile, english)));
            }
            ["swap", _] if !self.target.is_empty() => {
                let size = self.target.trim_end_matches('g');
                text.push_str(&format!("\n{size} GiB · /var/lib/steamos_toolbox/ready/swapfile\n{}", label((
                    "本次操作只创建文件。仍需单独登记开机启用。撤销登记不会删除文件或释放空间。",
                    "This only prepares the file. Register at boot separately. Undoing registration will not delete the file or free space.",
                ), english)));
            }
            ["cryo-memory", verb] => {
                text.push_str("\n/etc/sysctl.d/90-steamos-toolbox-cryo.conf");
                if verb == "stage"
                    && let Some(config) = steamdeck_toolbox::cryo_memory::Operation::Stage.config()
                {
                    for line in config.lines().filter(|s| s.starts_with("vm.")) {
                        text.push_str(&format!("\n{line}"));
                    }
                }
            }
            _ => {}
        }
        text
    }

    pub(super) fn execute(&self) -> Result<Option<String>, String> {
        self.run(
            || Review::inspect(self.spec.words),
            |mut command| command.output(),
        )
    }

    fn run(
        &self,
        mut inspect: impl FnMut() -> Result<Review, Block>,
        mut run: impl FnMut(Command) -> io::Result<Output>,
    ) -> Result<Option<String>, String> {
        let approved = self.review.as_ref().map_err(|b| b.reason(true))?;
        let mut verify = || {
            let current = inspect().map_err(|b| b.reason(true))?;
            if &current != approved {
                return Err(
                    "System files changed. Review again before authorizing. 文件已变更，请重新核对。",
                );
            }
            Ok(())
        };
        // Unprivileged, exact probes on the worker. An earlier beta can have
        // the same release number but no desktop protocol; never authorize it.
        let version = concat!("SteamOS Toolbox Admin ", env!("CARGO_PKG_VERSION"), "\n");
        for (flag, expected, error) in [
            (
                "--version",
                version,
                "Helper version mismatch. 安装的管理程序版本不匹配。请由管理员安装同版本管理程序。",
            ),
            (
                "--desktop-admin-protocol",
                "steamos-toolbox-desktop-admin/1\n",
                "Helper protocol mismatch. 请由管理员安装支持桌面操作的同版本管理程序。",
            ),
        ] {
            verify()?;
            let mut probe = program(HELPER);
            probe.arg(flag);
            let result =
                run(probe).map_err(|_| "Cannot run the installed helper. 请检查系统管理程序。")?;
            if !result.status.success()
                || !result.stderr.is_empty()
                || result.stdout != expected.as_bytes()
            {
                return Err(error.into());
            }
        }
        verify()?;
        let mut apply = program(PKEXEC);
        apply
            .args(["--disable-internal-agent", HELPER])
            .args(self.spec.words);
        if !self.target.is_empty() {
            apply.arg(self.target);
        }
        apply.arg("--apply");
        let output = run(apply)
            .map_err(|_| "Cannot complete system authorization. 请核对系统状态和桌面授权服务。")?;
        outcome(self.spec.words, output).map(Some)
    }
}

fn program(path: &'static str) -> Command {
    let mut command = Command::new(path);
    command
        .env_clear()
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null());
    command
}

// The desktop never copies arbitrary broker text, environment values, paths,
// host-file contents or authentication diagnostics into a result or history.
const RESET_ITEMS: [&str; 3] = [
    "disk swap registration",
    "ZRAM profile",
    "Cryo-style profile",
];

fn reset_report(text: &str) -> Option<String> {
    let mut lines = text.lines();
    let mut result = String::new();
    for (name, zh) in RESET_ITEMS
        .iter()
        .zip(["Swap 开机登记", "ZRAM 配置", "Cryo 配置"])
    {
        let state = lines.next()?.strip_prefix(name)?.strip_prefix(": ")?;
        let status = match state {
            "reset" => "已撤销",
            "no enabled Toolbox setting" => "未启用",
            _ => return None,
        };
        result.push_str(&format!("{zh} · {status} / {name}: {state}\n"));
    }
    if lines.next()? != "No live swap, kernel settings or services were changed."
        || lines.next().is_some()
    {
        return None;
    }
    result.push_str("当前交换空间和服务不变。Live settings unchanged.");
    Some(result)
}

fn failure(args: [&str; 2], detail: &str) -> String {
    let detail = detail.trim();
    if args[0] == "memory" && detail.starts_with("Reset stopped at ") {
        // The reset covers three independent transactions. Preserve the exact
        // set already committed even if another component failed mid-way.
        let done = detail
            .split_once(". Confirmed earlier changes: ")
            .and_then(|(_, tail)| tail.split_once(". Recheck the failed step").map(|(s, _)| s))
            .filter(|s| *s == "none" || s.split(", ").all(|item| RESET_ITEMS.contains(&item)))
            .unwrap_or("unknown");
        return format!(
            "重置中途停止，请先核对每一项。已完成 / Reset stopped. Confirmed earlier changes: {done}."
        );
    }
    let reason = if detail.contains("Not enough free space") || detail.contains("No space left") {
        "Not enough disk space. 请检查可用空间，或选择更小的文件。"
    } else if detail.contains("operation is active") || detail.contains("transaction is active") {
        "Another operation is active. 请等待其他操作结束后重新核对。"
    } else if detail.contains("Read-only file system") || detail.contains("volume is read-only") {
        "The target is read-only. 目标只读，工具箱不会修改只读状态。"
    } else if detail.contains("zram-generator") || detail.contains("ZRAM setup service is missing")
    {
        "Check zram-generator and its setup service. 请核对系统组件及 zram0 状态。"
    } else if detail.contains("mkswap") || detail.contains("btrfs-progs") {
        "Check system mkswap or btrfs-progs 6.1+. 请检查系统的 Swap 工具。"
    } else {
        match args[0] {
            "hosts" => {
                "Check /etc/hosts and the private backup for external changes. 请检查 hosts 与系统备份，勿覆盖外部改动。"
            }
            "zram" => {
                "Check the zram0 state, conflicting settings or an existing backup. 请核对 ZRAM 状态、配置和备份。"
            }
            "swap" => {
                "Check the filesystem, prepared file, mount and boot registration. 请核对文件系统、挂载和 Swap 登记状态。"
            }
            "cryo-memory" => {
                "Check kernel support and competing sysctl settings. 请检查内核支持和已有 sysctl 配置。"
            }
            _ => {
                "Check Toolbox swap, ZRAM and Cryo settings before retrying. 请先核对三项开机配置。"
            }
        }
    };
    reason.into()
}

fn outcome(args: [&str; 2], output: Output) -> Result<String, String> {
    const UNKNOWN: &str =
        "Unverified helper result. 无法核实执行结果，请检查系统状态，不要直接重试。";
    match output.status.code() {
        Some(126) => return Err("Authorization cancelled. 已取消系统授权，未执行操作。".into()),
        Some(127) => return Err("Not authorized or no desktop authentication agent. 未获得授权，请检查桌面 polkit 服务。".into()),
        Some(1 | 2) => {
            let detail = output.stderr.get(..output.stderr.len().min(2048)).unwrap_or_default();
            return Err(failure(args, &String::from_utf8_lossy(detail)));
        }
        Some(0) if output.stdout.len() <= 2048 => {}
        _ => return Err(UNKNOWN.into()),
    }
    let text = std::str::from_utf8(&output.stdout)
        .map_err(|_| UNKNOWN)?
        .trim();
    let status = match (args, text) {
        (["hosts", _], "No change needed.") => "无需更改，系统文件未写入。No change needed.",
        (["hosts", "clean"], "Updated /etc/hosts. DNS was not flushed.") => {
            "已清理 /etc/hosts 并保留原件，可在本页恢复。DNS 缓存未清理。Original retained. DNS not flushed."
        }
        (["hosts", "rollback"], "Updated /etc/hosts. DNS was not flushed.") => {
            "已恢复原始 /etc/hosts。DNS 缓存未清理。Original restored. DNS not flushed."
        }
        (["zram", _], "Saved for a future boot. No running swap or service was changed.")
        | (
            ["cryo-memory", _],
            "Updated the next-boot profile. Running settings were not changed.",
        ) => "已更新下次启动配置，当前设置不变。Boot settings updated. Live settings unchanged.",
        (["swap", "arm"], "Done. No active swap or service was changed.") => {
            "已登记下次开机启用，当前 Swap 不变。Registered for next boot. Live swap unchanged."
        }
        (["swap", "rollback"], "Done. No active swap or service was changed.") => {
            "已撤销开机登记，文件仍保留。Registration removed. File retained."
        }
        (["swap", _], "Done. No active swap or service was changed.") => {
            "文件已准备，尚未启用。下一步：登记开机启用。File prepared, not active. Next: Register at boot."
        }
        (["memory", "reset-next-boot"], _) => {
            return reset_report(text).ok_or_else(|| UNKNOWN.into());
        }
        _ => return Err(UNKNOWN.into()),
    };
    Ok(status.into())
}

#[cfg(test)]
mod tests;
