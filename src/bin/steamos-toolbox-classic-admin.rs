//! Optional PolicyKit target. Do not run the GTK application as root.
use std::{env, process::ExitCode};
use steamdeck_toolbox::classic_admin::Setting;

fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [key, flag] if flag == "--apply" => {
            match Setting::parse(key)
                .map_err(std::io::Error::other)
                .and_then(Setting::apply)
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        [key] if let Ok(setting) = Setting::parse(key) => {
            println!("{}", setting.plan(true));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("Expected one supported setting, optionally followed by --apply.");
            ExitCode::from(2)
        }
    }
}
