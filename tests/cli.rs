use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn run(args: &[&str], home: &PathBuf) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_steamdeck-toolbox"))
        .args(args)
        .env("HOME", home)
        .env("PATH", home)
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn desktop_binary_also_supports_read_only_inspection_without_flatpak() {
    let home = std::env::temp_dir().join(format!(
        "steamdeck-toolbox-cli-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let cache = home.join(".local/share/Steam/steamapps/shadercache/42");
    fs::create_dir_all(&cache).unwrap();
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(home.clone());
    fs::write(cache.join("sample"), [0u8; 2048]).unwrap();

    assert!(run(&["--inspect", "system", "--en"], &home).contains("Operating system:"));
    assert!(run(&["--inspect", "flatpak", "--en"], &home).contains("Flatpak is not installed"));
    let report = run(&["--inspect", "caches", "--en"], &home);
    assert!(report.contains("Shader cache: 2.0 KiB"), "{report}");
    assert_eq!(fs::metadata(cache.join("sample")).unwrap().len(), 2048);
}
