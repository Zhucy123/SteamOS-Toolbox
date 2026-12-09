use std::{env, fmt::Write as _, process::ExitCode};
use steamdeck_toolbox::{cache, flatpak, size, system};

#[derive(Clone, Copy)]
enum View {
    System,
    Flatpak,
    Caches,
}

impl View {
    #[cfg(feature = "gui")]
    fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Flatpak,
            2 => Self::Caches,
            _ => Self::System,
        }
    }
}

struct Report {
    zh: String,
    en: String,
}

impl Report {
    fn new() -> Self {
        Self {
            zh: String::new(),
            en: String::new(),
        }
    }
    fn line(&mut self, zh: impl std::fmt::Display, en: impl std::fmt::Display) {
        let _ = writeln!(&mut self.zh, "{zh}");
        let _ = writeln!(&mut self.en, "{en}");
    }
    fn field(&mut self, zh: &str, en: &str, value: Option<String>) {
        match value {
            Some(v) => self.line(format!("{zh}：{v}"), format!("{en}: {v}")),
            None => self.line(format!("{zh}：未知"), format!("{en}: unknown")),
        }
    }
}

fn report(view: View) -> Report {
    let mut out = Report::new();
    match view {
        View::System => {
            let info = system::inspect();
            out.field("操作系统", "Operating system", info.os);
            out.field("硬件", "Device", info.device);
            out.field("内核", "Kernel", info.kernel);
            out.field("总内存", "Installed memory", info.memory.map(size));
            match info.root_readonly {
                Some(true) => out.line("根挂载：只读", "Root mount: read-only"),
                Some(false) => out.line("根挂载：可写", "Root mount: writable"),
                None => out.line("根挂载：未知", "Root mount: unknown"),
            }
        }
        View::Flatpak => match flatpak::installed() {
            flatpak::Status::Available(apps) => {
                out.line(
                    format!("找到 {} 个已安装应用（按安装位置分别计数）\n", apps.len()),
                    format!(
                        "{} installed applications (each installation counted separately)\n",
                        apps.len()
                    ),
                );
                for app in apps {
                    let label = if app.name.is_empty() {
                        &app.id
                    } else {
                        &app.name
                    };
                    let row = format!(
                        "{label}\n{}  ·  {}  ·  {}\n",
                        app.id,
                        if app.version.is_empty() {
                            "—"
                        } else {
                            &app.version
                        },
                        app.installation
                    );
                    out.line(&row, &row);
                }
            }
            flatpak::Status::Missing => out.line(
                "本机没有 Flatpak 命令，其他页面仍可使用。",
                "Flatpak is not installed. The other views still work.",
            ),
            flatpak::Status::TimedOut => out.line(
                "读取 Flatpak 清单超时。",
                "Timed out reading the Flatpak inventory.",
            ),
            flatpak::Status::Failed => out.line(
                "无法读取 Flatpak 清单，请检查 Flatpak 是否正常。",
                "Could not read the Flatpak inventory. Check your Flatpak installation.",
            ),
        },
        View::Caches => {
            let result = cache::scan();
            if result.libraries.is_empty() {
                out.line(
                    "未在常见位置找到 Steam 游戏库。",
                    "No Steam library was found in the usual locations.",
                );
            } else {
                out.line(
                    format!(
                        "检测到 {} 个游戏库 · 显示文件逻辑大小，不是可回收空间。\n",
                        result.libraries.len()
                    ),
                    format!(
                        "{} Steam libraries · logical file sizes, not reclaimable disk space.\n",
                        result.libraries.len()
                    ),
                );
            }
            for library in result.libraries {
                let path = library.steamapps.display();
                out.line(&path, &path);
                let shaders = size(library.shaders.bytes);
                let compat = size(library.compat.bytes);
                out.line(
                    format!("  着色器缓存：{shaders}"),
                    format!("  Shader cache: {shaders}"),
                );
                out.line(
                    format!("  Proton 兼容数据：{compat}"),
                    format!("  Proton compatdata: {compat}"),
                );
                let skipped = library
                    .shaders
                    .skipped
                    .saturating_add(library.compat.skipped);
                if skipped != 0 {
                    out.line(
                        format!("  跳过 {skipped} 个链接或无法读取的项目"),
                        format!("  Skipped {skipped} links or unreadable entries"),
                    );
                }
                out.line("", "");
            }
            if result.undiscoverable != 0 {
                out.line(
                    format!(
                        "有 {} 个游戏库条目或索引不可读，结果可能不完整。",
                        result.undiscoverable
                    ),
                    format!(
                        "{} library entries or indexes were unavailable; results may be partial.",
                        result.undiscoverable
                    ),
                );
            }
        }
    }
    out
}

#[cfg(feature = "gui")]
slint::include_modules!();

#[cfg(feature = "gui")]
fn gui() -> Result<(), slint::PlatformError> {
    use slint::ComponentHandle;
    let app = Toolbox::new()?;
    let weak = app.as_weak();
    app.on_load(move |index| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if app.get_busy() {
            return;
        }
        app.set_page(index);
        app.set_busy(true);
        app.set_summary_zh("正在读取……".into());
        app.set_summary_en("Reading…".into());
        let weak = weak.clone();
        std::thread::spawn(move || {
            let data = report(View::from_index(index));
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_summary_zh(data.zh.into());
                app.set_summary_en(data.en.into());
                app.set_busy(false);
            });
        });
    });
    app.invoke_load(0);
    app.run()
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => println!(
            "SteamOS Toolbox (read-only preview)\n\nRun without arguments for the desktop app.\n--inspect system|flatpak|caches [--en]"
        ),
        Some("--version" | "-V") => println!("SteamOS Toolbox {}", env!("CARGO_PKG_VERSION")),
        Some("--inspect") if args.len() == 2 || (args.len() == 3 && args[2] == "--en") => {
            let view = match args[1].as_str() {
                "system" => View::System,
                "flatpak" => View::Flatpak,
                "caches" => View::Caches,
                _ => {
                    eprintln!("Expected system, flatpak or caches.");
                    return ExitCode::from(2);
                }
            };
            let data = report(view);
            print!("{}", if args.len() == 3 { data.en } else { data.zh });
        }
        None => {
            #[cfg(feature = "gui")]
            if let Err(error) = gui() {
                eprintln!("Unable to open the desktop UI: {error}. Try --inspect system.");
                return ExitCode::FAILURE;
            }
            #[cfg(not(feature = "gui"))]
            {
                eprintln!("This build has no desktop UI. Try --inspect system.");
                return ExitCode::FAILURE;
            }
        }
        _ => {
            eprintln!("Unknown arguments. See --help.");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
